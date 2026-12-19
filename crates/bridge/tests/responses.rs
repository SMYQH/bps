use bridge::{protocol::*, scheduler::*, *};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message};
use tokio_util::sync::CancellationToken;
#[test]
fn tool_events_in_order() {
    let mut q = prepare(
        &json!({"model":"m","input":"hi","tools":[{"type":"function","name":"list"}]}),
        "m",
        "medium",
    )
    .unwrap();
    let native = json!({"type":"function_call","name":"run_officejs","id":"fc_1","call_id":"c","arguments":{"code":{"name":"list","arguments":{}}}});
    assert!(q
        .translate(json!({"type":"response.output_item.done","item":native}))
        .unwrap()
        .is_empty());
    let out = q
        .translate(json!({"type":"response.completed","response":{"output":[native]}}))
        .unwrap();
    assert_eq!(out.len(), 5);
    assert_eq!(out[0]["item"]["name"], "list");
    assert_eq!(out[1]["delta"], "{}");
    assert_eq!(out[4]["response"]["output"][0]["name"], "list");
}
#[test]
fn unsupported_input_and_structured() {
    for input in [
        json!([{"type":"item_reference"}]),
        json!([{"role":"user","content":[{"type":"input_image","image_url":"data:x"}]}]),
    ] {
        assert!(prepare(&json!({"input":input}), "m", "medium").is_err())
    }
    let mut q=prepare(&json!({"input":"ok","text":{"format":{"type":"json_schema","schema":{"type":"object","required":["x"]}}}}),"m","medium").unwrap();
    assert!(q
        .translate(json!({"type":"response.output_text.delta","delta":"wrong"}))
        .unwrap()
        .is_empty());
    assert!(q.translate(json!({"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"{}"}]}]}})).is_err())
}
#[tokio::test]
async fn local_key_optional() {
    for key in ["", "test"] {
        let (url, cancel, _) = server(key, "http://127.0.0.1:1".into()).await;
        let c = client("").unwrap();
        let req = || c.post(&url).json(&json!({"model":"m","input":"hi"}));
        assert_eq!(
            req()
                .header("Host", "other.net")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            req()
                .header("Origin", "https://evil.test")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            req().send().await.unwrap().status(),
            if key.is_empty() { 502 } else { 401 }
        );
        cancel.cancel();
    }
}
async fn server(
    key: &str,
    endpoint: String,
) -> (String, CancellationToken, Arc<Mutex<Vec<Summary>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/responses", l.local_addr().unwrap());
    let pool = Pool::default();
    pool.replace(
        ["one", "two"]
            .map(|s| Route {
                id: s.into(),
                token: s.into(),
                weight: 1,
                expires: None,
            })
            .to_vec(),
    );
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let r = recorded.clone();
    let b = Bridge {
        endpoint,
        pool,
        key: key.into(),
        limit: 4,
        models: vec![Model {
            id: "m".into(),
            effort: "medium".into(),
            accounts: vec![],
        }],
        client: client("").unwrap(),
        report: Arc::new(move |s| r.lock().unwrap().push(s)),
        test_id: "secret".into(),
        cancel: CancellationToken::new(),
    };
    let cancel = b.cancel.clone();
    tokio::spawn(async move { axum::serve(l, b.router()).await.unwrap() });
    (url, cancel, recorded)
}
#[tokio::test]
async fn disconnect_after_submit_is_final() {
    for success in [false, true] {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (url, _, records) =
            server("local", format!("http://{}", l.local_addr().unwrap())).await;
        let worker = tokio::spawn(async move {
            let mut ws = accept_async(l.accept().await.unwrap().0).await.unwrap();
            let v: Value =
                serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(v["type"], "response.create");
            ws.send(Message::text(
                json!({"type":"response.output_text.delta","delta":"abc"}).to_string(),
            ))
            .await
            .unwrap();
            if success {
                ws.send(Message::text(json!({"type":"response.completed","response":{"output":[],"usage":{"input_tokens":17,"output_tokens":9}}}).to_string())).await.unwrap();
            }
            drop(ws);
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(300), l.accept())
                    .await
                    .is_err()
            );
        });
        let r = client("")
            .unwrap()
            .post(&url)
            .bearer_auth("local")
            .json(&json!({"model":"m","input":"never-log-this","stream":true}))
            .send()
            .await
            .unwrap();
        let text = r.text().await.unwrap();
        assert!(text.contains("abc"), "{text}");
        assert!(text.contains(if success {
            "response.completed"
        } else {
            "response.failed"
        }));
        worker.await.unwrap();
        let rows = records.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].input, success.then_some(17));
        assert!(!serde_json::to_string(&*rows)
            .unwrap()
            .contains("never-log-this"));
    }
}

#[tokio::test]
#[ignore = "requires a local Codex installation"]
async fn installed_codex_roundtrip() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, _, records) = server("test", format!("http://{}", l.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(l.accept().await.unwrap().0).await.unwrap();
        let v: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(v["type"], "response.create");
        assert_eq!(v["model"], "m");
        let msg = json!({"type":"message","id":"msg_1","role":"assistant","status":"completed","content":[{"type":"output_text","text":"SYNTHETIC_OK"}]});
        for event in [
            json!({"type":"response.created","response":{"id":"resp_1","output":[]}}),
            json!({"type":"response.output_item.done","output_index":0,"item":msg}),
            json!({"type":"response.completed","response":{"id":"resp_1","status":"completed","output":[msg]}}),
        ] {
            ws.send(Message::text(event.to_string())).await.unwrap()
        }
    });
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        format!(
            r#"model_provider="smarter_gpt"
model="m"
[model_providers.smarter_gpt]
name="Smarter GPT"
wire_api="responses"
env_key="SMARTER_GPT_API_KEY"
base_url="{}"
request_max_retries=0
stream_max_retries=0
"#,
            url.trim_end_matches("/responses")
        ),
    )
    .unwrap();
    let mut cmd = tokio::process::Command::new("codex");
    cmd.current_dir(dir.path()).env_clear().kill_on_drop(true);
    for name in [
        "PATH",
        "SystemRoot",
        "TEMP",
        "TMP",
        "LOCALAPPDATA",
        "APPDATA",
        "COMSPEC",
        "PATHEXT",
        "USERPROFILE",
    ] {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
        }
    }
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        cmd.env("CODEX_HOME", dir.path())
            .env("SMARTER_GPT_API_KEY", "test")
            .args([
                "exec",
                "--skip-git-repo-check",
                "--ephemeral",
                "--sandbox",
                "read-only",
                "OK",
            ])
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("SYNTHETIC_OK"));
    worker.await.unwrap();
    assert_eq!(records.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn stop_while_streaming() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, cancel, records) = server("", format!("http://{}", l.local_addr().unwrap())).await;
    let worker = tokio::spawn(async move {
        let mut ws = accept_async(l.accept().await.unwrap().0).await.unwrap();
        assert!(ws.next().await.unwrap().is_ok());
        ws.send(Message::text(
            json!({"type":"response.output_text.delta","delta":"first"}).to_string(),
        ))
        .await
        .unwrap();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), ws.next())
            .await
            .unwrap();
    });
    let mut res = client("")
        .unwrap()
        .post(&url)
        .json(&json!({"model":"m","input":"stop","stream":true}))
        .send()
        .await
        .unwrap();
    let chunk = res.chunk().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&chunk).contains("first"));
    cancel.cancel();
    worker.await.unwrap();
    let rows = records.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].outcome, "cancelled")
}

#[test]
fn unknown_tools_and_incomplete_history_are_not_forwarded() {
    let mut q = prepare(&json!({"input":"ok"}), "m", "medium").unwrap();
    assert!(q
        .translate(json!({"type":"response.output_item.added","item":{"type":"web_search_call"}}))
        .is_err());
    assert!(prepare(
        &json!({"input":[{"type":"function_call_output","call_id":"c","output":"x"}]}),
        "m",
        "medium"
    )
    .is_err());
    assert!(prepare(&json!({"input":"hi","stream":"false"}), "m", "medium").is_err());
}
#[test]
fn independent_history_and_https_images() {
    let input = json!({"input":[{"role":"user","content":[{"type":"input_image","image_url":"https://example.org/image.png"}]},
 {"type":"custom_tool_call","call_id":"abc","namespace":"functions","name":"do","input":"hello"},
 {"type":"custom_tool_call_output","call_id":"abc","output":"ok"}],"reasoning":{"effort":"max"}});
    let a = prepare(&input, "gpt-6.2-sol", "low").unwrap();
    let b = prepare(&input, "gpt-6.2-sol", "low").unwrap();
    assert_ne!(a.body["metadata"]["task_id"], b.body["metadata"]["task_id"]);
    assert_eq!(a.body["reasoning_effort"], "max");
    assert_eq!(a.body["input"][2]["name"], "run_officejs");
    assert_eq!(a.body["input"][3]["type"], "function_call_output")
}
