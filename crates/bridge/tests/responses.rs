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
