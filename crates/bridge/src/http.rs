use crate::{
    protocol::{prepare, Prepared},
    scheduler::{Lease, Pool, MAX_RETRY_AFTER_SECONDS},
};
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, FromRequest, Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use sha2::{Digest, Sha256};
use std::{
    convert::Infallible,
    sync::{Arc, Mutex},
};
use tokio::{
    sync::mpsc,
    time::{timeout, Duration, Instant},
};
use tokio_tungstenite::{
    tungstenite::{
        handshake::{client::generate_key, derive_accept_key},
        protocol::{frame::coding::CloseCode, CloseFrame, Role, WebSocketConfig},
        Message, Utf8Bytes,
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
// Limit a single request to a signed 32-bit token count before computing costs.
pub const MAX_USAGE_TOKENS: i64 = i32::MAX as i64;
pub fn valid_usage(value: Option<i64>) -> Option<i64> {
    value.filter(|n| (0..=MAX_USAGE_TOKENS).contains(n))
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    pub at: i64,
    pub account: String,
    pub model: String,
    pub outcome: String,
    #[serde(skip)]
    pub upstream_error: Option<String>,
    #[serde(default)]
    pub has_upstream_error: bool,
    #[serde(skip)]
    pub success: Option<Exchange>,
    #[serde(default)]
    pub has_success: bool,
    pub ms: i64,
    pub first_ms: Option<i64>,
    pub input: Option<i64>,
    pub cached_input: Option<i64>,
    pub output: Option<i64>,
    pub test: bool,
}
impl Summary {
    fn add_upstream_error(&mut self, raw: &str) {
        let text = self.upstream_error.get_or_insert_with(String::new);
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(raw);
        self.has_upstream_error = true;
    }
}
type Report = Arc<dyn Fn(Summary) + Send + Sync>;

#[derive(Clone, Default, Serialize)]
pub struct Exchange {
    pub request: String,
    pub response: String,
}
impl Exchange {
    fn frame(&mut self, raw: &str) {
        if !self.response.is_empty() {
            self.response.push('\n');
        }
        self.response.push_str(raw);
    }
}

type Capture = Arc<Mutex<Exchange>>;

// The desktop allows one API test at a time. Each test gets a single-use header.
#[derive(Clone, Default)]
pub struct TestCapture(Arc<Mutex<Option<(String, Capture)>>>);
impl TestCapture {
    pub fn begin(&self) -> (String, Capture) {
        let id = crate::random_id();
        let trace = Capture::default();
        *self.0.lock().unwrap() = Some((id.clone(), trace.clone()));
        (id, trace)
    }
    fn claim(&self, id: &str) -> Option<Capture> {
        let mut pending = self.0.lock().unwrap();
        pending
            .take_if(|(key, _)| key == id)
            .map(|(_, trace)| trace)
    }
}

#[derive(Clone)]
pub struct Bridge {
    pub pool: Pool,
    pub key: String,
    pub limit: usize,
    pub models: Vec<Model>,
    pub client: reqwest::Client,
    pub endpoint: String,
    pub report: Report,
    pub capture: TestCapture,
    pub cancel: CancellationToken,
}
impl Bridge {
    pub fn router(self) -> Router {
        Router::new()
            .route("/v1/models", get(list_models))
            .route("/v1/responses", post(respond))
            .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
            .with_state(self)
    }
}
struct Run {
    trace: Option<Capture>,
    response_id: Option<String>,
    upstream_terminal: bool,
    // Fields drop in declaration order. Release capacity before reporting.
    lease: Lease,
    log: RequestLog,
}
struct RequestLog {
    started: Instant,
    row: Summary,
    report: Report,
}
#[test]
fn capacity_is_available_when_reporting_starts() {
    let pool = Pool::default();
    pool.replace(vec![crate::scheduler::Route {
        id: "one".into(),
        token: "test".into(),
        identity: None,
        refresh_key: None,
        weight: 1,
        expires: None,
    }]);
    drop(Run {
        trace: None,
        response_id: None,
        upstream_terminal: false,
        lease: pool.reserve(None, &[], 1).unwrap(),
        log: RequestLog {
            started: Instant::now(),
            row: Summary::default(),
            report: Arc::new(move |_| assert_eq!(pool.active(), 0)),
        },
    });
}
impl Drop for RequestLog {
    fn drop(&mut self) {
        self.row.ms = self.started.elapsed().as_millis() as i64;
        (self.report)(std::mem::take(&mut self.row))
    }
}
type Socket = WebSocketStream<reqwest::Upgraded>;
enum HandshakeError {
    Rejected,
    Transport,
    Http {
        status: u16,
        retry: Option<u64>,
        detail: String,
    },
}

async fn handshake_detail(mut response: reqwest::Response) -> String {
    let mut body = Vec::new();
    let read = async {
        while let Some(chunk) = response.chunk().await? {
            let remaining = (16 << 20) - body.len();
            if chunk.len() > remaining {
                body.extend_from_slice(&chunk[..remaining]);
                return Ok(false);
            }
            body.extend_from_slice(&chunk);
        }
        Ok::<_, reqwest::Error>(true)
    };
    let complete = matches!(timeout(Duration::from_secs(3), read).await, Ok(Ok(true)));
    let mut detail = format!(
        "HTTP {}\n{}",
        response.status().as_u16(),
        String::from_utf8_lossy(&body)
    );
    if !complete {
        detail.push_str("\n[incomplete HTTP error body]");
    }
    detail
}

/// Summarize one HTTP attempt for the local request log. Keep messages in the detail dialog.
pub fn handshake_outcome(detail: &str) -> String {
    let (status, body) = detail.split_once('\n').unwrap_or((detail, ""));
    if !status
        .strip_prefix("HTTP ")
        .is_some_and(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
    {
        return "upstream_error".into();
    }
    let Ok(value) = serde_json::from_str::<V>(body) else {
        return status.into();
    };
    let code = value["error"]
        .get("code")
        .filter(|code| !code.is_null())
        .unwrap_or(&value["code"]);
    match code {
        V::String(s)
            if (1..=64).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) =>
        {
            format!("{status} {s}")
        }
        V::Number(n) => format!("{status} {n}"),
        _ => status.into(),
    }
}

#[test]
fn handshake_outcome_keeps_unstructured_details_out_of_the_log_label() {
    for body in [
        "private",
        r#"{"error":{"code":"private text"}}"#,
        r#"{"error":{"message":"private"}}"#,
        r#"{"error":{"code":"incomplete"#,
    ] {
        assert_eq!(handshake_outcome(&format!("HTTP 403\n{body}")), "HTTP 403");
    }
    assert_eq!(
        handshake_outcome("HTTP 400\n{\"code\":123}"),
        "HTTP 400 123"
    );
    assert_eq!(handshake_outcome(""), "upstream_error");
}

fn retry_after(value: &str) -> Option<u64> {
    let seconds = if value.bytes().all(|b| b.is_ascii_digit()) {
        value.parse().ok()?
    } else {
        let delay = httpdate::parse_http_date(value)
            .ok()?
            .duration_since(std::time::SystemTime::now())
            .ok()?;
        delay.as_secs() + u64::from(delay.subsec_nanos() != 0)
    };
    (seconds > 0).then_some(seconds.min(MAX_RETRY_AFTER_SECONDS))
}

async fn open(b: &Bridge, q: &Prepared, lease: &Lease) -> Result<Socket, HandshakeError> {
    if lease.rejected() {
        return Err(HandshakeError::Rejected);
    }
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
        .map_err(|_| HandshakeError::Transport)?;
    let status = r.status().as_u16();
    if status != 101 {
        let retry = header(r.headers(), "retry-after").and_then(retry_after);
        let status = if (400..=599).contains(&status) {
            status
        } else {
            502
        };
        return Err(HandshakeError::Http {
            status,
            retry,
            detail: handshake_detail(r).await,
        });
    }
    if r.headers()
        .get("sec-websocket-accept")
        .and_then(|h| h.to_str().ok())
        != Some(&derive_accept_key(key.as_bytes()))
    {
        return Err(HandshakeError::Transport);
    }
    let stream = r.upgrade().await.map_err(|_| HandshakeError::Transport)?;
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
fn scoped_cache_key(account: &str, model: &str, key: &str) -> String {
    let scope = serde_json::to_vec(&(account, model, key)).unwrap();
    let digest = format!("{:x}", Sha256::digest(scope));
    format!("bps-{}", &digest[..32])
}
#[test]
fn prompt_cache_keys_are_isolated_by_account_and_model() {
    let key = scoped_cache_key("a", "m", "key");
    assert_ne!(key, scoped_cache_key("b", "m", "key"));
    assert_ne!(key, scoped_cache_key("a", "n", "key"));
}
fn access_error(b: &Bridge, h: &HeaderMap) -> Option<Response> {
    let host = header(h, "host")
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    if !matches!(host, "127.0.0.1" | "localhost")
        || h.contains_key("origin")
        || h.contains_key("sec-fetch-site")
    {
        return Some(error(403, "local_only"));
    }
    if !b.key.is_empty() && header(h, "authorization") != Some(&format!("Bearer {}", b.key)) {
        return Some(error(401, "invalid_key"));
    }
    b.cancel.is_cancelled().then(|| error(503, "stopped"))
}

async fn list_models(State(b): State<Bridge>, h: HeaderMap) -> Response {
    if let Some(response) = access_error(&b, &h) {
        return response;
    }
    let data: Vec<_> = b
        .models
        .iter()
        .map(|model| json!({"id":model.id,"object":"model","created":0,"owned_by":"smarter-gpt"}))
        .collect();
    Json(json!({"object":"list","data":data})).into_response()
}

async fn respond(State(b): State<Bridge>, h: HeaderMap, request: Request) -> Response {
    if let Some(response) = access_error(&b, &h) {
        return response;
    }
    let (parts, body) = request.into_parts();
    let request = Request::from_parts(parts.clone(), body);
    let payload = tokio::select! {
        _ = b.cancel.cancelled() => return error(503, "stopped"),
        body = timeout(Duration::from_secs(30), Bytes::from_request(request, &b)) => match body {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(e)) => return e.into_response(),
            Err(_) => return error(408, "request_timeout"),
        }
    };
    // Keep the original JSON bytes for successful requests, without HTTP headers.
    let request = Request::from_parts(parts, Body::from(payload.clone()));
    let src = match Json::<V>::from_request(request, &b).await {
        Ok(Json(src)) => src,
        Err(e) => return e.into_response(),
    };
    let Some(model) = b
        .models
        .iter()
        .find(|m| src["model"].as_str().is_none_or(|id| m.id == id))
    else {
        return error(400, "unknown_model");
    };
    let mut q = match prepare(&src, &model.id, &model.effort) {
        Ok(q) => q,
        Err(e) => return error(400, e),
    };
    let session = ["session-id", "session_id", "thread-id"]
        .into_iter()
        .filter_map(|name| header(&h, name))
        .find(|id| !id.trim().is_empty() && id.len() <= 256);
    let started = Instant::now();
    let trace = header(&h, "x-smarter-test").and_then(|id| b.capture.claim(id));
    let row = Summary {
        id: uuid::Uuid::new_v4().to_string(),
        at: chrono::Utc::now().timestamp_millis(),
        model: model.id.clone(),
        test: trace.is_some(),
        outcome: "cancelled".into(),
        ..Default::default()
    };
    if b.cancel.is_cancelled() {
        return error(503, "stopped");
    }
    let lease = match b.pool.reserve(session, &model.accounts, b.limit) {
        Ok(l) => l,
        Err(s) => {
            let reason = match s {
                409 => "request_rejected",
                429 => "capacity",
                _ => "unavailable",
            };
            (b.report)(Summary {
                outcome: reason.into(),
                ..row
            });
            return error(s, reason);
        }
    };
    let mut run = Run {
        trace,
        response_id: None,
        upstream_terminal: false,
        log: RequestLog {
            row: Summary {
                account: lease.id.clone(),
                ..row
            },
            started,
            report: b.report.clone(),
        },
        lease,
    };
    let mut retried = false;
    let mut ws = loop {
        let opened = tokio::select! {
            _=b.cancel.cancelled()=>return error(503,"stopped"),
            r=timeout(Duration::from_secs(30),open(&b,&q,&run.lease))=>r.unwrap_or(Err(HandshakeError::Transport))
        };
        match opened {
            Ok(socket) => break socket,
            Err(failure) => {
                let (status, retry) = match failure {
                    HandshakeError::Rejected => (409, None),
                    HandshakeError::Transport => (502, None),
                    HandshakeError::Http {
                        status,
                        retry,
                        ref detail,
                    } => {
                        run.log.row.add_upstream_error(detail);
                        if let Some(trace) = &run.trace {
                            trace.lock().unwrap().frame(detail);
                        }
                        (status, retry)
                    }
                };
                if !matches!(failure, HandshakeError::Rejected) {
                    run.lease.cool(retry.unwrap_or(match status {
                        401 | 403 => 300,
                        429 => 60,
                        _ => 5,
                    }));
                }
                // Only handshake failures are eligible. A write will never return here.
                if !retried {
                    if let Ok(next) = b.pool.reserve_except(
                        session,
                        &model.accounts,
                        b.limit,
                        Some(&run.lease.id),
                    ) {
                        retried = true;
                        run.log.row.account = next.id.clone();
                        run.lease = next;
                        continue;
                    }
                }
                if matches!(failure, HandshakeError::Rejected) {
                    run.log.row.outcome = "request_rejected".into();
                    return error(409, "request_rejected");
                }
                run.log.row.outcome = match failure {
                    HandshakeError::Http { detail, .. } => handshake_outcome(&detail),
                    _ => format!("HTTP {status}"),
                };
                let mut response = error(status, "upstream_handshake");
                if let Some(seconds) = retry {
                    response.headers_mut().insert("retry-after", seconds.into());
                }
                return response;
            }
        }
    };
    // A failed handshake may have changed the selected account.
    if let Some(key) = src["prompt_cache_key"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or(session)
    {
        q.body["prompt_cache_key"] = json!(scoped_cache_key(&run.lease.id, &model.id, key));
    }
    let (tx, mut rx) = mpsc::channel::<V>(16);
    tokio::spawn(async move {
        let result = tokio::select! {
            _ = b.cancel.cancelled() => return,
            _ = tx.closed() => return,
            r = pump(&mut ws, &mut q, &tx, &mut run, payload) => r,
        };
        if let Err(reason) = result {
            run.log.row.outcome = reason.into();
            if reason != "slow_client" && reason != "cancelled" {
                let replay = async {
                    for event in q.partial_text() {
                        if tx.send(event).await.is_err() {
                            break;
                        }
                        run.log
                            .row
                            .first_ms
                            .get_or_insert_with(|| run.log.started.elapsed().as_millis() as i64);
                    }
                };
                tokio::select! {
                    _ = b.cancel.cancelled() => return,
                    _ = timeout(Duration::from_secs(2), replay) => (),
                }
            }
            let reason = Prepared::client_error(reason);
            let code = if reason == "limited" {
                "rate_limit_exceeded"
            } else {
                public_code(reason).unwrap_or("server_error")
            };
            let id = run.response_id.as_deref().unwrap_or(&run.log.row.id);
            let failed = json!({"type":"response.failed","response":{"id":id,"status":"failed","error":{"code":code,"message":reason}}});
            let _ = timeout(Duration::from_secs(2), tx.send(failed)).await;
        }
        if run.upstream_terminal {
            // Publish the result and finish the HTTP body before waiting for the peer.
            drop(run);
            drop(tx);
            tokio::select! {
                _ = b.cancel.cancelled() => (),
                _ = timeout(Duration::from_secs(1), close_normal(&mut ws)) => (),
            }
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
        if v["type"] == "response.failed" {
            let code = v["response"]["error"]["code"]
                .as_str()
                .and_then(public_code);
            return error(502, code.unwrap_or("generation_failed"));
        }
        if matches!(
            v["type"].as_str(),
            Some("response.completed" | "response.incomplete")
        ) {
            return Json(v["response"].take()).into_response();
        }
    }
    error(502, "generation_failed")
}

// Never echo arbitrary upstream error text or identifiers to callers or logs
// outside the local request details, which retain the original upstream errors.
fn public_code(code: &str) -> Option<&'static str> {
    [
        "request_rejected",
        "rate_limit_exceeded",
        "unsupported_model",
        "model_not_found",
        "model_not_supported",
        "permission_denied",
        "invalid_request_error",
        "invalid_parameter",
        "unsupported_parameter",
        "unsupported_value",
        "invalid_value",
        "unsupported_reasoning_effort",
        "context_length_exceeded",
    ]
    .into_iter()
    .find(|&known| known == code)
}

async fn close_normal(ws: &mut Socket) {
    let close = CloseFrame {
        code: CloseCode::Normal,
        reason: Default::default(),
    };
    if ws.close(Some(close)).await.is_ok() {
        while let Some(Ok(frame)) = ws.next().await {
            if frame.is_close() {
                break;
            }
        }
    }
}

async fn next_event<E>(
    ws: &mut (impl futures_util::Stream<Item = Result<Message, E>> + Unpin),
    idle: Duration,
    row: &mut Summary,
    trace: Option<&Capture>,
) -> crate::Result<(V, Utf8Bytes)> {
    timeout(idle, async {
        loop {
            match ws
                .next()
                .await
                .ok_or("disconnected")?
                .map_err(|_| "disconnected")?
            {
                Message::Ping(_) | Message::Pong(_) => continue,
                Message::Close(Some(frame)) => {
                    let detail = format!("WebSocket {}\n{}", u16::from(frame.code), frame.reason);
                    row.add_upstream_error(&detail);
                    if let Some(trace) = trace {
                        trace.lock().unwrap().frame(&detail);
                    }
                    return Err("disconnected");
                }
                Message::Text(s) => {
                    if let Some(trace) = trace {
                        trace.lock().unwrap().frame(&s);
                    }
                    let event = serde_json::from_str(&s).map_err(|_| "protocol")?;
                    if !Prepared::control(&event) {
                        return Ok((event, s));
                    }
                }
                _ => return Err("disconnected"),
            }
        }
    })
    .await
    .map_err(|_| "timeout")?
}

#[tokio::test]
async fn unexpected_close_retains_upstream_reason() {
    let mut frames = tokio_stream::iter([Ok::<_, ()>(Message::Close(Some(CloseFrame {
        code: CloseCode::Policy,
        reason: "private reason".into(),
    })))]);
    let mut row = Summary::default();
    assert_eq!(
        next_event(&mut frames, Duration::from_secs(1), &mut row, None).await,
        Err("disconnected")
    );
    assert_eq!(
        row.upstream_error.as_deref(),
        Some("WebSocket 1008\nprivate reason")
    );
}

#[tokio::test]
async fn heartbeat_does_not_extend_idle_timeout() {
    let mut frames = tokio_stream::wrappers::IntervalStream::new(tokio::time::interval(
        Duration::from_millis(5),
    ))
    .take(20)
    .map(|_| {
        Ok::<_, ()>(Message::text(
            r#"{"type":"basispoints.response.heartbeat"}"#,
        ))
    });
    assert_eq!(
        next_event(
            &mut frames,
            Duration::from_millis(25),
            &mut Summary::default(),
            None
        )
        .await,
        Err("timeout")
    );
}

async fn pump(
    ws: &mut Socket,
    q: &mut Prepared,
    tx: &mpsc::Sender<V>,
    run: &mut Run,
    payload: Bytes,
) -> crate::Result<()> {
    // Another request can be rejected while this connection is upgrading.
    if run.lease.rejected() {
        return Err("request_rejected");
    }
    let body = q.body.take().to_string();
    if let Some(trace) = &run.trace {
        trace.lock().unwrap().request.clone_from(&body);
    }
    timeout(Duration::from_secs(30), ws.send(Message::text(body)))
        .await
        .map_err(|_| "timeout")?
        .map_err(|_| "disconnected")?;
    loop {
        let (v, raw) = next_event(
            ws,
            Duration::from_secs(180),
            &mut run.log.row,
            run.trace.as_ref(),
        )
        .await?;
        if run.response_id.is_none() {
            run.response_id = v["response"]["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned);
        }
        run.upstream_terminal = matches!(
            v["type"].as_str(),
            Some("response.completed" | "response.incomplete" | "response.failed" | "error")
        );
        if run.upstream_terminal {
            let usage = &v["response"]["usage"];
            run.log.row.input = valid_usage(usage["input_tokens"].as_i64());
            run.log.row.cached_input = usage["input_tokens_details"]["cached_tokens"]
                .as_i64()
                .filter(|&n| n >= 0 && run.log.row.input.is_some_and(|input| n <= input));
            run.log.row.output = valid_usage(usage["output_tokens"].as_i64());
        }
        let errors = [&v["response"]["error"], &v["error"], &v];
        let failed = match v["type"].as_str() {
            Some("error" | "response.failed") => true,
            Some("response.completed" | "response.incomplete") => {
                !v["response"]["error"].is_null()
                    || !v["error"].is_null()
                    || !v["code"].is_null()
                    || v["status"] == 429
            }
            _ => false,
        };
        if failed {
            run.log.row.add_upstream_error(&raw);
            let retry = errors.iter().find_map(|err| err["retry_after"].as_u64());
            if errors.iter().any(|err| err["code"] == "request_rejected") {
                run.lease.reject(retry);
                return Err("request_rejected");
            }
            if errors.iter().any(|err| {
                err["status"] == 429
                    || err["code"]
                        .as_str()
                        .is_some_and(|s| s.contains("rate_limit"))
            }) {
                run.lease.cool(retry.unwrap_or(60));
                return Err("limited");
            }
            let code = errors
                .iter()
                .find_map(|err| public_code(err["code"].as_str()?));
            return Err(code.unwrap_or("upstream_failed"));
        }
        for event in q.translate_detailed(v)? {
            if event["type"]
                .as_str()
                .is_some_and(|s| s.ends_with(".delta"))
                && run.log.row.first_ms.is_none()
            {
                run.log.row.first_ms = Some(run.log.started.elapsed().as_millis() as i64)
            }
            let outcome = match event["type"].as_str() {
                Some("response.completed") => Some("ok"),
                Some("response.incomplete") => Some("incomplete"),
                _ => None,
            };
            // Streaming and non-streaming callers share the final translated response.
            let response = (outcome == Some("ok")).then(|| event["response"].to_string());
            timeout(Duration::from_secs(30), tx.send(event))
                .await
                .map_err(|_| "slow_client")?
                .map_err(|_| "cancelled")?;
            if let Some(value) = outcome {
                run.log.row.outcome = value.into();
                if let Some(response) = response {
                    run.log.row.success = Some(Exchange {
                        request: String::from_utf8_lossy(&payload).into_owned(),
                        response,
                    });
                    run.log.row.has_success = true;
                }
                return Ok(());
            }
        }
    }
}
