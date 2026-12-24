use super::{json, Desktop, Emitter, Result, State, Value};
use bridge::{Exchange, TestCapture};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
pub struct Turn {
    user: String,
    assistant: String,
}

#[derive(Default, Serialize)]
pub struct TestResult {
    request: String,
    response: String,
    upstream: Exchange,
    status: &'static str,
    text: String,
}

fn input(model: &str, history: Vec<Turn>, prompt: &str) -> Value {
    let mut messages = Vec::with_capacity(history.len() * 2 + 1);
    let user = |text: &str| json!({"type":"message","role":"user","content":[{"type":"input_text","text":text}]});
    for turn in history {
        messages.push(user(&turn.user));
        messages.push(json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":turn.assistant}]}));
    }
    messages.push(user(prompt));
    json!({"input":messages,"model":model,"stream":true})
}

fn head(start: String, headers: &reqwest::header::HeaderMap) -> String {
    let mut out = start;
    out.push_str("\r\n");
    for (name, value) in headers {
        out.push_str(name.as_str());
        out.push_str(": ");
        out.push_str(&String::from_utf8_lossy(value.as_bytes()));
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    out
}

impl TestResult {
    fn event(&mut self, line: &[u8], delta: &mut impl FnMut(&str)) {
        let Some(raw) = line.strip_prefix(b"data:") else {
            return;
        };
        let Ok(v) = serde_json::from_slice::<Value>(raw) else {
            return;
        };
        match v["type"].as_str() {
            Some("response.output_text.delta" | "response.refusal.delta") => {
                if let Some(s) = v["delta"].as_str() {
                    self.text.push_str(s);
                    delta(s);
                }
            }
            Some("response.completed" | "response.incomplete") => {
                self.status = if v["type"] == "response.completed" {
                    "completed"
                } else {
                    "incomplete"
                };
                // The final message may include text that never appeared as deltas.
                let mut text = String::new();
                if let Some(output) = v["response"]["output"].as_array() {
                    for item in output.iter().filter(|item| item["type"] == "message") {
                        if let Some(parts) = item["content"].as_array() {
                            for part in parts {
                                if let Some(s) =
                                    part["text"].as_str().or_else(|| part["refusal"].as_str())
                                {
                                    text.push_str(s)
                                }
                            }
                        }
                    }
                }
                if !text.is_empty() {
                    self.text = text
                }
            }
            Some("response.failed" | "error") => self.status = "failed",
            _ => {}
        }
    }
}

async fn send(
    port: u16,
    key: &str,
    session: &str,
    mut body: Value,
    capture: &TestCapture,
    token: &CancellationToken,
    mut delta: impl FnMut(&str),
) -> Result<TestResult> {
    let (id, trace) = capture.begin();
    body["prompt_cache_key"] = json!(session);
    let body = body.to_string();
    let client = bridge::client("")?;
    let host = format!("127.0.0.1:{port}");
    let mut builder = client
        .post(format!("http://{host}/v1/responses"))
        .header("host", &host)
        .header("accept", "*/*")
        .header("session-id", session)
        .header("x-smarter-test", id)
        .header("content-type", "application/json")
        .header("content-length", body.len());
    if !key.is_empty() {
        builder = builder.bearer_auth(key)
    }
    let request = builder
        .body(body.clone())
        .build()
        .map_err(|_| "test_failed")?;
    let mut result = TestResult {
        request: head(
            format!(
                "{} {} {:?}",
                request.method(),
                request.url().path(),
                request.version()
            ),
            request.headers(),
        ) + &body,
        status: "failed",
        ..Default::default()
    };
    // Retain the HTTP entity verbatim. Parse complete lines separately, including split UTF-8.
    let mut bytes = Vec::new();
    let read = async {
        let mut response = client.execute(request).await?;
        result.response = head(
            format!("{:?} {}", response.version(), response.status()),
            response.headers(),
        );
        let mut start = 0;
        while let Some(chunk) = response.chunk().await? {
            let offset = bytes.len();
            bytes.extend_from_slice(&chunk);
            if response.status().is_success() {
                for (i, b) in chunk.iter().enumerate() {
                    if *b == b'\n' {
                        let end = offset + i;
                        result.event(&bytes[start..end], &mut delta);
                        start = end + 1;
                    }
                }
            }
        }
        if response.status().is_success() && start < bytes.len() {
            result.event(&bytes[start..], &mut delta);
        }
        Ok::<_, reqwest::Error>(())
    };
    tokio::select! {
        _=token.cancelled()=>result.status="cancelled",
        outcome=read=>if outcome.is_err(){result.status="failed"}
    }
    result.response.push_str(&String::from_utf8_lossy(&bytes));
    result.upstream = std::mem::take(&mut *trace.lock().unwrap());
    Ok(result)
}

#[tauri::command]
pub async fn playground(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    model: String,
    prompt: String,
    history: Vec<Turn>,
    session: String,
) -> Result<TestResult> {
    if !d.service.lock().await.running() {
        return Err("start_first");
    }
    let (port, key) = {
        let s = d.store.lock().unwrap();
        (s.config()?.port, s.secrets()?.key)
    };
    let token = CancellationToken::new();
    {
        let mut slot = d.testing.lock().unwrap();
        if slot.is_some() {
            return Err("busy");
        }
        *slot = Some(token.clone());
    }
    let result = send(
        port,
        &key,
        &session,
        input(&model, history, &prompt),
        &d.capture,
        &token,
        |text| {
            let _ = app.emit_to("main", "delta", text);
        },
    )
    .await;
    *d.testing.lock().unwrap() = None;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Router};

    #[test]
    fn incomplete_snapshot_keeps_partial_message() {
        let mut result = TestResult::default();
        result.event(br#"data: {"type":"response.incomplete","response":{"output":[{"type":"message","content":[{"text":"partial"}]}]}}"#, &mut |_| {});
        assert_eq!(result.status, "incomplete");
        assert_eq!(result.text, "partial");
    }

    #[tokio::test]
    async fn captures_sent_history_and_entire_sse_even_after_completed() {
        const EVENTS: &str = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"你\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"你好\"}]}]}}\n\n: trailing data\n\n";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let app = Router::new().route(
            "/v1/responses",
            post(move |h: axum::http::HeaderMap, body: String| async move {
                assert_eq!(h["session-id"], "same");
                assert_eq!(h["authorization"], "Bearer local");
                tx.send(body).await.unwrap();
                ([("content-type", "text/event-stream")], EVENTS)
            }),
        );
        let worker = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut delta = String::new();
        let body = input(
            "demo",
            vec![Turn {
                user: "first".into(),
                assistant: "response".into(),
            }],
            "second",
        );
        let result = send(
            port,
            "local",
            "same",
            body,
            &Default::default(),
            &CancellationToken::new(),
            |text| delta.push_str(text),
        )
        .await
        .unwrap();
        assert_eq!(result.status, "completed");
        assert_eq!(delta, "你");
        assert_eq!(result.text, "你好");
        assert!(result
            .request
            .starts_with("POST /v1/responses HTTP/1.1\r\n"));
        assert!(result.request.contains("authorization: Bearer local\r\n"));
        let sent = rx.recv().await.unwrap();
        assert_eq!(result.request.split_once("\r\n\r\n").unwrap().1, sent);
        let v: Value = serde_json::from_str(&sent).unwrap();
        assert_eq!(v["prompt_cache_key"], "same");
        assert_eq!(v["input"][0]["content"][0]["text"], "first");
        assert_eq!(v["input"][1]["role"], "assistant");
        assert_eq!(v["input"][1]["content"][0]["text"], "response");
        assert_eq!(v["input"][2]["content"][0]["text"], "second");
        assert!(bridge::protocol::prepare(&v, "demo", "medium").is_ok());
        assert_eq!(result.response.split_once("\r\n\r\n").unwrap().1, EVENTS);
        worker.abort();
    }
    #[tokio::test]
    async fn cancellation_preserves_partial_stream_and_split_utf8() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        const EVENT: &str =
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"你好\"}\n\n";
        let worker = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0; 4096];
            assert!(socket.read(&mut buf).await.unwrap() > 0);
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.unwrap();
            let split = EVENT.find('你').unwrap() + 1;
            socket.write_all(&EVENT.as_bytes()[..split]).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            socket.write_all(&EVENT.as_bytes()[split..]).await.unwrap();
            std::future::pending::<()>().await;
        });
        let token = CancellationToken::new();
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            send(
                port,
                "",
                "same",
                input("demo", vec![], "first"),
                &Default::default(),
                &token,
                |_| token.cancel(),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result.status, "cancelled");
        assert_eq!(result.text, "你好");
        assert!(result.response.ends_with(EVENT));
        worker.abort();
    }
    #[tokio::test]
    async fn captures_http_error_without_sse() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = Router::new().route(
            "/v1/responses",
            post(|| async { (axum::http::StatusCode::CONFLICT, " private error\n") }),
        );
        let worker = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let result = send(
            port,
            "",
            "same",
            input("demo", vec![], "first"),
            &Default::default(),
            &CancellationToken::new(),
            |_| panic!(),
        )
        .await
        .unwrap();
        assert_eq!(result.status, "failed");
        assert!(result.response.starts_with("HTTP/1.1 409 Conflict"));
        assert!(result.response.ends_with("\r\n\r\n private error\n"));
        worker.abort();
    }
}
