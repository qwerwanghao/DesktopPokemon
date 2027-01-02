//! [V1-Optional] Loopback lifecycle controller for an optional local Qwen3-TTS server (`PokemonLocalTTS`).
//!
//! Uses existing `hyper` 1 HTTP/1.1 client strictly on `127.0.0.1` with bounded reads.
//! Process launch/stop and user-level autostart delegate to `pet-platform`.

use crate::error::HermesError;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Empty};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use pet_platform::{
    get_named_autostart, local_service_autostart_supported, set_named_autostart,
    spawn_detached_service, stop_matching_service_processes, LocalServicePaths,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

pub const LOCAL_TTS_DEFAULT_HOST: &str = "127.0.0.1";
pub const LOCAL_TTS_DEFAULT_PORT: u16 = 18890;
pub const LOCAL_TTS_AUTOSTART_NAME: &str = "PokemonLocalTTS";
pub const LOCAL_TTS_LEGACY_TASK_NAME: &str = "PokemonLocalTTS";
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
const START_POLL_INTERVAL: Duration = Duration::from_millis(500);
const START_WAIT_TIMEOUT: Duration = Duration::from_secs(60);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(250);
const STOP_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HEALTH_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalTtsStatus {
    pub installed: bool,
    pub running: bool,
    pub ready: bool,
    pub autostart: bool,
    pub autostart_supported: bool,
    pub model: Option<String>,
    pub device: Option<String>,
    pub voices: Vec<String>,
    pub vram_allocated_mb: Option<f64>,
    pub error: Option<String>,
}

impl Default for LocalTtsStatus {
    fn default() -> Self {
        Self {
            installed: false,
            running: false,
            ready: false,
            autostart: false,
            autostart_supported: local_service_autostart_supported(),
            model: None,
            device: None,
            voices: Vec::new(),
            vram_allocated_mb: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LocalTtsConfig {
    pub root_dir: PathBuf,
    pub port: u16,
}

impl LocalTtsConfig {
    pub fn default_user_install() -> Self {
        let base = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_default();
        Self {
            root_dir: base.join(".local").join("pokemon-tts"),
            port: LOCAL_TTS_DEFAULT_PORT,
        }
    }

    pub fn resolve_service_paths(&self) -> Option<LocalServicePaths> {
        let script = self.root_dir.join("server.py");
        if !script.is_file() {
            return None;
        }
        let candidates = if cfg!(windows) {
            [
                self.root_dir
                    .join("venv")
                    .join("Scripts")
                    .join("pythonw.exe"),
                self.root_dir
                    .join("venv")
                    .join("Scripts")
                    .join("python.exe"),
            ]
        } else {
            [
                self.root_dir.join("venv").join("bin").join("python"),
                self.root_dir.join("venv").join("bin").join("python3"),
            ]
        };
        let executable = candidates.into_iter().find(|p| p.is_file())?;
        Some(LocalServicePaths {
            root_dir: self.root_dir.clone(),
            executable,
            script,
        })
    }

    fn build_autostart_command(paths: &LocalServicePaths) -> String {
        format!(
            "\"{}\" \"{}\"",
            paths.executable.display(),
            paths.script.display()
        )
    }

    pub async fn status(&self) -> LocalTtsStatus {
        let installed = self.resolve_service_paths().is_some();
        let autostart_supported = local_service_autostart_supported();
        let health = probe_health(self.port, HEALTH_TIMEOUT).await;
        let (autostart, autostart_error) = if installed {
            match get_named_autostart(LOCAL_TTS_AUTOSTART_NAME, Some(LOCAL_TTS_LEGACY_TASK_NAME)) {
                Ok(v) => (v, None),
                Err(e) => (false, Some(e.to_string())),
            }
        } else {
            (false, None)
        };

        let running = health.is_some();
        let (ready, model, device, voices, vram_allocated_mb) = match health {
            Some(h) => (h.ready, h.model, h.device, h.voices, h.vram_allocated_mb),
            None => (false, None, None, Vec::new(), None),
        };

        LocalTtsStatus {
            installed,
            running,
            ready,
            autostart,
            autostart_supported,
            model,
            device,
            voices,
            vram_allocated_mb,
            error: autostart_error,
        }
    }

    pub async fn start(&self) -> Result<LocalTtsStatus, HermesError> {
        let Some(paths) = self.resolve_service_paths() else {
            return Err(HermesError::CommandFailed {
                exit_code: None,
                message: "未在本机检测到本地语音合成服务（PokemonLocalTTS）。".into(),
            });
        };

        if let Some(health) = probe_health(self.port, HEALTH_TIMEOUT).await {
            if health.ready {
                return Ok(self.status().await);
            }
        } else {
            spawn_detached_service(&paths).map_err(|e| HermesError::CommandFailed {
                exit_code: None,
                message: format!("启动本地语音合成服务失败：{e}"),
            })?;
        }

        let deadline = Instant::now() + START_WAIT_TIMEOUT;
        while Instant::now() < deadline {
            if let Some(health) = probe_health(self.port, HEALTH_TIMEOUT).await {
                if health.ready {
                    return Ok(self.status().await);
                }
            }
            tokio::time::sleep(START_POLL_INTERVAL).await;
        }

        let mut current = self.status().await;
        current.installed = true;
        current.running = true;
        current.ready = false;
        current.error =
            Some("服务正在后台加载模型（约需 20–30 秒），请稍后点击「刷新状态」确认。".into());
        Ok(current)
    }

    pub async fn stop(&self) -> Result<LocalTtsStatus, HermesError> {
        let Some(paths) = self.resolve_service_paths() else {
            return Err(HermesError::CommandFailed {
                exit_code: None,
                message: "未在本机检测到本地语音合成服务（PokemonLocalTTS）。".into(),
            });
        };

        stop_matching_service_processes(&paths.script).map_err(|e| HermesError::CommandFailed {
            exit_code: None,
            message: format!("停止本地语音合成服务失败：{e}"),
        })?;

        let deadline = Instant::now() + STOP_WAIT_TIMEOUT;
        while Instant::now() < deadline {
            if probe_health(self.port, HEALTH_TIMEOUT).await.is_none() {
                return Ok(self.status().await);
            }
            tokio::time::sleep(STOP_POLL_INTERVAL).await;
        }

        let mut current = self.status().await;
        if current.running {
            current.error = Some("服务进程尚未退出，请稍后刷新或手动检查。".into());
        }
        Ok(current)
    }

    pub async fn set_autostart(&self, enabled: bool) -> Result<LocalTtsStatus, HermesError> {
        let command_line = if enabled {
            let Some(paths) = self.resolve_service_paths() else {
                return Err(HermesError::CommandFailed {
                    exit_code: None,
                    message: "未在本机检测到本地语音合成服务（PokemonLocalTTS）。".into(),
                });
            };
            Self::build_autostart_command(&paths)
        } else {
            String::new()
        };

        set_named_autostart(
            LOCAL_TTS_AUTOSTART_NAME,
            &command_line,
            Some(LOCAL_TTS_LEGACY_TASK_NAME),
            enabled,
        )
        .map_err(|e| HermesError::CommandFailed {
            exit_code: None,
            message: e.to_string(),
        })?;

        Ok(self.status().await)
    }
}

#[derive(Debug, Deserialize)]
struct HealthPayload {
    #[serde(default)]
    ready: bool,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    voices: Vec<String>,
    #[serde(default)]
    vram_allocated_mb: Option<f64>,
}

async fn probe_health(port: u16, timeout: Duration) -> Option<HealthPayload> {
    tokio::time::timeout(timeout, probe_health_inner(port))
        .await
        .ok()
        .flatten()
}

async fn probe_health_inner(port: u16) -> Option<HealthPayload> {
    let stream = TcpStream::connect((LOCAL_TTS_DEFAULT_HOST, port))
        .await
        .ok()?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io).await.ok()?;
    let conn_task = tokio::spawn(async move {
        let _ = conn.await;
    });

    let req = Request::builder()
        .method(Method::GET)
        .uri("/health")
        .header("host", format!("{LOCAL_TTS_DEFAULT_HOST}:{port}"))
        .header("accept", "application/json")
        .header("connection", "close")
        .body(Empty::<Bytes>::new())
        .ok()?;

    let resp = sender.send_request(req).await.ok()?;
    if resp.status() != StatusCode::OK {
        conn_task.abort();
        return None;
    }

    let mut body = resp.into_body();
    let mut buf = Vec::new();
    while let Some(frame) = body.frame().await {
        let chunk = frame.ok()?.into_data().ok()?;
        if buf.len().saturating_add(chunk.len()) > MAX_HEALTH_RESPONSE_BYTES {
            conn_task.abort();
            return None;
        }
        buf.extend_from_slice(&chunk);
    }
    conn_task.abort();
    serde_json::from_slice::<HealthPayload>(&buf).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_fake_install(dir: &tempfile::TempDir) -> LocalTtsConfig {
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("server.py"), "# mock").unwrap();
        let py_path = if cfg!(windows) {
            let bin = root.join("venv").join("Scripts");
            std::fs::create_dir_all(&bin).unwrap();
            bin.join("pythonw.exe")
        } else {
            let bin = root.join("venv").join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            bin.join("python")
        };
        std::fs::write(py_path, "mock").unwrap();
        LocalTtsConfig {
            root_dir: root,
            port: 0,
        }
    }

    async fn spawn_mock_health_server(body: &'static str) -> (u16, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = sock.read(&mut req_buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        (port, handle)
    }

    #[tokio::test]
    async fn reports_not_installed_when_files_are_missing() {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = listener.local_addr().unwrap().port();
        drop(listener);

        let cfg = LocalTtsConfig {
            root_dir: dir.path().to_path_buf(),
            port: closed_port,
        };
        let status = cfg.status().await;
        assert!(!status.installed);
        assert!(!status.running);
        assert!(!status.ready);
        assert!(!status.autostart);
        assert!(cfg.start().await.is_err());
        assert!(cfg.stop().await.is_err());
        assert!(cfg.set_autostart(true).await.is_err());
    }

    #[tokio::test]
    async fn parses_live_loopback_health_and_short_circuits_start_when_ready() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = make_fake_install(&dir);
        let (port, handle) = spawn_mock_health_server(
            r#"{"status":"ok","ready":true,"model":"Qwen/Qwen3-TTS-12Hz-1.7B-Base","device":"cuda","voices":["gengar","pikachu"],"vram_allocated_mb":4341.6}"#,
        )
        .await;
        cfg.port = port;

        let status = cfg.status().await;
        assert!(status.installed);
        assert!(status.running);
        assert!(status.ready);
        assert_eq!(
            status.model.as_deref(),
            Some("Qwen/Qwen3-TTS-12Hz-1.7B-Base")
        );
        assert_eq!(status.device.as_deref(), Some("cuda"));
        assert_eq!(status.voices, vec!["gengar", "pikachu"]);
        assert_eq!(status.vram_allocated_mb, Some(4341.6));

        let started = cfg.start().await.unwrap();
        assert!(started.running);
        assert!(started.ready);
        handle.abort();
    }

    #[tokio::test]
    async fn reports_installed_but_stopped_when_port_is_closed() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = make_fake_install(&dir);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        cfg.port = listener.local_addr().unwrap().port();
        drop(listener);

        let status = cfg.status().await;
        assert!(status.installed);
        assert!(!status.running);
        assert!(!status.ready);
        assert_eq!(status.model, None);
    }
}
