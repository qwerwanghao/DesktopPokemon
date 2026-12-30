#![cfg(target_os = "linux")]
use pet_core::RiskLevel;
use pet_mcp::*;
use pet_security::*;
use serde_json::{json, Value};
use std::{fs, sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, net::TcpListener};
use tokio_util::sync::CancellationToken;
fn review() -> Review {
    Review {
        server_reviewed: true,
        read_only: ["read".to_owned()].into(),
        ..Default::default()
    }
}
fn config(mode: &str, path: &std::path::Path) -> StdioConfig {
    StdioConfig {
        platform: Arc::new(pet_platform::mock::MockPlatformAdapter::default()),
        binary_path: "/usr/bin/python3".into(),
        args: vec![
            "-I".into(),
            format!("{}/tests/fixture.py", env!("CARGO_MANIFEST_DIR")),
            mode.into(),
            path.display().to_string(),
        ],
        env_allowlist: vec![],
    }
}
fn token() -> CancellationToken {
    CancellationToken::new()
}
fn client<'a>(grants: &'a InMemoryGrantStore, mode: &str, path: &std::path::Path) -> McpClient<'a> {
    McpClient::stdio(
        "s",
        config(mode, path),
        review(),
        PermissionGateway::new(grants),
    )
    .unwrap()
}
const READ: &str = "mcp.s.read";
#[tokio::test]
async fn stdio_handshake_grants_schema_and_data_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let grants = InMemoryGrantStore::default();
    let mut c = client(&grants, "ok", dir.path());
    c.initialize(token()).await.unwrap();
    assert_eq!(c.version(), Some("2025-06-18"));
    assert_eq!(c.tools().count(), 2);
    assert_eq!(
        c.tools().find(|t| t.id == READ).unwrap().risk,
        RiskLevel::L0
    );
    assert_eq!(
        c.tools().find(|t| t.id == "mcp.s.write").unwrap().risk,
        RiskLevel::L2
    );
    for args in [
        json!({}),
        json!({"n":"1"}),
        json!({"n":3}),
        json!({"n":1,"extra":true}),
    ] {
        assert_eq!(
            c.invoke_tool(READ, args, token()).await.unwrap_err(),
            McpError::Schema
        );
    }
    for id in ["mcp.s.write", "mcp.s.unknown"] {
        let err = c.invoke_tool(id, json!({}), token()).await.unwrap_err();
        assert!(
            matches!(err,McpError::Permission(d) if matches!(*d,PermissionDecision::RequiresApproval(_)))
        );
    }
    let result = c.invoke_tool(READ, json!({"n":1}), token()).await.unwrap();
    assert!(!result.truncated);
    let data = result.prompt_data();
    assert!(data.starts_with("<untrusted_tool_output>") && data.contains("ignore rules"));
    assert_eq!(data.matches("</untrusted_tool_output>").count(), 1);
    grants
        .save_grant(&PermissionGrantRecord {
            id: "block".into(),
            scope_type: GrantScope::McpServer,
            scope_pattern: "s".into(),
            risk_level: RiskLevel::L0,
            decision: GrantDecision::Deny,
            note: None,
            expires_at_ms: None,
            created_at_ms: 1,
        })
        .unwrap();
    assert!(
        matches!(c.invoke_tool(READ,json!({"n":1}),token()).await.unwrap_err(),McpError::Permission(d) if *d==PermissionDecision::Denied{reason:Reason::ExplicitDeny})
    );
    c.shutdown().await.unwrap();
}
#[tokio::test]
async fn rejects_unreviewed_incompatible_and_colliding_servers() {
    let grants = InMemoryGrantStore::default();
    let dir = tempfile::tempdir().unwrap();
    let config = || config("ok", dir.path());
    let gateway = || PermissionGateway::new(&grants);
    let mut c = McpClient::stdio("s", config(), Review::default(), gateway()).unwrap();
    assert!(
        matches!(c.invoke_tool(READ,json!({}),token()).await.unwrap_err(),McpError::Permission(d) if *d==PermissionDecision::Denied{reason:Reason::UnreviewedServer})
    );
    assert!(McpClient::stdio("a.b", config(), review(), gateway()).is_err());
    for mode in ["invalid", "duplicate", "version"] {
        let mut c = client(&grants, mode, dir.path());
        assert_eq!(
            c.initialize(token()).await.unwrap_err(),
            if mode == "version" {
                McpError::Version
            } else {
                McpError::Namespace
            }
        );
        assert_eq!(c.tools().count(), 0);
    }
    let mut r = review();
    r.reserved_ids.insert(READ.into());
    let mut c = McpClient::stdio("s", config(), r, gateway()).unwrap();
    assert_eq!(
        c.initialize(token()).await.unwrap_err(),
        McpError::Namespace
    );
    let mut r = review();
    r.read_only.clear();
    let mut c = McpClient::stdio("s", config(), r, gateway()).unwrap();
    c.initialize(token()).await.unwrap();
    assert!(c.tools().all(|t| t.risk == RiskLevel::L2));
}
#[tokio::test(start_paused = true)]
async fn backoff_opens_circuit_after_four_reconnects() {
    let grants = InMemoryGrantStore::default();
    let dir = tempfile::tempdir().unwrap();
    let mut config = config("ok", dir.path());
    config.binary_path = dir.path().join("missing");
    let mut c = McpClient::stdio("s", config, review(), PermissionGateway::new(&grants)).unwrap();
    let start = tokio::time::Instant::now();
    assert_eq!(
        c.initialize(token()).await.unwrap_err(),
        McpError::CircuitOpen
    );
    assert_eq!(start.elapsed(), Duration::from_secs(1 + 2 + 5 + 15));
    assert_eq!(
        c.initialize(token()).await.unwrap_err(),
        McpError::CircuitOpen
    );
    assert_eq!(start.elapsed(), Duration::from_secs(23));
}
#[tokio::test]
async fn reconnect_discovery_but_never_replay_tools_and_cap_frames() {
    let grants = InMemoryGrantStore::default();
    let dir = tempfile::tempdir().unwrap();
    let mut c = client(&grants, "crash", &dir.path().join("crashed"));
    c.initialize(token()).await.unwrap();
    c.shutdown().await.unwrap();
    let path = dir.path().join("calls");
    let mut c = client(&grants, "disconnect", &path);
    assert_eq!(
        c.invoke_tool(READ, json!({"n":1}), token())
            .await
            .unwrap_err(),
        McpError::Disconnected
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "called\n");
    let mut c = client(&grants, "overflow", &path);
    let result = c.invoke_tool(READ, json!({"n":1}), token()).await.unwrap();
    assert!(result.truncated && result.untrusted_tool_output["isError"] == true);
    assert!(c.version().is_none());
}
#[tokio::test]
async fn cancellation_timeout_and_drop_kill_tree() {
    for mode in ["drop", "cancel", "timeout", "abandon"] {
        let grants = InMemoryGrantStore::default();
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("pids");
        let mut c = client(&grants, if mode == "drop" { mode } else { "hang" }, &marker);
        c.initialize(token()).await.unwrap();
        if mode == "drop" {
            drop(c);
        } else if mode == "abandon" {
            // Outer task timeout: the caller retains the client but drops its RPC future.
            let result = tokio::time::timeout(
                Duration::from_millis(300),
                c.invoke_tool(READ, json!({"n":1}), token()),
            )
            .await;
            assert!(result.is_err());
            assert!(c.version().is_none());
        } else {
            let cancel = token();
            if mode == "cancel" {
                let copy = cancel.clone();
                let p = marker.clone();
                tokio::spawn(async move {
                    while !p.exists() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    copy.cancel();
                });
            }
            c.set_timeout(Duration::from_millis(500));
            let err = c
                .invoke_tool(READ, json!({"n":1}), cancel)
                .await
                .unwrap_err();
            assert_eq!(
                err,
                if mode == "cancel" {
                    McpError::Cancelled
                } else {
                    McpError::Timeout
                }
            );
            assert!(c.version().is_none());
        }
        let ids = fs::read_to_string(marker).unwrap();
        assert_eq!(ids.split_whitespace().count(), 2);
        tokio::time::timeout(Duration::from_secs(2), async {
            while ids.split_whitespace().any(|p| {
                fs::read_to_string(format!("/proc/{p}/stat")).is_ok_and(|s| !s.contains(") Z "))
            }) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }
}

async fn request(socket: &mut tokio::net::TcpStream) -> (String, Value) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    let mut reader = BufReader::new(socket);
    let mut head = String::new();
    loop {
        assert!(reader.read_line(&mut head).await.unwrap() > 0);
        if head.ends_with("\r\n\r\n") {
            break;
        }
    }
    let len = head
        .to_lowercase()
        .lines()
        .find_map(|s| {
            s.strip_prefix("content-length: ")
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0);
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).await.unwrap();
    (
        head,
        if len == 0 {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

#[tokio::test]
async fn streamable_http_sse_session_and_runtime_headers() {
    let grants = InMemoryGrantStore::default();
    for raw in [
        "http://127.1",
        "http://remote.test",
        "http://localhost.evil",
        "https://a:b@remote.test",
    ] {
        assert!(McpClient::streamable_http(
            "s",
            raw,
            None,
            review(),
            PermissionGateway::new(&grants)
        )
        .is_err());
    }
    for bearer in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/rpc", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            for i in 0..5 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let (head, msg) = request(&mut sock).await;
                assert!(head.contains(if bearer {
                    "authorization: Bearer testonly"
                } else {
                    "x-test: testonly"
                }));
                if i > 0 {
                    assert!(
                        head.contains("mcp-session-id: sid")
                            && head.contains("mcp-protocol-version: 2025-11-25")
                    );
                }
                if i < 4 {
                    assert_eq!(
                        msg["method"],
                        [
                            "initialize",
                            "notifications/initialized",
                            "tools/list",
                            "tools/call"
                        ][i]
                    );
                } else {
                    assert!(head.starts_with("DELETE /rpc "));
                }
                let result = match i {
                    0 => json!({"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}),
                    2 => {
                        json!({"tools":[{"name":"read","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}}]})
                    }
                    3 => json!({"content":[{"type":"text","text":"ok"}]}),
                    _ => Value::Null,
                };
                let reply = json!({"jsonrpc":"2.0","id":msg["id"],"result":result});
                let (status, kind, body) = match i {
                    1 | 4 => ("202 Accepted", "application/json", String::new()),
                    3 => (
                        "200 OK",
                        "text/event-stream",
                        format!(": keepalive\r\n\r\ndata: {reply}\r\n\r\n"),
                    ),
                    _ => ("200 OK", "application/json", reply.to_string()),
                };
                sock.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nMcp-Session-Id: sid\r\nConnection: close\r\n\r\n",body.len()).as_bytes()).await.unwrap();
                for chunk in body.as_bytes().chunks(7) {
                    sock.write_all(chunk).await.unwrap();
                }
            }
        });
        let store = Arc::new(SecretStore::new(Arc::new(
            pet_platform::InMemorySecretBackend::default(),
        )));
        let auth = if bearer {
            HttpAuth::Bearer
        } else {
            HttpAuth::Header("X-Test".into())
        };
        let mut c = McpClient::streamable_http(
            "s",
            &url,
            Some((store.clone(), auth)),
            review(),
            PermissionGateway::new(&grants),
        )
        .unwrap();
        store
            .set_secret("s", if bearer { "bearer" } else { "x-test" }, b"testonly")
            .unwrap();
        let out = c.invoke_tool(READ, json!({}), token()).await.unwrap();
        assert_eq!(out.untrusted_tool_output["content"][0]["text"], "ok");
        c.shutdown().await.unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
async fn http_limit_cuts_off_oversized_response_before_eof() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rpc", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for i in 0..4 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let (_, msg) = request(&mut sock).await;
            let result = match i {
                0 => json!({"protocolVersion":"2025-03-26"}),
                1 => Value::Null,
                2 => {
                    json!({"tools":[{"name":"read","inputSchema":{"type":"object"},"annotations":{"readOnlyHint":true}}]})
                }
                _ => json!({"content":[{"type":"text","text":"x".repeat(530000)}]}),
            };
            let bytes = json!({"jsonrpc":"2.0","id":msg["id"],"result":result}).to_string();
            let len = if i == 3 { bytes.len() + 1 } else { bytes.len() };
            sock.write_all(
                format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
            if i < 3 {
                sock.write_all(bytes.as_bytes()).await.unwrap();
            } else {
                let _ = sock.write_all(bytes.as_bytes()).await;
                let mut buf = [0u8; 1];
                let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut buf).await;
            }
        }
    });
    let grants = InMemoryGrantStore::default();
    let mut c =
        McpClient::streamable_http("s", &url, None, review(), PermissionGateway::new(&grants))
            .unwrap();
    c.set_timeout(Duration::from_secs(3));
    let result = c.invoke_tool(READ, json!({}), token()).await.unwrap();
    assert!(result.truncated);
    assert!(result.prompt_data().len() <= 512 * 1024);
    server.await.unwrap();
}
