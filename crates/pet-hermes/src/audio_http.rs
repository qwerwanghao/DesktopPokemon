//! Crash-free loopback HTTP client for Hermes v1.1.2 Desktop Audio endpoints:
//! - `POST /api/audio/stt-lease`
//! - `POST /api/audio/transcribe`
//! - `POST /api/audio/speak`
//!
//! Uses a long-lived `hermes gateway tickets --serve --json` child process to mint
//! single-use `native-http` tickets sent in `x-hermes-gateway-ticket`.
//!
//! SECURITY INVARIANTS:
//! - Never sends an `Origin` header (`native_http.py` rejects any `Origin` with 401).
//! - Cleartext `http://` is restricted strictly to loopback hosts (`127.0.0.1`, `localhost`, `[::1]`).
//! - Raw stdout ticket lines and ticket strings are zeroized immediately after parsing;
//!   tickets are stored only in [`RedactedTicket`] and never logged.

use crate::discover::{resolve_hermes_binary, validate_profile_name};
use crate::error::{HermesError, RpcError};
use crate::protocol::decode_base64_bounded;
use crate::secret::RedactedTicket;
use async_trait::async_trait;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use zeroize::Zeroize;

pub const NATIVE_HTTP_TICKET_HEADER: &str = "x-hermes-gateway-ticket";
pub const MAX_AUDIO_UPLOAD_BYTES: usize = 16 * 1024 * 1024;
const TICKET_DAEMON_IO_TIMEOUT: Duration = Duration::from_secs(10);
const STT_LEASE_TIMEOUT: Duration = Duration::from_secs(15);
const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(45);
const SPEAK_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_HTTP_RESPONSE_BYTES: usize = 24 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSttLeaseResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub warmed: Option<bool>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioTranscribeResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub transcript: String,
    #[serde(default)]
    pub provider: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSpeakResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub data_url: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub provider: Option<String>,
}

/// Validates that a Hermes gateway HTTP `api_origin` uses `http://` strictly on loopback
/// or `https://` for remote hosts. Rejects non-loopback cleartext `http://` and all other schemes.
pub fn validate_gateway_http_origin(raw: &str) -> Result<url::Url, HermesError> {
    let parsed = url::Url::parse(raw.trim())
        .map_err(|e| HermesError::InvalidUrl(format!("failed to parse HTTP origin: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(HermesError::InvalidUrl(format!(
            "unsupported scheme '{}'; expected http or https",
            parsed.scheme()
        )));
    }
    let Some(host) = parsed.host() else {
        return Err(HermesError::InvalidUrl(
            "HTTP origin is missing host".into(),
        ));
    };
    if parsed.scheme() == "http" {
        let is_loopback = match host {
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
            url::Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        };
        if !is_loopback {
            return Err(HermesError::InvalidUrl(
                "cleartext http:// is only allowed for loopback hosts; use https:// for remote origins"
                    .into(),
            ));
        }
    }
    Ok(parsed)
}

fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            let hex = format!("{byte:02X}");
            out.push_str(&hex);
        }
    }
    out
}

fn normalize_profile(profile: Option<&str>) -> Result<Option<String>, HermesError> {
    let Some(raw) = profile.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let valid = validate_profile_name(raw)?;
    if valid == "default" {
        Ok(None)
    } else {
        Ok(Some(valid.to_owned()))
    }
}

/// Ticket minting lease returned by a [`TicketSource`].
pub struct MintedTicket {
    pub origin: url::Url,
    pub ticket: RedactedTicket,
}

#[async_trait]
pub trait TicketSource: Send + Sync {
    async fn mint_native_http(&self, profile: Option<&str>) -> Result<MintedTicket, HermesError>;
    async fn reset(&self);
}

#[derive(Deserialize)]
struct TicketHelloEndpoint {
    api_origin: String,
}

#[derive(Deserialize)]
struct TicketHelloLine {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    protocol: Option<u32>,
    #[serde(default)]
    endpoint: Option<TicketHelloEndpoint>,
    #[serde(default)]
    error: Option<TicketErrorBody>,
}

#[derive(Deserialize)]
struct TicketErrorBody {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize)]
struct TicketReplyLine {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    error: Option<TicketErrorBody>,
}

struct TicketDaemon {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    origin: url::Url,
    next_id: u64,
}

impl TicketDaemon {
    async fn spawn(binary_override: Option<&std::path::Path>) -> Result<Self, HermesError> {
        let binary = resolve_hermes_binary(binary_override)?;
        let mut cmd = Command::new(&binary);
        cmd.args(["gateway", "tickets", "--serve", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| HermesError::CommandFailed {
            exit_code: None,
            message: format!("failed to spawn hermes gateway tickets: {e}"),
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| HermesError::CommandFailed {
                exit_code: None,
                message: "missing stdin pipe for ticket daemon".into(),
            })?;
        let stdout_pipe = child
            .stdout
            .take()
            .ok_or_else(|| HermesError::CommandFailed {
                exit_code: None,
                message: "missing stdout pipe for ticket daemon".into(),
            })?;
        let mut stdout = BufReader::new(stdout_pipe);

        let mut hello_line = String::new();
        let read_res =
            tokio::time::timeout(TICKET_DAEMON_IO_TIMEOUT, stdout.read_line(&mut hello_line)).await;
        let bytes = match read_res {
            Ok(Ok(n)) => n,
            Ok(Err(e)) => {
                hello_line.zeroize();
                let _ = child.kill().await;
                return Err(HermesError::Transport(format!(
                    "failed reading ticket daemon hello: {e}"
                )));
            }
            Err(_) => {
                hello_line.zeroize();
                let _ = child.kill().await;
                return Err(HermesError::CommandTimeout {
                    command: "hermes gateway tickets --serve --json".into(),
                    timeout_secs: TICKET_DAEMON_IO_TIMEOUT.as_secs(),
                });
            }
        };
        if bytes == 0 {
            hello_line.zeroize();
            let _ = child.kill().await;
            return Err(HermesError::Disconnected(
                "ticket daemon exited before hello".into(),
            ));
        }

        let parsed: Result<TicketHelloLine, _> = serde_json::from_str(hello_line.trim());
        hello_line.zeroize();
        let hello = match parsed {
            Ok(h) => h,
            Err(e) => {
                let _ = child.kill().await;
                return Err(HermesError::CommandFailed {
                    exit_code: None,
                    message: format!("invalid ticket daemon hello JSON: {e}"),
                });
            }
        };

        if hello.kind != "hello" {
            let _ = child.kill().await;
            let code = hello
                .error
                .as_ref()
                .and_then(|e| e.code.as_deref())
                .unwrap_or("ticket_daemon_error");
            let msg = hello
                .error
                .as_ref()
                .and_then(|e| e.message.as_deref())
                .unwrap_or("hermes gateway tickets unavailable");
            return Err(HermesError::AttachRefused {
                state: code.into(),
                reason_code: Some(code.into()),
                detail: None,
                message: msg.into(),
                exit_code: None,
            });
        }

        if let Some(proto) = hello.protocol {
            if proto != 1 {
                let _ = child.kill().await;
                return Err(HermesError::ProtocolMismatch {
                    expected: "tickets-v1".into(),
                    actual: Some(format!("tickets-v{proto}")),
                });
            }
        }

        let origin_raw =
            hello
                .endpoint
                .map(|ep| ep.api_origin)
                .ok_or_else(|| HermesError::CommandFailed {
                    exit_code: None,
                    message: "ticket daemon hello missing endpoint.api_origin".into(),
                })?;
        let origin = match validate_gateway_http_origin(&origin_raw) {
            Ok(u) => u,
            Err(e) => {
                let _ = child.kill().await;
                return Err(e);
            }
        };

        Ok(Self {
            child,
            stdin,
            stdout,
            origin,
            next_id: 1,
        })
    }

    async fn mint(&mut self, profile: Option<&str>) -> Result<MintedTicket, HermesError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let mut req = json!({
            "id": id,
            "purpose": "native-http",
        });
        if let Some(prof) = profile {
            req["profile"] = Value::String(prof.to_owned());
        }
        let mut line = req.to_string();
        line.push('\n');

        tokio::time::timeout(
            TICKET_DAEMON_IO_TIMEOUT,
            self.stdin.write_all(line.as_bytes()),
        )
        .await
        .map_err(|_| HermesError::CommandTimeout {
            command: "hermes gateway tickets mint write".into(),
            timeout_secs: TICKET_DAEMON_IO_TIMEOUT.as_secs(),
        })?
        .map_err(|e| HermesError::Disconnected(format!("ticket daemon stdin closed: {e}")))?;

        tokio::time::timeout(TICKET_DAEMON_IO_TIMEOUT, self.stdin.flush())
            .await
            .map_err(|_| HermesError::CommandTimeout {
                command: "hermes gateway tickets mint flush".into(),
                timeout_secs: TICKET_DAEMON_IO_TIMEOUT.as_secs(),
            })?
            .map_err(|e| HermesError::Disconnected(format!("ticket daemon flush failed: {e}")))?;

        let mut reply_line = String::new();
        let read_bytes = tokio::time::timeout(
            TICKET_DAEMON_IO_TIMEOUT,
            self.stdout.read_line(&mut reply_line),
        )
        .await
        .map_err(|_| {
            reply_line.zeroize();
            HermesError::CommandTimeout {
                command: "hermes gateway tickets mint read".into(),
                timeout_secs: TICKET_DAEMON_IO_TIMEOUT.as_secs(),
            }
        })?
        .map_err(|e| {
            reply_line.zeroize();
            HermesError::Disconnected(format!("ticket daemon stdout error: {e}"))
        })?;

        if read_bytes == 0 {
            reply_line.zeroize();
            return Err(HermesError::Disconnected(
                "ticket daemon closed stdout".into(),
            ));
        }

        let parsed: Result<TicketReplyLine, _> = serde_json::from_str(reply_line.trim());
        reply_line.zeroize();
        let mut reply = parsed.map_err(|e| HermesError::CommandFailed {
            exit_code: None,
            message: format!("invalid ticket reply JSON: {e}"),
        })?;

        if let Some(ref reply_id) = reply.id {
            if reply_id.as_u64() != Some(id) {
                if let Some(mut t) = reply.ticket.take() {
                    t.zeroize();
                }
                return Err(HermesError::CommandFailed {
                    exit_code: None,
                    message: "ticket daemon reply id mismatch".into(),
                });
            }
        }

        if !reply.ok {
            if let Some(mut t) = reply.ticket.take() {
                t.zeroize();
            }
            let code = reply
                .error
                .as_ref()
                .and_then(|e| e.code.as_deref())
                .unwrap_or("ticket_unavailable");
            let msg = reply
                .error
                .as_ref()
                .and_then(|e| e.message.as_deref())
                .unwrap_or("ticket mint failed");
            return Err(HermesError::Rpc(RpcError {
                code: 401,
                message: msg.to_owned(),
                data: Some(json!({ "reason": code })),
            }));
        }

        let mut raw_ticket = reply.ticket.take().ok_or_else(|| {
            HermesError::InvalidSecret("ticket daemon reply missing ticket".into())
        })?;
        let ticket = RedactedTicket::new(raw_ticket.clone());
        raw_ticket.zeroize();
        let ticket = ticket?;
        Ok(MintedTicket {
            origin: self.origin.clone(),
            ticket,
        })
    }

    async fn shutdown(mut self) {
        let _ = self.stdin.shutdown().await;
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

struct CliTicketSource {
    binary_override: Option<PathBuf>,
    daemon: Mutex<Option<TicketDaemon>>,
}

impl CliTicketSource {
    fn new(binary_override: Option<PathBuf>) -> Self {
        Self {
            binary_override,
            daemon: Mutex::new(None),
        }
    }
}

#[async_trait]
impl TicketSource for CliTicketSource {
    async fn mint_native_http(&self, profile: Option<&str>) -> Result<MintedTicket, HermesError> {
        let mut guard = self.daemon.lock().await;
        if guard.is_none() {
            *guard = Some(TicketDaemon::spawn(self.binary_override.as_deref()).await?);
        }
        match guard
            .as_mut()
            .expect("daemon initialized")
            .mint(profile)
            .await
        {
            Ok(minted) => Ok(minted),
            Err(err) => {
                // Drop broken daemon cleanly so caller retry spawns a fresh one.
                if let Some(stale) = guard.take() {
                    stale.shutdown().await;
                }
                Err(err)
            }
        }
    }

    async fn reset(&self) {
        let stale = { self.daemon.lock().await.take() };
        if let Some(daemon) = stale {
            daemon.shutdown().await;
        }
    }
}

fn should_retry_audio_error(err: &HermesError) -> bool {
    match err {
        HermesError::Disconnected(_) => true,
        HermesError::Transport(msg) => {
            let lower = msg.to_ascii_lowercase();
            lower.contains("refused")
                || lower.contains("reset")
                || lower.contains("broken pipe")
                || lower.contains("connection closed")
                || lower.contains("connect")
        }
        HermesError::Rpc(rpc) => {
            rpc.code == StatusCode::UNAUTHORIZED.as_u16() as i32
                || rpc.reason() == Some("ticket_unavailable")
        }
        _ => false,
    }
}

fn extract_fastapi_error_detail(status: StatusCode, body: &[u8]) -> String {
    if let Ok(val) = serde_json::from_slice::<Value>(body) {
        if let Some(detail) = val.get("detail") {
            if let Some(s) = detail.as_str() {
                return s.trim().to_owned();
            }
            if let Some(msg) = detail.get("message").and_then(Value::as_str) {
                return msg.trim().to_owned();
            }
            return detail.to_string();
        }
        if let Some(err) = val.get("error").and_then(Value::as_str) {
            return err.trim().to_owned();
        }
    }
    let text = String::from_utf8_lossy(body);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        format!("HTTP {}", status.as_u16())
    } else {
        trimmed.chars().take(400).collect()
    }
}

/// Persistent client for Hermes Desktop Audio HTTP endpoints (`stt-lease`, `transcribe`, `speak`).
#[derive(Clone)]
pub struct HermesAudioHttpClient {
    source: Arc<dyn TicketSource>,
}

impl Default for HermesAudioHttpClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HermesAudioHttpClient {
    pub fn new() -> Self {
        Self {
            source: Arc::new(CliTicketSource::new(None)),
        }
    }

    pub fn with_binary_override(binary_override: Option<PathBuf>) -> Self {
        Self {
            source: Arc::new(CliTicketSource::new(binary_override)),
        }
    }

    pub fn with_ticket_source(source: Arc<dyn TicketSource>) -> Self {
        Self { source }
    }

    /// Kill and clear the cached `hermes gateway tickets --serve` daemon cleanly.
    pub async fn reset(&self) {
        self.source.reset().await;
    }

    pub async fn stt_lease(
        &self,
        lease: &str,
        active: bool,
        profile: Option<&str>,
    ) -> Result<AudioSttLeaseResult, HermesError> {
        let prof = normalize_profile(profile)?;
        let body = json!({
            "lease": lease,
            "active": active,
        });
        self.post_json(
            "/api/audio/stt-lease",
            prof.as_deref(),
            &body,
            STT_LEASE_TIMEOUT,
        )
        .await
    }

    pub async fn transcribe(
        &self,
        data_url: &str,
        mime_type: &str,
        profile: Option<&str>,
    ) -> Result<AudioTranscribeResult, HermesError> {
        let prof = normalize_profile(profile)?;
        let trimmed = data_url.trim();
        if !trimmed.starts_with("data:") || !trimmed.contains(";base64,") {
            return Err(HermesError::Rpc(RpcError {
                code: 400,
                message: "invalid audio data URL".into(),
                data: None,
            }));
        }
        // Validate decoded upload bound without retaining decoded bytes.
        let _ = decode_base64_bounded(trimmed, MAX_AUDIO_UPLOAD_BYTES)?;
        let body = json!({
            "data_url": trimmed,
            "mime_type": mime_type.trim(),
        });
        self.post_json(
            "/api/audio/transcribe",
            prof.as_deref(),
            &body,
            TRANSCRIBE_TIMEOUT,
        )
        .await
    }

    pub async fn speak(
        &self,
        text: &str,
        profile: Option<&str>,
    ) -> Result<AudioSpeakResult, HermesError> {
        let prof = normalize_profile(profile)?;
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(HermesError::Rpc(RpcError {
                code: 400,
                message: "text is required".into(),
                data: None,
            }));
        }
        let body = json!({ "text": trimmed });
        self.post_json("/api/audio/speak", prof.as_deref(), &body, SPEAK_TIMEOUT)
            .await
    }

    async fn post_json<T: DeserializeOwned>(
        &self,
        path: &str,
        profile: Option<&str>,
        payload: &Value,
        timeout: Duration,
    ) -> Result<T, HermesError> {
        let body_bytes = serde_json::to_vec(payload)?;
        for attempt in 0..2 {
            match self
                .post_json_once(path, profile, body_bytes.clone(), timeout)
                .await
            {
                Ok(parsed) => return Ok(parsed),
                Err(err) if attempt == 0 && should_retry_audio_error(&err) => {
                    self.source.reset().await;
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!("retry loop always returns on attempt 1")
    }

    async fn post_json_once<T: DeserializeOwned>(
        &self,
        path: &str,
        profile: Option<&str>,
        body_bytes: Vec<u8>,
        timeout: Duration,
    ) -> Result<T, HermesError> {
        let minted = self.source.mint_native_http(profile).await?;
        let origin = validate_gateway_http_origin(minted.origin.as_str())?;
        if origin.scheme() == "https" {
            return Err(HermesError::Transport(
                "TLS audio HTTP origins are not supported in local-only loopback client".into(),
            ));
        }

        let host_str = origin
            .host_str()
            .ok_or_else(|| HermesError::InvalidUrl("HTTP origin missing host".into()))?;
        let port = origin.port().unwrap_or(80);
        let connect_addr = match origin.host() {
            Some(url::Host::Ipv6(ip)) => format!("[{ip}]:{port}"),
            _ => format!("{host_str}:{port}"),
        };
        let host_header = if origin.port().is_some() {
            connect_addr.clone()
        } else if matches!(origin.host(), Some(url::Host::Ipv6(_))) {
            format!("[{host_str}]")
        } else {
            host_str.to_owned()
        };

        let request_target = match profile {
            Some(p) => format!("{path}?profile={}", encode_query_component(p)),
            None => path.to_owned(),
        };

        let op = async {
            let stream = TcpStream::connect(&connect_addr)
                .await
                .map_err(|e| HermesError::Transport(format!("audio HTTP connect failed: {e}")))?;
            let io = TokioIo::new(stream);
            let (mut sender, conn) = http1::handshake(io)
                .await
                .map_err(|e| HermesError::Transport(format!("audio HTTP handshake failed: {e}")))?;
            let mut conn_task = tokio::spawn(async move {
                let _ = conn.await;
            });

            // Explicitly omit any `Origin` header: Hermes `native_http.py` refuses
            // any request carrying `Origin` with 401.
            let req = Request::builder()
                .method(Method::POST)
                .uri(&request_target)
                .header("host", host_header)
                .header("content-type", "application/json")
                .header("accept", "application/json")
                .header("connection", "close")
                .header(NATIVE_HTTP_TICKET_HEADER, minted.ticket.expose())
                .body(Full::new(Bytes::from(body_bytes)))
                .map_err(|e| HermesError::Transport(format!("audio HTTP build failed: {e}")))?;

            let res = sender
                .send_request(req)
                .await
                .map_err(|e| HermesError::Transport(format!("audio HTTP send failed: {e}")))?;
            let status = res.status();
            let collected = res
                .into_body()
                .collect()
                .await
                .map_err(|e| HermesError::Transport(format!("audio HTTP body read failed: {e}")))?
                .to_bytes();
            drop(sender);
            if tokio::time::timeout(Duration::from_millis(150), &mut conn_task)
                .await
                .is_err()
            {
                conn_task.abort();
            }

            if collected.len() > MAX_HTTP_RESPONSE_BYTES {
                return Err(HermesError::ContentTooLarge {
                    actual: collected.len(),
                    max: MAX_HTTP_RESPONSE_BYTES,
                });
            }

            if !status.is_success() {
                let detail = extract_fastapi_error_detail(status, &collected);
                return Err(HermesError::Rpc(RpcError {
                    code: status.as_u16() as i32,
                    message: detail,
                    data: None,
                }));
            }

            let parsed: T = serde_json::from_slice(&collected)?;
            Ok(parsed)
        };

        tokio::time::timeout(timeout, op)
            .await
            .map_err(|_| HermesError::CommandTimeout {
                command: format!("POST {path}"),
                timeout_secs: timeout.as_secs(),
            })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::Response;
    use hyper::body::Incoming;
    use hyper::server::conn::http1 as server_http1;
    use hyper::service::service_fn;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    #[derive(Clone, Default)]
    struct CapturedReq {
        uri: String,
        ticket: Option<String>,
        connection: Option<String>,
        has_origin: bool,
        body: Value,
    }

    async fn spawn_mock_audio_server(
        handler: impl Fn(CapturedReq, usize) -> (StatusCode, Value) + Send + Sync + 'static,
    ) -> (
        url::Url,
        Arc<Mutex<Vec<CapturedReq>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let origin = url::Url::parse(&format!("http://{addr}")).unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_clone = Arc::clone(&captured);
        let counter = Arc::new(AtomicUsize::new(0));
        let handler = Arc::new(handler);

        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let captured_conn = Arc::clone(&captured_clone);
                let counter_conn = Arc::clone(&counter);
                let handler_conn = Arc::clone(&handler);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: Request<Incoming>| {
                        let captured_req = Arc::clone(&captured_conn);
                        let counter_req = Arc::clone(&counter_conn);
                        let handler_req = Arc::clone(&handler_conn);
                        async move {
                            let uri = req.uri().to_string();
                            let ticket = req
                                .headers()
                                .get(NATIVE_HTTP_TICKET_HEADER)
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_owned);
                            let connection = req
                                .headers()
                                .get("connection")
                                .and_then(|v| v.to_str().ok())
                                .map(str::to_owned);
                            let has_origin = req.headers().contains_key("origin");
                            let bytes = req
                                .into_body()
                                .collect()
                                .await
                                .map(|b| b.to_bytes())
                                .unwrap_or_default();
                            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                            let idx = counter_req.fetch_add(1, Ordering::SeqCst);
                            let cap = CapturedReq {
                                uri,
                                ticket,
                                connection,
                                has_origin,
                                body,
                            };
                            captured_req.lock().await.push(cap.clone());
                            let (status, json_body) = handler_req(cap, idx);
                            let out = serde_json::to_vec(&json_body).unwrap();
                            Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(status)
                                    .header("content-type", "application/json")
                                    .body(Full::new(Bytes::from(out)))
                                    .unwrap(),
                            )
                        }
                    });
                    let _ = server_http1::Builder::new().serve_connection(io, svc).await;
                });
            }
        });
        (origin, captured, task)
    }

    struct MockTicketSource {
        origin: url::Url,
        mints: AtomicUsize,
        resets: AtomicUsize,
        fail_first_eof: bool,
    }

    #[async_trait]
    impl TicketSource for MockTicketSource {
        async fn mint_native_http(
            &self,
            _profile: Option<&str>,
        ) -> Result<MintedTicket, HermesError> {
            let n = self.mints.fetch_add(1, Ordering::SeqCst);
            if self.fail_first_eof && n == 0 {
                return Err(HermesError::Disconnected("simulated daemon eof".into()));
            }
            Ok(MintedTicket {
                origin: self.origin.clone(),
                ticket: RedactedTicket::new(format!("ticket-{n}")).unwrap(),
            })
        }

        async fn reset(&self) {
            self.resets.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn validates_http_origins_strictly() {
        assert!(validate_gateway_http_origin("http://127.0.0.1:8642").is_ok());
        assert!(validate_gateway_http_origin("http://localhost:8642").is_ok());
        assert!(validate_gateway_http_origin("http://[::1]:8642").is_ok());
        assert!(validate_gateway_http_origin("https://hermes.example.com").is_ok());
        assert!(matches!(
            validate_gateway_http_origin("http://192.168.1.9:8642"),
            Err(HermesError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_gateway_http_origin("http://example.com"),
            Err(HermesError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_gateway_http_origin("ftp://127.0.0.1:21"),
            Err(HermesError::InvalidUrl(_))
        ));
    }

    #[tokio::test]
    async fn audio_http_calls_all_three_endpoints_with_profile_ticket_and_no_origin() {
        let (origin, captured, server) = spawn_mock_audio_server(|req, _| {
            if req.uri.starts_with("/api/audio/stt-lease") {
                (
                    StatusCode::OK,
                    json!({ "ok": true, "provider": "local", "warmed": true, "action": "cached" }),
                )
            } else if req.uri.starts_with("/api/audio/transcribe") {
                (
                    StatusCode::OK,
                    json!({ "ok": true, "transcript": "你好皮卡丘", "provider": "local" }),
                )
            } else if req.uri.starts_with("/api/audio/speak") {
                (
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "data_url": "data:audio/mpeg;base64,SUQz",
                        "mime_type": "audio/mpeg",
                        "provider": "edge"
                    }),
                )
            } else {
                (StatusCode::NOT_FOUND, json!({ "detail": "missing" }))
            }
        })
        .await;

        let source = Arc::new(MockTicketSource {
            origin,
            mints: AtomicUsize::new(0),
            resets: AtomicUsize::new(0),
            fail_first_eof: false,
        });
        let client = HermesAudioHttpClient::with_ticket_source(source);

        let lease = client
            .stt_lease("desktop-pokemon:voice", true, Some("u76ae-u5361-u4e18"))
            .await
            .unwrap();
        assert!(lease.ok);
        assert_eq!(lease.provider.as_deref(), Some("local"));

        let tr = client
            .transcribe(
                "data:audio/wav;base64,UklGRg==",
                "audio/wav",
                Some("default"),
            )
            .await
            .unwrap();
        assert_eq!(tr.transcript, "你好皮卡丘");

        let sp = client
            .speak("Hello Pikachu", Some("u76ae-u5361-u4e18"))
            .await
            .unwrap();
        assert_eq!(sp.mime_type, "audio/mpeg");
        assert_eq!(sp.provider.as_deref(), Some("edge"));

        let reqs = captured.lock().await;
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[0].uri,
            "/api/audio/stt-lease?profile=u76ae-u5361-u4e18"
        );
        assert_eq!(reqs[1].uri, "/api/audio/transcribe");
        assert_eq!(reqs[2].uri, "/api/audio/speak?profile=u76ae-u5361-u4e18");
        assert_eq!(reqs[0].body["lease"], "desktop-pokemon:voice");
        assert_eq!(reqs[0].body["active"], true);
        assert_eq!(reqs[1].body["mime_type"], "audio/wav");
        assert_eq!(reqs[2].body["text"], "Hello Pikachu");
        for (i, r) in reqs.iter().enumerate() {
            assert!(!r.has_origin, "Origin header MUST NOT be sent");
            assert_eq!(r.connection.as_deref(), Some("close"));
            assert_eq!(r.ticket.as_deref(), Some(format!("ticket-{i}").as_str()));
        }
        server.abort();
    }

    #[tokio::test]
    async fn audio_http_surfaces_400_detail_without_retrying_and_retries_401_and_eof() {
        let (origin, captured, server) = spawn_mock_audio_server(|req, idx| {
            if req.uri.starts_with("/api/audio/speak") && idx == 0 {
                return (
                    StatusCode::BAD_REQUEST,
                    json!({ "detail": "TTS chunk 1 failed (edge): NoAudioReceived" }),
                );
            }
            if req.uri.starts_with("/api/audio/stt-lease") && idx == 1 {
                return (StatusCode::UNAUTHORIZED, json!({ "detail": "expired" }));
            }
            (
                StatusCode::OK,
                json!({ "ok": true, "provider": "local", "warmed": true }),
            )
        })
        .await;

        let source = Arc::new(MockTicketSource {
            origin: origin.clone(),
            mints: AtomicUsize::new(0),
            resets: AtomicUsize::new(0),
            fail_first_eof: false,
        });
        let client =
            HermesAudioHttpClient::with_ticket_source(Arc::clone(&source) as Arc<dyn TicketSource>);

        // 400 returns FastAPI detail cleanly without retry.
        let err = client.speak("你好", None).await.unwrap_err();
        match err {
            HermesError::Rpc(rpc) => {
                assert_eq!(rpc.code, 400);
                assert!(rpc.message.contains("NoAudioReceived"));
            }
            other => panic!("expected Rpc 400, got {other:?}"),
        }
        assert_eq!(source.resets.load(Ordering::SeqCst), 0);

        // 401 resets daemon and retries once cleanly.
        let lease = client.stt_lease("k", true, None).await.unwrap();
        assert!(lease.ok);
        assert_eq!(source.resets.load(Ordering::SeqCst), 1);
        assert_eq!(captured.lock().await.len(), 3);
        server.abort();

        // EOF on mint resets and retries once cleanly.
        let (origin2, _, server2) = spawn_mock_audio_server(|_, _| {
            (StatusCode::OK, json!({ "ok": true, "provider": "local" }))
        })
        .await;
        let eof_source = Arc::new(MockTicketSource {
            origin: origin2,
            mints: AtomicUsize::new(0),
            resets: AtomicUsize::new(0),
            fail_first_eof: true,
        });
        let eof_client = HermesAudioHttpClient::with_ticket_source(
            Arc::clone(&eof_source) as Arc<dyn TicketSource>
        );
        let res = eof_client.stt_lease("k", true, None).await.unwrap();
        assert!(res.ok);
        assert_eq!(eof_source.resets.load(Ordering::SeqCst), 1);
        assert_eq!(eof_source.mints.load(Ordering::SeqCst), 2);
        server2.abort();
    }
}
