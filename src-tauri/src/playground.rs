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
    #[serde(skip)]
    parts: std::collections::BTreeMap<(u64, u64), String>,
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
    fn complete_part(&mut self, index: (u64, u64), full: &str, delta: &mut impl FnMut(&str)) {
        let prior = self.parts.entry(index).or_default();
        if let Some(suffix) = full.strip_prefix(prior.as_str()).filter(|s| !s.is_empty()) {
            delta(suffix);
        }
        full.clone_into(prior);
    }

    fn event(&mut self, line: &[u8], delta: &mut impl FnMut(&str)) {
        let Some(raw) = line.strip_prefix(b"data:") else {
            return;
        };
        let Ok(v) = serde_json::from_slice::<Value>(raw) else {
            return;
        };
        let index = v["output_index"].as_u64().unwrap_or(0);
        match v["type"].as_str() {
            Some("response.output_text.delta" | "response.refusal.delta") => {
                if let Some(s) = v["delta"].as_str() {
                    self.parts
                        .entry((index, v["content_index"].as_u64().unwrap_or(0)))
                        .or_default()
                        .push_str(s);
                    self.text.push_str(s);
                    delta(s);
                }
            }
            Some(
                "response.output_text.done"
                | "response.refusal.done"
                | "response.content_part.done",
            ) => {
                let full = match v["type"].as_str() {
                    Some("response.output_text.done") => v["text"].as_str(),
                    Some("response.refusal.done") => v["refusal"].as_str(),
                    _ => match v["part"]["type"].as_str() {
                        Some("output_text") => v["part"]["text"].as_str(),
                        Some("refusal") => v["part"]["refusal"].as_str(),
                        _ => None,
                    },
                };
                if let Some(full) = full {
                    self.complete_part(
                        (index, v["content_index"].as_u64().unwrap_or(0)),
                        full,
                        delta,
                    );
                    self.text = self.parts.values().map(String::as_str).collect();
                }
            }
            Some("response.output_item.done") if v["item"]["type"] == "message" => {
                if let Some(parts) = v["item"]["content"].as_array() {
                    for (i, part) in parts.iter().enumerate() {
                        let Some(full) = part["text"].as_str().or_else(|| part["refusal"].as_str())
                        else {
                            continue;
                        };
                        self.complete_part((index, i as u64), full, delta);
                    }
                    self.text = self.parts.values().map(String::as_str).collect();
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
                if !text.is_empty() && (self.status == "completed" || !self.text.starts_with(&text))
                {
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
        biased;
        _=token.cancelled()=>result.status="cancelled",
        outcome=read=>if outcome.is_err(){result.status="failed"}
    }
    result.response.push_str(&String::from_utf8_lossy(&bytes));
    result.upstream = std::mem::take(&mut *trace.lock().unwrap());
    Ok(result)
}

// A synchronous cancel command can overtake an async IPC request.
#[derive(Default)]
pub struct Tests {
    active: Option<(String, CancellationToken)>,
    early: std::collections::VecDeque<String>,
}
impl Tests {
    pub fn cancel(&mut self, id: String) {
        if let Some((active, token)) = &self.active {
            if *active == id {
                token.cancel();
            }
        } else {
            if self.early.len() >= 16 {
                self.early.pop_front();
            }
            self.early.push_back(id);
        }
    }
    fn begin(&mut self, id: String) -> Result<CancellationToken> {
        if self.early.contains(&id) {
            return Err("cancelled");
        }
        if self.active.is_some() {
            return Err("busy");
        }
        let token = CancellationToken::new();
        self.active = Some((id, token.clone()));
        Ok(token)
    }
}

#[tauri::command]
pub async fn playground(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    model: String,
    prompt: String,
    history: Vec<Turn>,
    session: String,
    attempt: String,
) -> Result<TestResult> {
    let token = d.testing.lock().unwrap().begin(attempt)?;
    let result = async {
        if !tokio::select! {
            biased;
            _=token.cancelled()=>return Err("cancelled"),
            service=d.service.lock()=>service.running(),
        } {
            return Err("start_first");
        }
        let (port, key) = {
            let s = d.store.lock().unwrap();
            (s.config()?.port, s.secrets()?.key)
        };
        send(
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
        .await
    }
    .await;
    d.testing.lock().unwrap().active = None;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Router};

    #[test]
    fn cancellation_is_bound_to_one_attempt() {
        let mut tests = Tests::default();
        tests.cancel("early".into());
        assert_eq!(tests.begin("early".into()).unwrap_err(), "cancelled");
        let token = tests.begin("live".into()).unwrap();
        tests.cancel("late".into());
        assert!(!token.is_cancelled());
        tests.cancel("live".into());
        assert!(token.is_cancelled());
    }
    #[test]
    fn completed_message_parts_survive_failure_once() {
        for delta in ["", "hel", "hello"] {
            let mut result = TestResult::default();
            if !delta.is_empty() {
                result.event(format!("data: {}",json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":delta})).as_bytes(), &mut |_| {});
            }
            result.event(br#"data: {"type":"response.output_item.done","output_index":0,"item":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hello"},{"type":"refusal","refusal":"!"}]}}"#, &mut |_| {});
            result.event(br#"data: {"type":"response.failed"}"#, &mut |_| {});
            assert_eq!(result.text, "hello!");
        }
    }
    #[test]
    fn completed_parts_survive_disconnect_without_item_completion() {
        let mut result = TestResult::default();
        let mut chunks = Vec::new();
        for event in [
            json!({"type":"response.output_text.delta","content_index":0,"delta":"partial"}),
            json!({"type":"response.output_text.done","content_index":0,"text":"partial answer"}),
            json!({"type":"response.content_part.done","content_index":0,"part":{"type":"output_text","text":"partial answer"}}),
            json!({"type":"response.refusal.done","content_index":1,"refusal":"no"}),
            json!({"type":"response.content_part.done","content_index":1,"part":{"type":"refusal","refusal":"no"}}),
            json!({"type":"response.content_part.done","output_index":1,"content_index":0,"part":{"type":"output_text","text":"!"}}),
            json!({"type":"response.failed"}),
        ] {
            result.event(format!("data: {event}").as_bytes(), &mut |s| {
                chunks.push(s.to_owned())
            });
        }
        assert_eq!(result.status, "failed");
        assert_eq!(result.text, "partial answerno!");
        assert_eq!(chunks, ["partial", " answer", "no", "!"]);
    }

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
