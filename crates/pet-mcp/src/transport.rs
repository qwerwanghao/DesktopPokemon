use crate::{
    McpError::{self, *},
    LIMIT,
};
use pet_platform::{PlatformAdapter, SandboxedProcessSpec, SandboxedStdio};
use pet_security::SecretStore;
use reqwest::{
    header::{HeaderName, HeaderValue},
    Client,
};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};

// Check the original authority too. URL parsing canonicalizes aliases such as 127.1.
fn endpoint(raw: &str) -> Option<(reqwest::Url, bool)> {
    let url = reqwest::Url::parse(raw).ok()?;
    let (scheme, rest) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case(url.scheme()) {
        return None;
    }
    let authority = rest.split('/').next()?;
    if authority.is_empty()
        || raw.contains(['\\', '?', '#'])
        || authority.contains('@')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let host = url.host_str()?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]")
        && authority
            .to_ascii_lowercase()
            .strip_prefix(host)
            .is_some_and(|s| s.is_empty() || s.starts_with(':'));
    (url.scheme() == "https" || (url.scheme() == "http" && local)).then_some((url, local))
}

pub struct StdioConfig {
    pub platform: Arc<dyn PlatformAdapter>,
    pub binary_path: PathBuf,
    pub args: Vec<String>,
    pub env_allowlist: Vec<String>,
}
pub enum HttpAuth {
    Bearer,
    Header(String),
}

pub(super) enum Transport {
    Stdio {
        config: StdioConfig,
        session: Option<Box<SandboxedStdio>>,
    },
    Http(Box<Http>),
}

pub(super) struct Http {
    client: Client,
    url: reqwest::Url,
    auth: Option<(Arc<SecretStore>, HttpAuth)>,
    session: Option<HeaderValue>,
}
impl Transport {
    pub fn http(url: &str, auth: Option<(Arc<SecretStore>, HttpAuth)>) -> Result<Self, McpError> {
        let (url, _) = endpoint(url).ok_or(Configuration)?;
        let _ = rustls_graviola::default_provider().install_default();
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Configuration)?;
        Ok(Self::Http(Box::new(Http {
            client,
            url,
            auth,
            session: None,
        })))
    }
    pub fn reset(&mut self) {
        match self {
            Self::Stdio { session, .. } => *session = None,
            Self::Http(http) => http.session = None,
        }
    }
    pub async fn shutdown(&mut self, server: &str, version: Option<&str>) -> Result<(), McpError> {
        match self {
            Self::Stdio { session, .. } => {
                if let Some(pipe) = session.take() {
                    pipe.shutdown().await.map_err(|_| Disconnected)?;
                }
            }
            Self::Http(http) => {
                if http.session.is_some() {
                    let request =
                        http.headers(http.client.delete(http.url.clone()), server, version)?;
                    http.session = None;
                    let status = request.send().await.map_err(|_| Disconnected)?.status();
                    if !status.is_success() && status.as_u16() != 405 {
                        return Err(Status(status.as_u16()));
                    }
                }
            }
        }
        Ok(())
    }
    pub async fn exchange(
        &mut self,
        server: &str,
        version: Option<&str>,
        msg: Value,
    ) -> Result<Value, McpError> {
        match self {
            Self::Http(http) => http.exchange(server, version, msg).await,
            Self::Stdio { config, session } => {
                if session.is_none() {
                    let mut spec =
                        SandboxedProcessSpec::new(&config.binary_path, config.args.clone());
                    spec.env_allowlist = Some(config.env_allowlist.clone());
                    *session = Some(Box::new(
                        config
                            .platform
                            .spawn_sandboxed_stdio(spec)
                            .map_err(|_| Disconnected)?,
                    ));
                }
                // Holding the handle in this future also kills the process tree on
                // task abortion, when the outer caller keeps the client alive.
                let mut pipe = session.take().ok_or(Disconnected)?;
                pipe.write_line(msg.to_string().into_bytes())
                    .await
                    .map_err(|_| Disconnected)?;
                if msg.get("id").is_none() {
                    *session = Some(pipe);
                    return Ok(Value::Null);
                }
                let mut remaining = LIMIT;
                loop {
                    let line = pipe.read_line(remaining).await.map_err(|_| Disconnected)?;
                    if line.is_empty() {
                        return Err(Disconnected);
                    }
                    if line.len() > remaining {
                        return Err(Overflow);
                    }
                    remaining -= line.len();
                    if let Some(value) = decode(&line, &msg["id"])? {
                        *session = Some(pipe);
                        return Ok(value);
                    }
                }
            }
        }
    }
}

impl Http {
    fn headers(
        &self,
        mut req: reqwest::RequestBuilder,
        server: &str,
        version: Option<&str>,
    ) -> Result<reqwest::RequestBuilder, McpError> {
        if let Some(session) = &self.session {
            req = req.header("mcp-session-id", session);
        }
        if let Some(version) = version {
            req = req.header("mcp-protocol-version", version);
        }
        if let Some((store, auth)) = &self.auth {
            let (header, kind) = match auth {
                HttpAuth::Bearer => (reqwest::header::AUTHORIZATION, "bearer".to_owned()),
                HttpAuth::Header(key) => {
                    let header =
                        HeaderName::from_bytes(key.as_bytes()).map_err(|_| Configuration)?;
                    if !header.as_str().starts_with("x-") {
                        return Err(Configuration);
                    }
                    let kind = header.to_string();
                    (header, kind)
                }
            };
            let key = store
                .get_secret(server, &kind)
                .map_err(|_| Credential)?
                .ok_or(Credential)?;
            let secret = std::str::from_utf8(key.expose()).map_err(|_| Credential)?;
            let mut value = match auth {
                HttpAuth::Bearer => HeaderValue::from_str(&format!("Bearer {secret}")),
                HttpAuth::Header(_) => HeaderValue::from_str(secret),
            }
            .map_err(|_| Credential)?;
            value.set_sensitive(true);
            req = req.header(header, value);
        }
        Ok(req)
    }
    async fn exchange(
        &mut self,
        server: &str,
        version: Option<&str>,
        msg: Value,
    ) -> Result<Value, McpError> {
        let req = self.headers(self.client.post(self.url.clone()), server, version)?;
        let mut response = req
            .header("accept", "application/json, text/event-stream")
            .json(&msg)
            .send()
            .await
            .map_err(|_| Disconnected)?;
        let code = response.status();
        if code.is_server_error() || (code.as_u16() == 404 && self.session.is_some()) {
            return Err(Disconnected);
        }
        if !code.is_success() {
            return Err(Status(code.as_u16()));
        }
        if msg["method"] == "initialize" {
            self.session = response.headers().get("mcp-session-id").cloned();
            if let Some(id) = &mut self.session {
                id.set_sensitive(true);
            }
        }
        if msg.get("id").is_none() {
            return Ok(Value::Null);
        }
        let sse = response
            .headers()
            .get("content-type")
            .and_then(|s| s.to_str().ok())
            .is_some_and(|s| {
                s.split(';')
                    .next()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("text/event-stream"))
            });
        let mut bytes = Vec::new();
        let mut event = Vec::new();
        let mut total = 0;
        while let Some(chunk) = response.chunk().await.map_err(|_| Disconnected)? {
            total += chunk.len();
            if total > LIMIT {
                return Err(Overflow);
            }
            if !sse {
                bytes.extend_from_slice(&chunk);
                continue;
            }
            for part in chunk.split_inclusive(|b| *b == b'\n') {
                bytes.extend_from_slice(part);
                if !part.ends_with(b"\n") {
                    continue;
                }
                if let Some(data) = bytes.strip_prefix(b"data:") {
                    event.extend_from_slice(data);
                } else if (bytes == b"\n" || bytes == b"\r\n") && !event.is_empty() {
                    if let Some(value) = decode(&event, &msg["id"])? {
                        return Ok(value);
                    }
                    event.clear();
                }
                bytes.clear();
            }
        }
        if sse {
            if let Some(data) = bytes.strip_prefix(b"data:") {
                event.extend_from_slice(data);
            }
            bytes = event;
        }
        if bytes.is_empty() {
            return Err(Disconnected);
        }
        decode(&bytes, &msg["id"])?.ok_or(Protocol)
    }
}

fn decode(bytes: &[u8], id: &Value) -> Result<Option<Value>, McpError> {
    let msg: Value = serde_json::from_slice(bytes).map_err(|_| Protocol)?;
    if msg["jsonrpc"] != "2.0" {
        return Err(Protocol);
    }
    if msg.get("id").is_none() && msg["method"].is_string() {
        return Ok(None);
    }
    if &msg["id"] != id || msg.get("method").is_some() {
        return Err(Protocol);
    }
    if msg.get("error").is_some() {
        return Err(Rpc);
    }
    msg.get("result")
        .filter(|v| v.is_object())
        .cloned()
        .map(Some)
        .ok_or(Protocol)
}
