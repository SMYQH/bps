use crate::{
    protocol::{prepare, Prepared},
    scheduler::{Lease, Pool},
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use std::{convert::Infallible, sync::Arc};
use tokio::{
    sync::mpsc,
    time::{timeout, Duration, Instant},
};
use tokio_tungstenite::{
    tungstenite::{
        handshake::{client::generate_key, derive_accept_key},
        protocol::{Role, WebSocketConfig},
        Message,
    },
    WebSocketStream,
};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub effort: String,
    pub accounts: Vec<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    pub at: i64,
    pub account: String,
    pub model: String,
    pub outcome: String,
    pub ms: i64,
    pub first_ms: Option<i64>,
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub test: bool,
}
type Report = Arc<dyn Fn(Summary) + Send + Sync>;
#[derive(Clone)]
pub struct Bridge {
    pub pool: Pool,
    pub key: String,
    pub limit: usize,
    pub models: Vec<Model>,
    pub client: reqwest::Client,
    pub endpoint: String,
    pub report: Report,
    pub test_id: String,
    pub cancel: CancellationToken,
}
impl Bridge {
    pub fn router(self) -> Router {
        Router::new()
            .route("/v1/responses", post(respond))
            .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
            .with_state(self)
    }
}
struct Run {
    lease: Lease,
    started: Instant,
    row: Summary,
    report: Report,
}
impl Drop for Run {
    fn drop(&mut self) {
        self.row.ms = self.started.elapsed().as_millis() as i64;
        (self.report)(std::mem::take(&mut self.row))
    }
}
type Socket = WebSocketStream<reqwest::Upgraded>;
async fn open(b: &Bridge, q: &Prepared, lease: &Lease) -> Result<Socket, u16> {
    let profile = json!({
 "X-Openai-Internal-Basispoints-Client-Product":"basispoints-excel-plugin",
 "X-Openai-Internal-Basispoints-Client-Platform":"excel",
 "X-Openai-Internal-Basispoints-Client-Agent-Profile":"excel",
 "X-Openai-Internal-Basispoints-Client-Editor":"excel",
 "X-Openai-Internal-Basispoints-Client-Host":"office",
 "X-Openai-Internal-Basispoints-Client-Runtime":"desktop",
 "X-Openai-Internal-Basispoints-Client-Platform-Class":"PC",
 "X-Openai-Internal-Basispoints-Office-Host":"Excel",
 "X-Openai-Internal-Basispoints-Office-Platform":"PC",
 "X-Openai-Internal-Basispoints-Browser-Name":"unknown"});
    let key = generate_key();
    let r = b
        .client
        .get(&b.endpoint)
        .query(&[
            ("bps_client_info", profile.to_string().as_str()),
            ("bps_auth_mode", "chatgpt"),
            (
                "bps_ws_affinity",
                q.body["basispoints_request_id"].as_str().unwrap(),
            ),
            ("bps_control_frames", "upstream_sent,heartbeat"),
        ])
        .header("Origin", "https://bps.openai.com")
        .header("User-Agent", "Mozilla/5.0")
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", &key)
        .header(
            "Sec-WebSocket-Protocol",
            format!("responses, openai-bearer.{}", lease.token),
        )
        .send()
        .await
        .map_err(|_| 502u16)?;
    let status = r.status().as_u16();
    if status != 101 {
        let retry = r
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| {
                s.parse::<u64>().ok().or_else(|| {
                    Some(
                        httpdate::parse_http_date(s)
                            .ok()?
                            .duration_since(std::time::SystemTime::now())
                            .ok()?
                            .as_secs(),
                    )
                })
            });
        lease.cool(retry.unwrap_or(match status {
            401 | 403 => 300,
            429 => 60,
            _ => 5,
        }));
        return Err(if status == 429 { 429 } else { 502 });
    }
    if r.headers()
        .get("sec-websocket-accept")
        .and_then(|h| h.to_str().ok())
        != Some(&derive_accept_key(key.as_bytes()))
    {
        return Err(502);
    }
    let stream = r.upgrade().await.map_err(|_| 502u16)?;
    Ok(WebSocketStream::from_raw_socket(
        stream,
        Role::Client,
        Some(WebSocketConfig::default().max_message_size(Some(16 << 20))),
    )
    .await)
}
fn error(status: u16, message: &str) -> Response {
    (
        StatusCode::from_u16(status).unwrap(),
        Json(json!({"error":{"message":message,"code":message,"type":"bridge_error"}})),
    )
        .into_response()
}
fn header<'a>(h: &'a HeaderMap, key: &str) -> Option<&'a str> {
    h.get(key)?.to_str().ok()
}
async fn respond(State(b): State<Bridge>, h: HeaderMap, Json(src): Json<V>) -> Response {
    let host = header(&h, "host")
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    if !matches!(host, "127.0.0.1" | "localhost")
        || h.contains_key("origin")
        || h.contains_key("sec-fetch-site")
    {
        return error(403, "local_only");
    }
    if !b.key.is_empty() && header(&h, "authorization") != Some(&format!("Bearer {}", b.key)) {
        return error(401, "invalid_key");
    }
    let Some(model) = b
        .models
        .iter()
        .find(|m| src["model"].as_str().is_none_or(|id| m.id == id))
    else {
        return error(400, "unknown_model");
    };
    let q = match prepare(&src, &model.id, &model.effort) {
        Ok(q) => q,
        Err(e) => return error(400, e),
    };
    let session = header(&h, "session-id")
        .or_else(|| header(&h, "session_id"))
        .or_else(|| header(&h, "thread-id"));
    let started = Instant::now();
    let row = Summary {
        id: uuid::Uuid::new_v4().to_string(),
        at: chrono::Utc::now().timestamp_millis(),
        model: model.id.clone(),
        test: header(&h, "x-smarter-test") == Some(&b.test_id),
        outcome: "cancelled".into(),
        ..Default::default()
    };
    if b.cancel.is_cancelled() {
        return error(503, "stopped");
    }
    let mut tries = 0;
    let (ws, run) = loop {
        let lease = match b.pool.reserve(session, &model.accounts, b.limit) {
            Ok(l) => l,
            Err(s) => {
                let reason = if s == 429 { "capacity" } else { "unavailable" };
                (b.report)(Summary {
                    outcome: reason.into(),
                    ..row
                });
                return error(s, reason);
            }
        };
        let mut run = Run {
            row: Summary {
                account: lease.id.clone(),
                ..row.clone()
            },
            started,
            lease,
            report: b.report.clone(),
        };
        let opened = tokio::select! {_=b.cancel.cancelled()=>return error(503,"stopped"),r=timeout(Duration::from_secs(30),open(&b,&q,&run.lease))=>r.unwrap_or(Err(502))};
        match opened {
            Ok(socket) => break (socket, run),
            Err(s) => {
                run.lease.cool(5);
                // Only handshake failures are eligible. A write will never return here.
                if tries == 0 && b.pool.status().len() > 1 {
                    tries += 1;
                    run.report = Arc::new(|_| {});
                    continue;
                }
                run.row.outcome = if s == 429 { "limited" } else { "handshake" }.into();
                return error(s, "upstream_handshake");
            }
        }
    };
    let (tx, mut rx) = mpsc::channel::<V>(16);
    tokio::spawn(async move {
        let mut run = run;
        let result = tokio::select! {_=b.cancel.cancelled()=>return,_=tx.closed()=>return,r=pump(ws,q,&tx,&mut run)=>r};
        if let Err(reason) = result {
            run.row.outcome = reason.into();
            let _=timeout(Duration::from_secs(2),tx.send(json!({"type":"response.failed","response":{"id":run.row.id,"status":"failed","error":{"code":"server_error","message":reason}}}))).await;
        }
    });
    if src["stream"] == true {
        let stream = tokio_stream::wrappers::ReceiverStream::new(rx)
            .enumerate()
            .map(|(i, mut v)| {
                v["sequence_number"] = json!(i);
                Ok::<_, Infallible>(format!(
                    "event: {}\ndata: {v}\n\n",
                    v["type"].as_str().unwrap_or("error")
                ))
            });
        return (
            [
                ("content-type", "text/event-stream"),
                ("cache-control", "no-store"),
            ],
            Body::from_stream(stream),
        )
            .into_response();
    }
    while let Some(mut v) = rx.recv().await {
        if v["type"] == "response.completed" {
            return Json(v["response"].take()).into_response();
        }
    }
    error(502, "generation_failed")
}
async fn pump(
    mut ws: Socket,
    mut q: Prepared,
    tx: &mpsc::Sender<V>,
    run: &mut Run,
) -> crate::Result<()> {
    timeout(
        Duration::from_secs(30),
        ws.send(Message::text(q.body.take().to_string())),
    )
    .await
    .map_err(|_| "timeout")?
    .map_err(|_| "disconnected")?;
    loop {
        let msg = timeout(Duration::from_secs(180), ws.next())
            .await
            .map_err(|_| "timeout")?
            .ok_or("disconnected")?
            .map_err(|_| "disconnected")?;
        let v: V = match msg {
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Text(s) => serde_json::from_str(&s).map_err(|_| "protocol")?,
            _ => return Err("disconnected"),
        };
        if matches!(
            v["type"].as_str(),
            Some("error" | "response.failed" | "response.incomplete")
        ) {
            let err = v["response"].get("error").unwrap_or(&v["error"]);
            if err["code"]
                .as_str()
                .is_some_and(|s| s.contains("rate_limit"))
                || v["status"] == 429
            {
                run.lease.cool(err["retry_after"].as_u64().unwrap_or(60));
                return Err("limited");
            }
            return Err("upstream_failed");
        }
        for event in q.translate(v)? {
            if event["type"]
                .as_str()
                .is_some_and(|s| s.ends_with(".delta"))
                && run.row.first_ms.is_none()
            {
                run.row.first_ms = Some(run.started.elapsed().as_millis() as i64)
            }
            let done = event["type"] == "response.completed";
            if done {
                let usage = &event["response"]["usage"];
                run.row.input = usage["input_tokens"].as_i64();
                run.row.output = usage["output_tokens"].as_i64();
                run.row.outcome = "ok".into();
            }
            timeout(Duration::from_secs(30), tx.send(event))
                .await
                .map_err(|_| "slow_client")?
                .map_err(|_| "cancelled")?;
            if done {
                return Ok(());
            }
        }
    }
}
