//! Comprehensive integration tests for `pet-hermes`:
//! - In-process mock `hermes-gateway-v1` WebSocket server
//! - `gateway.ready` -> `client.hello` handshake & `-32601` fallback to `client.capabilities`
//! - Streaming messages, tool progress/completion, session title/usage, voice events
//! - Background/unread completion tracking & `approval`/`clarify`/`sudo`/`secret` round-trips
//! - Disconnect & reconnect with fresh ticket + watermark replay (no duplicate delivery)
//! - Ephemeral session auto-delete lifecycle (on switch, explicit close, and disconnect)
//! - Prompt regeneration (`truncate_before_row_id` + `confirm_truncate: true`) & voice disclosure
//! - Ticket & secret redaction (`Debug` / `Display` never leak)
//! - Profile `SOUL.md` / `MEMORY.md` / `USER.md` safe I/O + traversal & symlink rejection
//! - Loopback Streamable-HTTP MCP JSON-RPC 2.0 server (`initialize`, `tools/list`, `tools/call`,
//!   401 unauthorized, 403 bad Origin/Host, clean `CancellationToken` shutdown)

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use http::HeaderValue;
use pet_hermes::{
    register_desktoppokemon_mcp, resolve_profile_dir, test_desktoppokemon_mcp,
    unregister_desktoppokemon_mcp, validate_path_within_profile, write_profile_soul,
    ApprovalChoice, AttachResult, BridgeError, CanonicalAttachment, ClarifyOutcome,
    ConfigureProfileParams, ConnectionState, CreateProfileParams, CreateReminderInput,
    CreateSessionParams, GatewayConnector, HermesClient, HermesClientConfig, HermesError,
    HermesEvent, ListSessionsParams, McpBridgeServer, PausePreset, PauseRemindersResult,
    PetControlBridge, PetKind, PetStatusSnapshot, ProfileRow, ReconnectPolicy, RedactedSecret,
    RedactedTicket, ReminderCompletionSummary, ReminderListSnapshot, ReminderRuleSummary,
    ServerRequestKind, ServerRequestResponse, SubmitPromptParams, SwitchPetResult, TurnStatus,
    VoiceProviderLocality, VoiceRecordAction, VoiceToggleAction, WorkScheduleInput,
    DESKTOP_POKEMON_MCP_NAME, GATEWAY_WS_PROTOCOL, GATEWAY_WS_TICKET_PREFIX,
    MAX_IMAGE_ATTACH_BYTES,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{
    ErrorResponse, Request as WsRequest, Response as WsResponse,
};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

// ── In-Process Mock Hermes Gateway Server ───────────────────────────────────

#[derive(Debug, Clone)]
struct RecordedRpc {
    method: String,
    params: Value,
}

#[derive(Debug, Clone)]
struct RecordedClientResponse {
    id: String,
    result: Option<Value>,
    error: Option<Value>,
}

#[derive(Clone)]
struct MockGatewayConfig {
    resumed_handshake: Option<bool>,
    support_client_hello: bool,
    session_authority: bool,
    replay_epoch: String,
    heartbeat: bool,
    expected_tickets: Arc<Mutex<Vec<String>>>,
    replay_events_on_reconnect: Arc<Mutex<BTreeMap<String, Vec<Value>>>>,
    replay_open_requests: Arc<Mutex<Vec<Value>>>,
    profile_dir_for_list: Option<String>,
    canonical_bot_chat_id: Option<String>,
    resume_by_title_id: Option<String>,
    support_slash_exec: bool,
    support_pdf_attach: bool,
    legacy_session_not_found_for_pdf: bool,
    legacy_session_not_found_for_file: bool,
    require_voice_mode_on: bool,
    voice_available: Arc<Mutex<bool>>,
    conflict_first_rewind: bool,
}

impl Default for MockGatewayConfig {
    fn default() -> Self {
        Self {
            resumed_handshake: Some(true),
            support_client_hello: true,
            session_authority: false,
            replay_epoch: "epoch-test-1".into(),
            heartbeat: true,
            expected_tickets: Arc::new(Mutex::new(Vec::new())),
            replay_events_on_reconnect: Arc::new(Mutex::new(BTreeMap::new())),
            replay_open_requests: Arc::new(Mutex::new(Vec::new())),
            profile_dir_for_list: None,
            canonical_bot_chat_id: None,
            resume_by_title_id: None,
            support_slash_exec: true,
            support_pdf_attach: true,
            legacy_session_not_found_for_pdf: false,
            legacy_session_not_found_for_file: false,
            require_voice_mode_on: false,
            voice_available: Arc::new(Mutex::new(true)),
            conflict_first_rewind: false,
        }
    }
}

struct MockGatewayHandle {
    addr: SocketAddr,
    cancel: CancellationToken,
    recorded_rpcs: Arc<Mutex<Vec<RecordedRpc>>>,
    recorded_client_responses: Arc<Mutex<Vec<RecordedClientResponse>>>,
    accepted_tickets: Arc<Mutex<Vec<String>>>,
    connection_count: Arc<AtomicUsize>,
    server_push_tx: Arc<Mutex<Option<mpsc::UnboundedSender<MockServerAction>>>>,
}

enum MockServerAction {
    SendFrame(Value),
    DropConnection,
}

impl MockGatewayHandle {
    fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/api/ws", self.addr.port())
    }

    fn push_frame(&self, frame: Value) {
        let tx = self.server_push_tx.lock().unwrap().clone();
        tx.expect("active mock connection")
            .send(MockServerAction::SendFrame(frame))
            .expect("push frame");
    }

    fn drop_current_connection(&self) {
        if let Some(tx) = self.server_push_tx.lock().unwrap().clone() {
            let _ = tx.send(MockServerAction::DropConnection);
        }
    }

    fn rpcs(&self) -> Vec<RecordedRpc> {
        self.recorded_rpcs.lock().unwrap().clone()
    }

    fn client_responses(&self) -> Vec<RecordedClientResponse> {
        self.recorded_client_responses.lock().unwrap().clone()
    }

    fn shutdown(&self) {
        self.cancel.cancel();
    }
}

async fn start_mock_gateway(cfg: MockGatewayConfig) -> MockGatewayHandle {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock ws");
    let addr = listener.local_addr().unwrap();
    let cancel = CancellationToken::new();
    let recorded_rpcs = Arc::new(Mutex::new(Vec::new()));
    let recorded_client_responses = Arc::new(Mutex::new(Vec::new()));
    let accepted_tickets = Arc::new(Mutex::new(Vec::new()));
    let connection_count = Arc::new(AtomicUsize::new(0));
    let server_push_tx: Arc<Mutex<Option<mpsc::UnboundedSender<MockServerAction>>>> =
        Arc::new(Mutex::new(None));

    let bg_cancel = cancel.clone();
    let bg_rpcs = Arc::clone(&recorded_rpcs);
    let bg_resps = Arc::clone(&recorded_client_responses);
    let bg_tickets = Arc::clone(&accepted_tickets);
    let bg_conns = Arc::clone(&connection_count);
    let bg_push = Arc::clone(&server_push_tx);

    tokio::spawn(async move {
        let session_counter = Arc::new(AtomicUsize::new(0));
        loop {
            tokio::select! {
                _ = bg_cancel.cancelled() => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue; };
                    let cfg = cfg.clone();
                    let rpcs = Arc::clone(&bg_rpcs);
                    let resps = Arc::clone(&bg_resps);
                    let tickets = Arc::clone(&bg_tickets);
                    let conns = Arc::clone(&bg_conns);
                    let push_slot = Arc::clone(&bg_push);
                    let sess_ctr = Arc::clone(&session_counter);
                    let conn_cancel = bg_cancel.clone();

                    tokio::spawn(async move {
                        let captured_ticket = Arc::new(Mutex::new(None::<String>));
                        let cap_clone = Arc::clone(&captured_ticket);
                        let expected_tickets = Arc::clone(&cfg.expected_tickets);

                        let ws = match tokio_tungstenite::accept_hdr_async(
                            stream,
                            move |req: &WsRequest, mut resp: WsResponse| -> Result<WsResponse, ErrorResponse> {
                                let proto_hdr = req
                                    .headers()
                                    .get("sec-websocket-protocol")
                                    .and_then(|v| v.to_str().ok())
                                    .unwrap_or("");
                                let parts: Vec<&str> = proto_hdr
                                    .split(',')
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                assert!(
                                    parts.contains(&GATEWAY_WS_PROTOCOL),
                                    "client must offer {GATEWAY_WS_PROTOCOL}, got {parts:?}"
                                );
                                if let Some(tok) = parts
                                    .iter()
                                    .find_map(|p| p.strip_prefix(GATEWAY_WS_TICKET_PREFIX))
                                {
                                    *cap_clone.lock().unwrap() = Some(tok.to_string());
                                    let expected = expected_tickets.lock().unwrap();
                                    if !expected.is_empty() && !expected.iter().any(|t| t == tok) {
                                        let mut err = ErrorResponse::new(Some("invalid ticket".into()));
                                        *err.status_mut() = http::StatusCode::UNAUTHORIZED;
                                        return Err(err);
                                    }
                                }
                                resp.headers_mut().insert(
                                    "sec-websocket-protocol",
                                    HeaderValue::from_static(GATEWAY_WS_PROTOCOL),
                                );
                                Ok(resp)
                            },
                        )
                        .await
                        {
                            Ok(ws) => ws,
                            Err(_) => return,
                        };

                        conns.fetch_add(1, Ordering::SeqCst);
                        if let Some(tok) = captured_ticket.lock().unwrap().take() {
                            tickets.lock().unwrap().push(tok);
                        }

                        let (mut sink, mut read) = ws.split();
                        let (action_tx, mut action_rx) = mpsc::unbounded_channel::<MockServerAction>();
                        *push_slot.lock().unwrap() = Some(action_tx.clone());

                        // Send gateway.ready immediately upon accept.
                        let mut ready_payload = json!({
                            "skin": { "name": "default" },
                            "change_events": true,
                            "replay_epoch": cfg.replay_epoch,
                            "heartbeat": cfg.heartbeat,
                            "session_authority": cfg.session_authority,
                            "skin_etag": "etag-1"
                        });
                        if let Some(rh) = cfg.resumed_handshake {
                            ready_payload["resumed_handshake"] = json!(rh);
                        }
                        let ready_frame = json!({
                            "jsonrpc": "2.0",
                            "method": "event",
                            "params": {
                                "type": "gateway.ready",
                                "payload": ready_payload
                            }
                        });
                        if sink.send(Message::Text(ready_frame.to_string().into())).await.is_err() {
                            return;
                        }

                        let mut registered_mcp_exists = false;
                        let mut voice_mode_on = !cfg.require_voice_mode_on;

                        loop {
                            tokio::select! {
                                _ = conn_cancel.cancelled() => break,
                                action = action_rx.recv() => {
                                    match action {
                                        Some(MockServerAction::SendFrame(frame)) => {
                                            if sink.send(Message::Text(frame.to_string().into())).await.is_err() {
                                                break;
                                            }
                                        }
                                        Some(MockServerAction::DropConnection) | None => {
                                            let _ = sink.send(Message::Close(None)).await;
                                            break;
                                        }
                                    }
                                }
                                inbound = read.next() => {
                                    let Some(Ok(msg)) = inbound else { break; };
                                    let text = match msg {
                                        Message::Text(t) => t.to_string(),
                                        Message::Close(_) => break,
                                        _ => continue,
                                    };
                                    let frame: Value = match serde_json::from_str(&text) {
                                        Ok(v) => v,
                                        Err(_) => continue,
                                    };

                                    // Client response to a server→client request (`srq-*`).
                                    if frame.get("method").is_none() && frame.get("id").is_some() {
                                        let id = frame["id"].as_str().unwrap_or_default().to_string();
                                        resps.lock().unwrap().push(RecordedClientResponse {
                                            id,
                                            result: frame.get("result").cloned(),
                                            error: frame.get("error").cloned(),
                                        });
                                        continue;
                                    }

                                    let id = frame.get("id").cloned().unwrap_or(Value::Null);
                                    let method = frame.get("method").and_then(Value::as_str).unwrap_or("");
                                    let params = frame.get("params").cloned().unwrap_or_else(|| json!({}));

                                    if matches!(method, "ping" | "gateway.ping") {
                                        let reply = json!({ "jsonrpc": "2.0", "id": id, "result": { "pong": true } });
                                        let _ = sink.send(Message::Text(reply.to_string().into())).await;
                                        continue;
                                    }

                                    rpcs.lock().unwrap().push(RecordedRpc {
                                        method: method.to_string(),
                                        params: params.clone(),
                                    });

                                    let reply = match method {
                                        "client.hello" => {
                                            if !cfg.support_client_hello {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": -32601,
                                                        "message": "unknown method: client.hello",
                                                        "data": { "reason": "unknown_method" }
                                                    }
                                                })
                                            } else {
                                                let watermarks = params
                                                    .get("watermarks")
                                                    .and_then(Value::as_object)
                                                    .cloned()
                                                    .unwrap_or_default();
                                                let session_epochs = params
                                                    .get("session_epochs")
                                                    .and_then(Value::as_object)
                                                    .cloned()
                                                    .unwrap_or_default();
                                                let replay_src = cfg.replay_events_on_reconnect.lock().unwrap();
                                                let mut per_session = Vec::new();
                                                for (sid, wm_val) in &watermarks {
                                                    let wm = wm_val.as_u64().unwrap_or(0);
                                                    let events: Vec<Value> = replay_src
                                                        .get(sid)
                                                        .cloned()
                                                        .unwrap_or_default()
                                                        .into_iter()
                                                        .filter(|e| e.get("seq").and_then(Value::as_u64).unwrap_or(0) > wm)
                                                        .collect();
                                                    let latest = events
                                                        .iter()
                                                        .filter_map(|e| e.get("seq").and_then(Value::as_u64))
                                                        .max()
                                                        .unwrap_or(wm);
                                                    let session_ep = session_epochs
                                                        .get(sid)
                                                        .and_then(Value::as_str)
                                                        .unwrap_or(&cfg.replay_epoch);
                                                    per_session.push(json!({
                                                        "session_id": sid,
                                                        "events": events,
                                                        "latest_seq": latest,
                                                        "last_sequence": latest,
                                                        "epoch": session_ep,
                                                        "replay_epoch": session_ep,
                                                        "truncated": false,
                                                        "snapshot_required": false,
                                                        "count": events.len()
                                                    }));
                                                }
                                                let open_reqs = if !watermarks.is_empty() {
                                                    cfg.replay_open_requests.lock().unwrap().clone()
                                                } else {
                                                    Vec::new()
                                                };
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "capabilities_result": {
                                                            "server_requests": ["approval", "clarify", "sudo", "secret"],
                                                            "declines_not_shown": true
                                                        },
                                                        "skin_etag": "etag-1",
                                                        "per_session_replay": per_session,
                                                        "open_requests": open_reqs
                                                    }
                                                })
                                            }
                                        }
                                        "client.capabilities" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "server_requests": ["approval", "clarify", "sudo", "secret"],
                                                "declines_not_shown": true
                                            }
                                        }),
                                        "session.events.since" => {
                                            let sid = params.get("session_id").and_then(Value::as_str).unwrap_or("");
                                            let last_seen = params.get("last_seen").and_then(Value::as_u64).unwrap_or(0);
                                            let events: Vec<Value> = cfg
                                                .replay_events_on_reconnect
                                                .lock()
                                                .unwrap()
                                                .get(sid)
                                                .cloned()
                                                .unwrap_or_default()
                                                .into_iter()
                                                .filter(|e| e.get("seq").and_then(Value::as_u64).unwrap_or(0) > last_seen)
                                                .collect();
                                            let latest = events
                                                .iter()
                                                .filter_map(|e| e.get("seq").and_then(Value::as_u64))
                                                .max()
                                                .unwrap_or(last_seen);
                                            let open_reqs = cfg.replay_open_requests.lock().unwrap().clone();
                                            json!({
                                                "jsonrpc": "2.0",
                                                "id": id,
                                                "result": {
                                                    "events": events,
                                                    "latest_seq": latest,
                                                    "truncated": false,
                                                    "count": events.len(),
                                                    "epoch": cfg.replay_epoch,
                                                    "open_requests": open_reqs
                                                }
                                            })
                                        }
                                        "profiles.list" => {
                                            let p_path = cfg
                                                .profile_dir_for_list
                                                .clone()
                                                .unwrap_or_else(|| "/tmp/default-profile".into());
                                            let mut default_profile = json!({
                                                "name": "default",
                                                "path": p_path,
                                                "is_default": true,
                                                "display_name": "Default",
                                                "model": "gpt-5",
                                                "provider": "openai"
                                            });
                                            let mut profiles = Vec::new();
                                            if let Some(ref cid) = cfg.canonical_bot_chat_id {
                                                let cs = json!({
                                                    "id": cid,
                                                    "resolved_id": cid,
                                                    "root_title": "Bot Chat",
                                                    "title": "Bot Chat",
                                                    "message_count": 3
                                                });
                                                default_profile["canonical_session"] = cs.clone();
                                                profiles.push(default_profile);
                                                profiles.push(json!({
                                                    "name": "u76ae-u5361-u4e18",
                                                    "path": p_path,
                                                    "is_default": false,
                                                    "display_name": "u76ae-u5361-u4e18",
                                                    "ui_meta": { "hermes-bots": { "title": "皮卡丘" } },
                                                    "canonical_session": cs,
                                                    "model": "gpt-5",
                                                    "provider": "openai"
                                                }));
                                            } else {
                                                profiles.push(default_profile);
                                            }
                                            json!({
                                                "jsonrpc": "2.0",
                                                "id": id,
                                                "result": {
                                                    "profiles": profiles,
                                                    "bot_mode_protocol": true,
                                                    "install_id": "inst-mock"
                                                }
                                            })
                                        }
                                        "profiles.create" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "ok": true,
                                                "name": params["name"],
                                                "path": "/tmp/new-profile",
                                                "soul_written": params.get("soul").is_some(),
                                                "model_set": params.get("model").is_some(),
                                                "warnings": []
                                            }
                                        }),
                                        "profiles.configure" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "ok": true,
                                                "applied": { "soul": true }
                                            }
                                        }),
                                        "profiles.describe" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "name": params.get("name").and_then(Value::as_str).unwrap_or("default"),
                                                "description": "Pikachu companion",
                                                "soul": "Pika!",
                                                "model": { "provider": "openai", "default": "gpt-5" },
                                                "skills": [{ "name": "coding", "enabled": true }],
                                                "toolsets": [],
                                                "toolsets_pinned": false,
                                                "mcp_servers": [{ "name": "desktoppokemon", "enabled": true, "transport": "http" }]
                                            }
                                        }),
                                        "session.list" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "sessions": [
                                                    { "id": "sess-1", "session_id": "sess-1", "title": "First chat", "preview": Value::Null, "message_count": 2 }
                                                ]
                                            }
                                        }),
                                        "session.create" => {
                                            let n = sess_ctr.fetch_add(1, Ordering::SeqCst) + 1;
                                            let sid = format!("sess-{n}");
                                            json!({
                                                "jsonrpc": "2.0",
                                                "id": id,
                                                "result": {
                                                    "session_id": sid,
                                                    "stored_session_id": format!("stored-{n}"),
                                                    "message_count": 0,
                                                    "messages": [],
                                                    "info": { "model": "gpt-5" },
                                                    "revision": 1,
                                                    "execution_generation": 1,
                                                    "open_requests": Value::Null
                                                }
                                            })
                                        }
                                        "session.mutate" => {
                                            // Enforce real Hermes canonical contract: SessionMutateParams forbids `profile`.
                                            if params.get("profile").is_some() {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "invalid_params",
                                                        "data": { "reason": "invalid_params", "fields": ["profile"] }
                                                    }
                                                })
                                            } else if cfg.conflict_first_rewind
                                                && params["operation"].as_str() == Some("rewind")
                                                && params["expected_revision"].as_u64() != Some(5)
                                            {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4009,
                                                        "message": "revision_conflict",
                                                        "data": { "reason": "revision_conflict" }
                                                    }
                                                })
                                            } else {
                                                let rev = params["expected_revision"].as_u64().unwrap_or(0) + 1;
                                                let op = params["operation"].as_str().unwrap_or("");
                                                let title = params["payload"].get("title").cloned().unwrap_or(Value::Null);
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "session_id": params["session_id"],
                                                        "operation": op,
                                                        "revision": rev,
                                                        "title": title
                                                    }
                                                })
                                            }
                                        }
                                        "session.prune" => {
                                            let ids: Vec<String> = params
                                                .get("ids")
                                                .and_then(Value::as_array)
                                                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                                                .unwrap_or_default();
                                            if ids.iter().any(|s| s == "sess-busy-skip") {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "deleted": 0,
                                                        "skipped": 1,
                                                        "skipped_ids": ids
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "deleted": ids.len(),
                                                        "skipped": 0,
                                                        "skipped_ids": []
                                                    }
                                                })
                                            }
                                        }
                                        "session.resume" => {
                                            if let Some(title) = params.get("title").and_then(Value::as_str) {
                                                if let Some(ref found_id) = cfg.resume_by_title_id {
                                                    json!({
                                                        "jsonrpc": "2.0",
                                                        "id": id,
                                                        "result": {
                                                            "session_id": found_id,
                                                            "stored_session_id": found_id,
                                                            "message_count": 1,
                                                            "messages": [{ "role": "user", "text": "hello bot chat", "row_id": 1 }],
                                                            "running": false,
                                                            "info": { "title": title, "model": "gpt-5" }
                                                        }
                                                    })
                                                } else {
                                                    json!({
                                                        "jsonrpc": "2.0",
                                                        "id": id,
                                                        "error": {
                                                            "code": 4001,
                                                            "message": "not_found",
                                                            "data": { "reason": "not_found" }
                                                        }
                                                    })
                                                }
                                            } else {
                                                let sid = params["session_id"].as_str().unwrap_or("sess-1");
                                                let rev = if cfg.conflict_first_rewind { 5 } else { 1 };
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "session_id": sid,
                                                        "stored_session_id": sid,
                                                        "message_count": 1,
                                                        "messages": [{ "role": "user", "text": "hi", "row_id": 10 }],
                                                        "revision": rev,
                                                        "execution_generation": 2,
                                                        "running": false,
                                                        "info": { "model": "gpt-5", "title": "Bot Chat" }
                                                    }
                                                })
                                            }
                                        }
                                        "session.history" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "count": 2,
                                                "messages": [
                                                    { "role": "user", "text": "hi", "row_id": 10 },
                                                    { "role": "assistant", "text": "pika!", "row_id": 11 }
                                                ]
                                            }
                                        }),
                                        "session.title" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "title": params["title"],
                                                "session_key": params["session_id"]
                                            }
                                        }),
                                        "session.delete" => {
                                            if cfg.session_authority {
                                                // Canonical sockets reject legacy session.delete with -32601.
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": -32601,
                                                        "message": "unknown method: session.delete",
                                                        "data": { "reason": "unknown_method" }
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": { "deleted": params["session_id"] }
                                                })
                                            }
                                        }
                                        "prompt.submit" => {
                                            // Enforce real Hermes gateway/session_surface.py:37 surface validation!
                                            let bad_surface = params
                                                .get("surface")
                                                .and_then(Value::as_str)
                                                .is_some_and(|s| !pet_hermes::is_valid_hermes_surface(s));
                                            let bad_attachments = params
                                                .get("attachments")
                                                .is_some_and(|v| {
                                                    !cfg.session_authority
                                                        || v.as_array().is_none_or(|a| a.is_empty())
                                                });
                                            if bad_surface || bad_attachments {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "invalid_params",
                                                        "data": { "reason": "invalid_params" }
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": { "status": "streaming", "user_row_id": 42 }
                                                })
                                            }
                                        }
                                        "complete.slash" => {
                                            let invalid = params
                                                .as_object()
                                                .is_none_or(|m| m.values().any(|v| !v.is_string()));
                                            if invalid {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "invalid_params",
                                                        "data": { "reason": "invalid_params" }
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "items": [
                                                            { "text": "/status", "display": "/status", "meta": "Show session status", "kind": "command" },
                                                            { "text": "/skills", "display": "/skills", "meta": "List skills", "kind": "command" }
                                                        ],
                                                        "replace_from": 0
                                                    }
                                                })
                                            }
                                        }
                                        "slash.exec" => {
                                            let invalid = params
                                                .as_object()
                                                .is_none_or(|m| m.values().any(|v| !v.is_string()));
                                            if !cfg.support_slash_exec {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": -32601,
                                                        "message": "unknown method: slash.exec",
                                                        "data": { "reason": "unknown_method" }
                                                    }
                                                })
                                            } else if invalid {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "invalid_params",
                                                        "data": { "reason": "invalid_params" }
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "type": "exec",
                                                        "output": format!("Executed {}", params["command"].as_str().unwrap_or(""))
                                                    }
                                                })
                                            }
                                        }
                                        "command.dispatch" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "type": "exec",
                                                "output": format!("Dispatched {}", params["name"].as_str().unwrap_or(""))
                                            }
                                        }),
                                        "image.attach_bytes" => {
                                            let invalid = params
                                                .as_object()
                                                .is_none_or(|m| m.values().any(|v| !v.is_string()));
                                            if invalid {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "invalid_params",
                                                        "data": { "reason": "invalid_params" }
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "attached": true,
                                                        "path": "/tmp/hermes/cache/images/upload_1.png",
                                                        "mime": "image/png",
                                                        "name": params.get("filename").and_then(Value::as_str).unwrap_or("upload_1.png"),
                                                        "count": 1,
                                                        "bytes": 12,
                                                        "text": "[User attached image: upload_1.png]"
                                                    }
                                                })
                                            }
                                        }
                                        "media.attach_bytes" => {
                                            let invalid = params
                                                .as_object()
                                                .is_none_or(|m| m.values().any(|v| !v.is_string()));
                                            if invalid {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "invalid_params",
                                                        "data": { "reason": "invalid_params" }
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "attached": true,
                                                        "kind": "audio",
                                                        "path": "/tmp/hermes/cache/images/clip_1.mp3",
                                                        "mime": "audio/mpeg",
                                                        "name": params.get("filename").and_then(Value::as_str).unwrap_or("clip_1.mp3"),
                                                        "count": 1,
                                                        "bytes": 8,
                                                        "text": "[User attached audio: clip_1.mp3]"
                                                    }
                                                })
                                            }
                                        }
                                        "pdf.attach" => {
                                            if cfg.legacy_session_not_found_for_pdf {
                                                // Real Hermes canonical ws.py fallback to legacy _sess_nowait!
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "session not found"
                                                    }
                                                })
                                            } else if !cfg.support_pdf_attach {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": -32601,
                                                        "message": "unknown method: pdf.attach",
                                                        "data": { "reason": "unknown_method" }
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "attached": true,
                                                        "filename": params.get("filename").and_then(Value::as_str).unwrap_or("doc.pdf"),
                                                        "pages_attached": 1,
                                                        "pages": [{ "path": "/tmp/hermes/images/pdf_p1.png", "page": 1 }],
                                                        "count": 1,
                                                        "text": "[User attached PDF: doc.pdf (1 page)]"
                                                    }
                                                })
                                            }
                                        }
                                        "file.attach" => {
                                            if cfg.legacy_session_not_found_for_file {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4001,
                                                        "message": "session not found"
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": {
                                                        "attached": true,
                                                        "name": params.get("name").and_then(Value::as_str).unwrap_or("doc.pdf"),
                                                        "path": "/tmp/hermes/attachments/doc.pdf",
                                                        "ref_path": ".hermes/attachments/doc.pdf",
                                                        "ref_text": "@file:.hermes/attachments/doc.pdf",
                                                        "uploaded": true
                                                    }
                                                })
                                            }
                                        }
                                        "session.interrupt" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": { "status": "interrupted", "interrupted": true }
                                        }),
                                        "voice.toggle" => {
                                            let action = params.get("action").and_then(Value::as_str).unwrap_or("status");
                                            if action == "on" {
                                                voice_mode_on = true;
                                            } else if action == "off" {
                                                voice_mode_on = false;
                                            }
                                            let avail = *cfg.voice_available.lock().unwrap();
                                            json!({
                                                "jsonrpc": "2.0",
                                                "id": id,
                                                "result": {
                                                    "enabled": voice_mode_on,
                                                    "record_key": "ctrl+b",
                                                    "tts": voice_mode_on,
                                                    "available": avail,
                                                    "audio_available": avail,
                                                    "stt_available": avail,
                                                    "details": if avail { "ready" } else { "no audio input device" }
                                                }
                                            })
                                        }
                                        "voice.record" => {
                                            let action = params.get("action").and_then(Value::as_str).unwrap_or("start");
                                            if action == "start" && cfg.require_voice_mode_on && !voice_mode_on {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": {
                                                        "code": 4015,
                                                        "message": "voice mode is off — enable with /voice on"
                                                    }
                                                })
                                            } else {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": { "status": if action == "stop" { "stopped" } else { "recording" } }
                                                })
                                            }
                                        }
                                        "voice.tts" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "status": if params.get("stop").and_then(Value::as_bool) == Some(true) { "stopped" } else { "speaking" }
                                            }
                                        }),
                                        "config.get" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "config": {
                                                    "stt": { "enabled": true, "provider": "local" },
                                                    "tts": { "provider": "edge" },
                                                    "voice": { "auto_tts": true }
                                                }
                                            }
                                        }),
                                        "mcp.servers.remove" => {
                                            if !registered_mcp_exists {
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "error": { "code": 4064, "message": "server not found" }
                                                })
                                            } else {
                                                registered_mcp_exists = false;
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": id,
                                                    "result": { "ok": true, "removed": true }
                                                })
                                            }
                                        }
                                        "mcp.servers.add" => {
                                            registered_mcp_exists = true;
                                            json!({
                                                "jsonrpc": "2.0",
                                                "id": id,
                                                "result": {
                                                    "ok": true,
                                                    "name": params["name"],
                                                    "server": { "name": params["name"], "transport": "http" }
                                                }
                                            })
                                        }
                                        "mcp.servers.test" => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "result": {
                                                "ok": true,
                                                "tools": [
                                                    { "name": "pet_status", "description": "status" }
                                                ],
                                                "oauth_needed": false
                                            }
                                        }),
                                        other => json!({
                                            "jsonrpc": "2.0",
                                            "id": id,
                                            "error": {
                                                "code": -32601,
                                                "message": format!("unknown method: {other}")
                                            }
                                        }),
                                    };

                                    if sink.send(Message::Text(reply.to_string().into())).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                    });
                }
            }
        }
    });

    MockGatewayHandle {
        addr,
        cancel,
        recorded_rpcs,
        recorded_client_responses,
        accepted_tickets,
        connection_count,
        server_push_tx,
    }
}

struct RotatingTicketConnector {
    url: String,
    counter: AtomicUsize,
}

#[async_trait]
impl GatewayConnector for RotatingTicketConnector {
    async fn attach(&self) -> Result<AttachResult, HermesError> {
        let idx = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let ticket = RedactedTicket::new(format!("fresh-ticket-{idx}"))?;
        Ok(AttachResult {
            url: self.url.clone(),
            protocol: GATEWAY_WS_PROTOCOL.into(),
            extra_protocols: Vec::new(),
            ticket,
            state: "ready".into(),
            reason_code: None,
            detail: None,
            endpoint: None,
            client_code_sha: None,
            windows_service_session: None,
        })
    }
}

fn fast_client_config() -> HermesClientConfig {
    HermesClientConfig {
        request_timeout: Duration::from_secs(5),
        handshake_timeout: Duration::from_secs(5),
        heartbeat_interval: Duration::from_secs(60),
        heartbeat_deadline: Duration::from_secs(120),
        reconnect: ReconnectPolicy {
            enabled: true,
            initial_delay: Duration::from_millis(30),
            max_delay: Duration::from_millis(120),
            max_attempts: Some(10),
        },
        client_identity: None,
    }
}

async fn recv_event_matching<F>(
    rx: &mut tokio::sync::broadcast::Receiver<HermesEvent>,
    predicate: F,
) -> HermesEvent
where
    F: Fn(&HermesEvent) -> bool,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Ok(ev) if predicate(&ev) => return ev,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("event stream closed unexpectedly: {e}"),
            }
        }
    })
    .await
    .expect("timed out waiting for expected HermesEvent")
}

// ── Test 1: gateway.ready -> client.hello handshake AND -32601 fallback ─────

#[tokio::test]
async fn handshake_client_hello_and_32601_fallback() {
    // Part A: Modern backend supporting client.hello.
    let gw = start_mock_gateway(MockGatewayConfig::default()).await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("tok-hello-1").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    let rpcs = gw.rpcs();
    assert!(
        rpcs.iter().any(|r| {
            r.method == "client.hello" && r.params["capabilities"]["server_requests"] == json!(true)
        }),
        "expected client.hello with server_requests=true, got {rpcs:?}"
    );
    assert_eq!(
        gw.accepted_tickets.lock().unwrap().as_slice(),
        &["tok-hello-1".to_string()]
    );
    client.disconnect().await;
    gw.shutdown();

    // Part B: Legacy backend answering -32601 to client.hello falls back on SAME socket.
    let legacy_gw = start_mock_gateway(MockGatewayConfig {
        resumed_handshake: Some(true),
        support_client_hello: false,
        ..MockGatewayConfig::default()
    })
    .await;
    let legacy_client = HermesClient::start_direct(
        legacy_gw.ws_url(),
        RedactedTicket::new("tok-fallback-2").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    legacy_client
        .wait_connected(Duration::from_secs(3))
        .await
        .unwrap();

    // Must NOT redial — stayed on the single socket and fell back to client.capabilities.
    assert_eq!(legacy_gw.connection_count.load(Ordering::SeqCst), 1);
    let legacy_rpcs = legacy_gw.rpcs();
    assert!(legacy_rpcs.iter().any(|r| r.method == "client.hello"));
    assert!(legacy_rpcs.iter().any(|r| {
        r.method == "client.capabilities" && r.params["server_requests"] == json!(true)
    }));
    legacy_client.disconnect().await;
    legacy_gw.shutdown();
}

// ── Test 2: Streaming events, tool lifecycle, title/usage, voice events ─────

#[tokio::test]
async fn streaming_messages_tools_and_voice_events() {
    let gw = start_mock_gateway(MockGatewayConfig::default()).await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("tok-stream").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    let mut rx = client.subscribe();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    let session = client
        .create_session(CreateSessionParams::default())
        .await
        .unwrap();
    let sid = session.session_id.clone();

    // Push streaming sequence.
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "message.start", "session_id": sid, "seq": 1, "payload": { "turn_id": "t1" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "message.delta", "session_id": sid, "seq": 2, "payload": { "text": "Pika ", "turn_id": "t1", "segment": 0, "offset": 0 } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "tool.start", "session_id": sid, "seq": 3, "payload": { "tool_id": "tc-1", "name": "pet_status", "args": {} } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "tool.progress", "session_id": sid, "seq": 4, "payload": { "tool_id": "tc-1", "name": "pet_status", "progress": 0.5, "total": 1.0, "percent": 50, "message": "checking" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "tool.complete", "session_id": sid, "seq": 5, "payload": { "tool_id": "tc-1", "name": "pet_status", "duration_s": 0.12, "summary": "ok" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "message.delta", "session_id": sid, "seq": 6, "payload": { "text": "chu!", "turn_id": "t1", "segment": 0, "offset": 5 } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "session.title", "session_id": sid, "seq": 7, "payload": { "session_id": sid, "title": "Pikachu Status" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "session.usage", "session_id": sid, "seq": 8, "payload": { "usage": { "model": "gpt-5", "total": 120 } } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "message.complete", "session_id": sid, "seq": 9, "payload": { "text": "", "status": "complete" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "voice.status", "session_id": sid, "payload": { "state": "listening" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "voice.partial", "session_id": sid, "payload": { "text": "hey pika" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "voice.transcript", "session_id": sid, "payload": { "text": "hey pikachu" } }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "voice.interrupted", "session_id": sid }
    }));

    let ev_start =
        recv_event_matching(&mut rx, |e| matches!(e, HermesEvent::MessageStart { .. })).await;
    assert!(
        matches!(ev_start, HermesEvent::MessageStart { turn_id: Some(ref t), .. } if t == "t1")
    );

    let ev_tool =
        recv_event_matching(&mut rx, |e| matches!(e, HermesEvent::ToolComplete { .. })).await;
    assert!(matches!(ev_tool, HermesEvent::ToolComplete { ref name, .. } if name == "pet_status"));

    let ev_complete = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::MessageComplete { .. })
    })
    .await;
    match ev_complete {
        HermesEvent::MessageComplete {
            text,
            status,
            background,
            unread,
            preview,
            ..
        } => {
            // Reconstructed from accumulated streaming deltas when final `text` is empty.
            assert_eq!(text, "Pika chu!");
            assert_eq!(status, TurnStatus::Complete);
            assert!(!background);
            assert!(!unread);
            assert_eq!(preview, "Pika chu!");
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let ev_voice = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::VoiceInterrupted { .. })
    })
    .await;
    assert!(matches!(ev_voice, HermesEvent::VoiceInterrupted { .. }));
    assert_eq!(client.watermarks().get(&sid), Some(&9));

    client.disconnect().await;
    gw.shutdown();
}

// ── Test 3: Background completion tracking & approval/server-request round-trip ──

#[tokio::test]
async fn background_completion_and_server_request_roundtrip() {
    let gw = start_mock_gateway(MockGatewayConfig::default()).await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("tok-bg").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    let mut rx = client.subscribe();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    // Active session is `sess-active`, but a completion arrives for `sess-bg`.
    client.switch_active_session(Some("sess-active")).await;

    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": {
            "type": "message.complete",
            "session_id": "sess-bg",
            "seq": 1,
            "payload": { "text": "Background build finished cleanly!", "status": "complete" }
        }
    }));

    let ev = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::MessageComplete { .. })
    })
    .await;
    match ev {
        HermesEvent::MessageComplete {
            session_id,
            background,
            unread,
            preview,
            ..
        } => {
            assert_eq!(session_id, "sess-bg");
            assert!(background);
            assert!(unread);
            assert_eq!(preview, "Background build finished cleanly!");
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(client.unread_completions().len(), 1);
    client.mark_session_read("sess-bg");
    assert!(client.unread_completions().is_empty());

    // Server→client approval request round-trip.
    gw.push_frame(json!({
        "jsonrpc": "2.0",
        "id": "srq-101",
        "method": "approval",
        "params": {
            "session_id": "sess-active",
            "request_id": "srq-101",
            "command": "rm -rf ./tmp-cache",
            "description": "Clean temporary build cache",
            "choices": ["once", "session", "deny"],
            "tool_name": "terminal"
        }
    }));

    let opened = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::ServerRequestOpened { .. })
    })
    .await;
    match opened {
        HermesEvent::ServerRequestOpened { request, replayed } => {
            assert!(!replayed);
            assert_eq!(request.request_id, "srq-101");
            assert_eq!(request.session_id, "sess-active");
            match request.kind {
                ServerRequestKind::Approval(ap) => {
                    assert_eq!(ap.command, "rm -rf ./tmp-cache");
                    assert_eq!(ap.choices.len(), 3);
                }
                other => panic!("expected approval, got {other:?}"),
            }
        }
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(client.open_server_requests().len(), 1);

    client
        .respond_server_request(
            "srq-101",
            ServerRequestResponse::Approval {
                choice: ApprovalChoice::Once,
                all: None,
                reason: None,
                include: None,
            },
        )
        .await
        .unwrap();
    assert!(client.open_server_requests().is_empty());

    // Also verify clarify + secret + unsupported request auto-reply (-32601) + cancel.
    gw.push_frame(json!({
        "jsonrpc": "2.0",
        "id": "srq-102",
        "method": "clarify",
        "params": {
            "session_id": "sess-active",
            "questions": [{ "qid": "q1", "question": "Which flavor?", "choices": ["A", "B"] }]
        }
    }));
    let _ = recv_event_matching(&mut rx, |e| matches!(e, HermesEvent::ServerRequestOpened { request, .. } if request.request_id == "srq-102")).await;
    let mut answers = BTreeMap::new();
    answers.insert("q1".into(), Some("A".into()));
    client
        .respond_server_request(
            "srq-102",
            ServerRequestResponse::Clarify {
                answers: Some(answers),
                outcome: Some(ClarifyOutcome::Submitted),
            },
        )
        .await
        .unwrap();

    // Server request cancelled event clears open request.
    gw.push_frame(json!({
        "jsonrpc": "2.0",
        "id": "srq-103",
        "method": "sudo",
        "params": { "session_id": "sess-active", "command": "apt update" }
    }));
    let _ = recv_event_matching(&mut rx, |e| matches!(e, HermesEvent::ServerRequestOpened { request, .. } if request.request_id == "srq-103")).await;
    gw.push_frame(json!({
        "jsonrpc": "2.0",
        "method": "event",
        "params": {
            "type": "request.cancel",
            "session_id": "sess-active",
            "payload": { "id": "srq-103", "method": "sudo", "reason": "timeout" }
        }
    }));
    let cancelled = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::ServerRequestCancelled { .. })
    })
    .await;
    assert!(
        matches!(cancelled, HermesEvent::ServerRequestCancelled { ref request_id, .. } if request_id == "srq-103")
    );
    assert!(client.open_server_requests().is_empty());

    // Unsupported desktop preview bridge request is auto-rejected with -32601 so backend never stalls.
    gw.push_frame(json!({
        "jsonrpc": "2.0",
        "id": "srq-unsupported",
        "method": "preview.read",
        "params": { "session_id": "sess-active" }
    }));

    // Wait briefly for responses to arrive at mock server.
    tokio::time::sleep(Duration::from_millis(80)).await;
    let resps = gw.client_responses();
    assert!(resps.iter().any(|r| r.id == "srq-101"
        && r.result.as_ref().and_then(|v| v.get("choice")) == Some(&json!("once"))));
    assert!(resps.iter().any(|r| r.id == "srq-102"
        && r.result.as_ref().and_then(|v| v["answers"].get("q1")) == Some(&json!("A"))));
    assert!(resps.iter().any(|r| r.id == "srq-unsupported"
        && r.error.as_ref().and_then(|e| e.get("code")) == Some(&json!(-32601))));

    client.disconnect().await;
    gw.shutdown();
}

// ── Test 4: Disconnect & Reconnect with Fresh Ticket + Watermark Replay ─────

#[tokio::test]
async fn disconnect_and_reconnect_with_watermark_replay() {
    let cfg = MockGatewayConfig::default();
    let replay_map = Arc::clone(&cfg.replay_events_on_reconnect);
    let replay_open = Arc::clone(&cfg.replay_open_requests);
    let gw = start_mock_gateway(cfg).await;

    let connector = Arc::new(RotatingTicketConnector {
        url: gw.ws_url(),
        counter: AtomicUsize::new(0),
    });
    let client = HermesClient::start_with_connector(connector, fast_client_config());
    let mut rx = client.subscribe();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    // Receive seq 1..=2 live on session `sess-r`.
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "message.start", "session_id": "sess-r", "seq": 1, "replay_epoch": "ep-r", "payload": {} }
    }));
    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "message.delta", "session_id": "sess-r", "seq": 2, "replay_epoch": "ep-r", "payload": { "text": "Part 1 " } }
    }));
    let _ = recv_event_matching(&mut rx, |e| matches!(e, HermesEvent::MessageDelta { .. })).await;
    assert_eq!(client.watermarks().get("sess-r"), Some(&2));

    // Queue missed events (seq 2 duplicate + seq 3 delta + seq 4 complete) & an open approval while disconnected.
    replay_map.lock().unwrap().insert(
        "sess-r".into(),
        vec![
            json!({ "type": "message.delta", "session_id": "sess-r", "seq": 2, "replay_epoch": "ep-r", "payload": { "text": "DUPLICATE" } }),
            json!({ "type": "message.delta", "session_id": "sess-r", "seq": 3, "replay_epoch": "ep-r", "payload": { "text": "Part 2" } }),
            json!({ "type": "message.complete", "session_id": "sess-r", "seq": 4, "replay_epoch": "ep-r", "payload": { "text": "Part 1 Part 2", "status": "complete" } }),
        ],
    );
    replay_open.lock().unwrap().push(json!({
        "id": "srq-replayed-1",
        "method": "approval",
        "params": { "session_id": "sess-r", "request_id": "srq-replayed-1", "command": "echo ok", "choices": ["once", "deny"] }
    }));

    // Force drop connection from server side!
    gw.drop_current_connection();

    // Expect Reconnecting -> Connected -> replayed MessageComplete & ServerRequestOpened.
    let reconnecting = recv_event_matching(&mut rx, |e| {
        matches!(
            e,
            HermesEvent::ConnectionChanged {
                state: ConnectionState::Reconnecting { .. }
            }
        )
    })
    .await;
    assert!(matches!(
        reconnecting,
        HermesEvent::ConnectionChanged { .. }
    ));

    let completed = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::MessageComplete { replayed: true, .. })
    })
    .await;
    match completed {
        HermesEvent::MessageComplete {
            session_id,
            text,
            replayed,
            ..
        } => {
            assert_eq!(session_id, "sess-r");
            assert_eq!(text, "Part 1 Part 2");
            assert!(replayed);
        }
        other => panic!("unexpected: {other:?}"),
    }

    let replayed_req = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::ServerRequestOpened { replayed: true, .. })
    })
    .await;
    assert!(matches!(
        replayed_req,
        HermesEvent::ServerRequestOpened { ref request, replayed: true } if request.request_id == "srq-replayed-1"
    ));

    // Verify a fresh ticket was minted on reconnect and client.hello carried watermark=2 & session_epochs.
    assert_eq!(
        gw.accepted_tickets.lock().unwrap().as_slice(),
        &["fresh-ticket-1".to_string(), "fresh-ticket-2".to_string()]
    );
    let rpcs = gw.rpcs();
    assert!(rpcs.iter().any(|r| {
        r.method == "client.hello"
            && r.params["watermarks"]["sess-r"] == json!(2)
            && r.params["session_epochs"]["sess-r"] == json!("ep-r")
    }));
    assert_eq!(client.watermarks().get("sess-r"), Some(&4));

    client.disconnect().await;
    gw.shutdown();
}

// ── Test 5: Ephemeral Session Lifecycle (auto session.delete on switch/close/disconnect) ──

#[tokio::test]
async fn ephemeral_session_auto_deletes_on_switch_close_and_disconnect() {
    let gw = start_mock_gateway(MockGatewayConfig::default()).await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("tok-eph").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    // 1. Create ephemeral session #1 -> must send hidden=true, close_on_disconnect=true.
    let eph1 = client
        .create_session(CreateSessionParams {
            ephemeral: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        client.tracked_ephemeral_sessions(),
        vec![eph1.session_id.clone()]
    );

    // 2. Switching to a new regular session auto-deletes ephemeral #1!
    let regular = client
        .create_session(CreateSessionParams::default())
        .await
        .unwrap();
    assert!(client.tracked_ephemeral_sessions().is_empty());
    assert_eq!(
        client.active_session_id().as_deref(),
        Some(regular.session_id.as_str())
    );

    // 3. Create ephemeral session #2 and explicitly close it.
    let eph2 = client
        .create_session(CreateSessionParams {
            ephemeral: true,
            ..Default::default()
        })
        .await
        .unwrap();
    let del2 = client
        .close_ephemeral_session(&eph2.session_id)
        .await
        .unwrap();
    assert!(del2.is_some());
    assert!(client.tracked_ephemeral_sessions().is_empty());

    // 4. Create ephemeral session #3 and disconnect -> disconnect auto-deletes it!
    let eph3 = client
        .create_session(CreateSessionParams {
            ephemeral: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        client.tracked_ephemeral_sessions(),
        vec![eph3.session_id.clone()]
    );
    client.disconnect().await;

    let rpcs = gw.rpcs();
    let create_eph_rpcs: Vec<_> = rpcs
        .iter()
        .filter(|r| {
            r.method == "session.create"
                && r.params["hidden"] == json!(true)
                && r.params["close_on_disconnect"] == json!(true)
        })
        .collect();
    assert_eq!(create_eph_rpcs.len(), 3);

    let deleted_ids: Vec<String> = rpcs
        .iter()
        .filter(|r| r.method == "session.delete")
        .filter_map(|r| r.params["session_id"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        deleted_ids,
        vec![
            eph1.stored_session_id.unwrap(),
            eph2.stored_session_id.unwrap(),
            eph3.stored_session_id.unwrap(),
        ]
    );

    gw.shutdown();
}

// ── Test 6: High-level RPCs (profiles, sessions, regenerate prompt, voice, disclosure, MCP reg) ──

#[tokio::test]
async fn high_level_rpcs_and_voice_disclosure_and_mcp_registration() {
    let profile_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(profile_dir.path().join("memories")).unwrap();
    std::fs::write(profile_dir.path().join("SOUL.md"), "Initial soul").unwrap();
    std::fs::write(
        profile_dir.path().join("memories").join("MEMORY.md"),
        "Likes berries",
    )
    .unwrap();
    std::fs::write(
        profile_dir.path().join("memories").join("USER.md"),
        "Trainer Ash",
    )
    .unwrap();

    let gw = start_mock_gateway(MockGatewayConfig {
        profile_dir_for_list: Some(profile_dir.path().to_string_lossy().into_owned()),
        ..MockGatewayConfig::default()
    })
    .await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("tok-rpc").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    // Profiles RPCs + persona access strictly through profiles.list.
    let profiles = client.list_profiles(true).await.unwrap();
    assert_eq!(profiles.profiles.len(), 1);
    assert_eq!(
        client
            .read_profile_soul("default")
            .await
            .unwrap()
            .as_deref(),
        Some("Initial soul")
    );
    client
        .write_profile_soul("default", "Updated Pikachu soul")
        .await
        .unwrap();
    assert_eq!(
        client
            .read_profile_soul("default")
            .await
            .unwrap()
            .as_deref(),
        Some("Updated Pikachu soul")
    );
    let mem = client.read_profile_memory("default").await.unwrap();
    assert_eq!(mem.memory_md.as_deref(), Some("Likes berries"));
    assert_eq!(mem.user_md.as_deref(), Some("Trainer Ash"));

    let created_prof = client
        .create_profile(CreateProfileParams {
            name: "pikachu".into(),
            soul: Some("Pika!".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(created_prof.ok);
    let configured = client
        .configure_profile(ConfigureProfileParams {
            name: Some("pikachu".into()),
            soul: Some("Pika pika!".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(configured.ok);
    let described = client
        .describe_profile(Some("pikachu"), None)
        .await
        .unwrap();
    assert_eq!(described.name, "pikachu");

    // Sessions & regenerate prompt.
    let sessions = client
        .list_sessions(ListSessionsParams::default())
        .await
        .unwrap();
    assert_eq!(sessions.len(), 1);
    let resumed = client.resume_session("sess-1", None).await.unwrap();
    assert_eq!(resumed.session_id, "sess-1");
    let history = client.session_history("sess-1", None).await.unwrap();
    assert_eq!(history.count, 2);
    let renamed = client
        .rename_session("sess-1", "Renamed", None)
        .await
        .unwrap();
    assert_eq!(renamed.title, "Renamed");

    let submit = client
        .submit_prompt(SubmitPromptParams {
            session_id: "sess-1".into(),
            text: "Regenerate this".into(),
            regenerate_from_row_id: Some(10),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(submit.status.as_deref(), Some("streaming"));

    let intr = client.interrupt_session("sess-1", None).await.unwrap();
    assert_eq!(intr.interrupted, Some(true));

    // Voice & provider privacy disclosure.
    let vt = client
        .voice_toggle(VoiceToggleAction::On, None)
        .await
        .unwrap();
    assert!(vt.enabled);
    let vr = client
        .voice_record(VoiceRecordAction::Start, Some("sess-1"), None)
        .await
        .unwrap();
    assert_eq!(vr.status, pet_hermes::VoiceRecordStatus::Recording);
    let tts = client.voice_tts("Pika pika!", false, None).await.unwrap();
    assert_eq!(tts.status, "speaking");
    let tts_stop = client.voice_tts("", true, None).await.unwrap();
    assert_eq!(tts_stop.status, "stopped");

    let disclosure = client.inspect_voice_disclosure(None).await.unwrap();
    assert_eq!(disclosure.stt_provider.as_deref(), Some("local"));
    assert_eq!(disclosure.stt_locality, VoiceProviderLocality::Local);
    assert_eq!(disclosure.tts_provider.as_deref(), Some("edge"));
    assert_eq!(disclosure.tts_locality, VoiceProviderLocality::Remote);

    // MCP registration / test / unregistration via gateway JSON-RPC.
    let bearer = RedactedSecret::generate_random_hex_token().unwrap();
    let added = register_desktoppokemon_mcp(&client, None, "http://127.0.0.1:41234/mcp", &bearer)
        .await
        .unwrap();
    assert!(added.ok);
    assert_eq!(added.name, DESKTOP_POKEMON_MCP_NAME);

    let probed = test_desktoppokemon_mcp(&client, None).await.unwrap();
    assert!(probed.ok);
    assert_eq!(probed.tools.len(), 1);

    let removed = unregister_desktoppokemon_mcp(&client, None).await.unwrap();
    assert!(removed);
    // Second removal handles 4064 cleanly as Ok(false).
    let removed_again = unregister_desktoppokemon_mcp(&client, None).await.unwrap();
    assert!(!removed_again);

    // Verify regenerate prompt sent truncate_before_row_id + confirm_truncate: true.
    let rpcs = gw.rpcs();
    assert!(rpcs.iter().any(|r| {
        r.method == "prompt.submit"
            && r.params["truncate_before_row_id"] == json!(10)
            && r.params["confirm_truncate"] == json!(true)
    }));

    client.disconnect().await;
    gw.shutdown();
}

// ── Test 7: Ticket & Secret Redaction ───────────────────────────────────────

#[test]
fn ticket_and_secret_redaction_never_leaks() {
    let raw_ticket = "ultra-sensitive-ticket-99999";
    let ticket = RedactedTicket::new(raw_ticket).unwrap();
    assert_eq!(format!("{ticket}"), "[REDACTED]");
    assert_eq!(format!("{ticket:?}"), "[REDACTED]");

    let attach = AttachResult {
        url: "ws://127.0.0.1:8642/api/ws".into(),
        protocol: GATEWAY_WS_PROTOCOL.into(),
        extra_protocols: Vec::new(),
        ticket,
        state: "ready".into(),
        reason_code: None,
        detail: None,
        endpoint: None,
        client_code_sha: None,
        windows_service_session: Some(false),
    };
    let debug_attach = format!("{attach:?}");
    assert!(debug_attach.contains("[REDACTED]"));
    assert!(!debug_attach.contains(raw_ticket));

    let sudo_resp = ServerRequestResponse::Sudo {
        value: RedactedSecret::new("my-sudo-pass-123"),
    };
    let secret_resp = ServerRequestResponse::Secret {
        value: RedactedSecret::new("sk-live-secret-456"),
    };
    assert!(!format!("{sudo_resp:?}").contains("my-sudo-pass-123"));
    assert!(!format!("{secret_resp:?}").contains("sk-live-secret-456"));
    assert!(format!("{sudo_resp:?}").contains("[REDACTED]"));
    assert!(format!("{secret_resp:?}").contains("[REDACTED]"));
}

// ── Test 8: Profile SOUL.md / MEMORY.md & Path Traversal / Symlink Rejection ──

#[test]
fn persona_read_write_and_traversal_symlink_rejection() {
    let workspace = tempfile::tempdir().unwrap();
    let profile_dir = workspace.path().join("profile-pikachu");
    let outside_dir = workspace.path().join("outside-secret");
    std::fs::create_dir_all(profile_dir.join("memories")).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();
    let outside_file = outside_dir.join("secret.txt");
    std::fs::write(&outside_file, "TOP SECRET").unwrap();

    // Resolve strictly from profiles.list.
    let profiles = vec![ProfileRow {
        name: "u76ae-u5361-u4e18".into(),
        path: profile_dir.to_string_lossy().into_owned(),
        is_default: false,
        model: None,
        provider: None,
        description: String::new(),
        display_name: "皮卡丘".into(),
        display_name_from_machine: false,
        skill_count: 0,
        previous_names: Vec::new(),
        last_session: None,
        canonical_session: None,
        has_avatar: false,
        ui_meta: None,
    }];
    let resolved = resolve_profile_dir(&profiles, "u76ae-u5361-u4e18").unwrap();
    assert_eq!(resolved, std::fs::canonicalize(&profile_dir).unwrap());
    assert!(resolve_profile_dir(&profiles, "unknown-profile").is_err());

    // Normal read/write works.
    write_profile_soul(&resolved, "Energetic electric mouse!").unwrap();
    assert_eq!(
        pet_hermes::read_profile_soul(&resolved).unwrap().as_deref(),
        Some("Energetic electric mouse!")
    );

    // Path traversal & absolute path rejected.
    assert!(matches!(
        validate_path_within_profile(&resolved, Path::new("../outside-secret/secret.txt")),
        Err(HermesError::PathTraversal(_))
    ));
    assert!(matches!(
        validate_path_within_profile(&resolved, &outside_file),
        Err(HermesError::PathTraversal(_))
    ));

    // Unix symlink escape tests (file symlink AND directory symlink).
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        // 1. Leaf symlink for SOUL.md escaping profile dir.
        let soul_path = resolved.join("SOUL.md");
        std::fs::remove_file(&soul_path).unwrap();
        symlink(&outside_file, &soul_path).unwrap();
        assert!(matches!(
            pet_hermes::read_profile_soul(&resolved),
            Err(HermesError::PathTraversal(_))
        ));
        assert!(matches!(
            write_profile_soul(&resolved, "overwrite attempt"),
            Err(HermesError::PathTraversal(_))
        ));
        // Outside file MUST remain untouched.
        assert_eq!(
            std::fs::read_to_string(&outside_file).unwrap(),
            "TOP SECRET"
        );
        std::fs::remove_file(&soul_path).unwrap();

        // 2. Leaf symlink for memories/MEMORY.md escaping profile dir.
        let mem_path = resolved.join("memories").join("MEMORY.md");
        symlink(&outside_file, &mem_path).unwrap();
        assert!(matches!(
            pet_hermes::read_profile_memory(&resolved),
            Err(HermesError::PathTraversal(_))
        ));
        std::fs::remove_file(&mem_path).unwrap();

        // 3. Intermediate directory symlink (`memories -> outside_dir`).
        std::fs::remove_dir_all(resolved.join("memories")).unwrap();
        symlink(&outside_dir, resolved.join("memories")).unwrap();
        assert!(matches!(
            pet_hermes::read_profile_memory(&resolved),
            Err(HermesError::PathTraversal(_))
        ));
    }
}

// ── Test 9: Loopback Streamable-HTTP MCP Server Bridge ──────────────────────

struct MockPetBridge {
    active_pet: Mutex<PetKind>,
    paused: Mutex<bool>,
    rules: Mutex<Vec<ReminderRuleSummary>>,
}

impl Default for MockPetBridge {
    fn default() -> Self {
        Self {
            active_pet: Mutex::new(PetKind::Pikachu),
            paused: Mutex::new(false),
            rules: Mutex::new(vec![ReminderRuleSummary {
                id: "rule-water".into(),
                title: "Drink Water".into(),
                kind: "water".into(),
                interval_minutes: 45,
                enabled: true,
                next_fire_at: Some("2027-01-01T16:30:00Z".into()),
                work_schedule: None,
            }]),
        }
    }
}

#[async_trait]
impl PetControlBridge for MockPetBridge {
    async fn pet_status(&self) -> Result<PetStatusSnapshot, BridgeError> {
        let pet = *self.active_pet.lock().unwrap();
        let paused = *self.paused.lock().unwrap();
        let count = self.rules.lock().unwrap().len();
        Ok(PetStatusSnapshot {
            active_pet: format!("{pet:?}").to_ascii_lowercase(),
            paused,
            paused_until: None,
            active_reminders_count: count,
            next_fire_at: Some("2027-01-01T16:30:00Z".into()),
            summary: format!("{pet:?} active, {count} reminders"),
        })
    }

    async fn list_reminders(&self) -> Result<ReminderListSnapshot, BridgeError> {
        Ok(ReminderListSnapshot {
            rules: self.rules.lock().unwrap().clone(),
            today_completions: vec![ReminderCompletionSummary {
                rule_id: "rule-water".into(),
                title: "Drink Water".into(),
                completed_at: "2027-01-01T10:00:00Z".into(),
            }],
        })
    }

    async fn create_reminder(
        &self,
        input: CreateReminderInput,
    ) -> Result<ReminderRuleSummary, BridgeError> {
        let rule = ReminderRuleSummary {
            id: format!("rule-{}", input.kind),
            title: input.title,
            kind: input.kind,
            interval_minutes: input.interval_minutes,
            enabled: true,
            next_fire_at: None,
            work_schedule: input.work_schedule,
        };
        self.rules.lock().unwrap().push(rule.clone());
        Ok(rule)
    }

    async fn pause_reminders(
        &self,
        preset: PausePreset,
    ) -> Result<PauseRemindersResult, BridgeError> {
        let paused = !matches!(preset, PausePreset::Resume);
        *self.paused.lock().unwrap() = paused;
        Ok(PauseRemindersResult {
            preset,
            paused,
            paused_until: if paused {
                Some("2027-01-01T17:00:00Z".into())
            } else {
                None
            },
            message: if paused {
                "paused".into()
            } else {
                "resumed".into()
            },
        })
    }

    async fn switch_pet(&self, pet_id: PetKind) -> Result<SwitchPetResult, BridgeError> {
        let mut active = self.active_pet.lock().unwrap();
        let prev = format!("{:?}", *active).to_ascii_lowercase();
        *active = pet_id;
        Ok(SwitchPetResult {
            active_pet: pet_id,
            previous_pet: Some(prev),
            message: format!("switched to {pet_id:?}"),
        })
    }
}

async fn raw_http_post(
    addr: SocketAddr,
    path: &str,
    host: &str,
    origin: Option<&str>,
    auth_header: Option<&str>,
    body: &str,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect mcp");
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(o) = origin {
        req.push_str(&format!("Origin: {o}\r\n"));
    }
    if let Some(a) = auth_header {
        req.push_str(&format!("Authorization: {a}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);

    stream.write_all(req.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let text = String::from_utf8_lossy(&response).into_owned();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body_out = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body_out)
}

#[tokio::test]
async fn mcp_bridge_http_jsonrpc_auth_security_and_all_five_tools() {
    let bridge = Arc::new(MockPetBridge::default());
    let cancel = CancellationToken::new();
    let server = McpBridgeServer::start(bridge, cancel.clone())
        .await
        .expect("start mcp server");
    let addr = server.addr();
    let host = format!("127.0.0.1:{}", addr.port());
    let auth = format!("Bearer {}", server.token().expose());

    // Token itself is redacted in Debug/Display.
    assert_eq!(format!("{}", server.token()), "[REDACTED]");
    assert_eq!(format!("{:?}", server.token()), "[REDACTED]");

    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test", "version": "1.0" } }
    })
    .to_string();

    // 1. Missing token -> 401 Unauthorized.
    let (status, _) = raw_http_post(addr, "/mcp", &host, None, None, &init_body).await;
    assert_eq!(status, 401);

    // 2. Wrong token -> 401 Unauthorized.
    let (status, _) = raw_http_post(
        addr,
        "/mcp",
        &host,
        None,
        Some("Bearer wrong-token"),
        &init_body,
    )
    .await;
    assert_eq!(status, 401);

    // 3. Evil Host (DNS rebinding) -> 403 Forbidden.
    let (status, _) = raw_http_post(
        addr,
        "/mcp",
        "evil.example.com",
        None,
        Some(&auth),
        &init_body,
    )
    .await;
    assert_eq!(status, 403);

    // 4. Evil Origin (browser CSRF / suffix trick) -> 403 Forbidden.
    let (status, _) = raw_http_post(
        addr,
        "/mcp",
        &host,
        Some("https://evil.example.com"),
        Some(&auth),
        &init_body,
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = raw_http_post(
        addr,
        "/mcp",
        &host,
        Some("http://127.0.0.1.evil.com"),
        Some(&auth),
        &init_body,
    )
    .await;
    assert_eq!(status, 403);

    // 5. Valid `initialize`.
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &init_body).await;
    assert_eq!(status, 200);
    let init_json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(init_json["result"]["serverInfo"]["name"], "desktoppokemon");
    assert_eq!(init_json["result"]["protocolVersion"], "2025-03-26");

    // 6. `notifications/initialized` -> 202 Accepted.
    let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string();
    let (status, _) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &notif).await;
    assert_eq!(status, 202);

    // 7. `tools/list` returns all 5 deterministic tools.
    let list_body =
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }).to_string();
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &list_body).await;
    assert_eq!(status, 200);
    let list_json: Value = serde_json::from_str(&body).unwrap();
    let tool_names: Vec<&str> = list_json["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tool_names,
        vec![
            "pet_status",
            "list_reminders",
            "create_reminder",
            "pause_reminders",
            "switch_pet"
        ]
    );

    // 8. `tools/call` across all 5 tools.
    let call_status = json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "pet_status", "arguments": {} }
    })
    .to_string();
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &call_status).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["isError"], false);
    assert_eq!(v["result"]["structuredContent"]["active_pet"], "pikachu");

    let call_list = json!({
        "jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": { "name": "list_reminders", "arguments": {} }
    })
    .to_string();
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &call_list).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        v["result"]["structuredContent"]["rules"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        v["result"]["structuredContent"]["today_completions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let call_create = json!({
        "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": {
            "name": "create_reminder",
            "arguments": {
                "title": "Stretch Break",
                "kind": "stretch",
                "interval_minutes": 60,
                "work_schedule": WorkScheduleInput { start_hour: 9, end_hour: 18, days_of_week: vec![1, 2, 3, 4, 5] }
            }
        }
    })
    .to_string();
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &call_create).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["structuredContent"]["title"], "Stretch Break");

    let call_pause = json!({
        "jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": { "name": "pause_reminders", "arguments": { "preset": "2h" } }
    })
    .to_string();
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &call_pause).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["structuredContent"]["paused"], true);

    let call_switch = json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": "switch_pet", "arguments": { "pet_id": "gengar" } }
    })
    .to_string();
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &call_switch).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["result"]["structuredContent"]["active_pet"], "gengar");
    assert_eq!(v["result"]["structuredContent"]["previous_pet"], "pikachu");

    // 8b. Invalid tool args return JSON-RPC -32602.
    let bad_call = json!({
        "jsonrpc": "2.0", "id": 8, "method": "tools/call",
        "params": { "name": "create_reminder", "arguments": { "title": "Bad", "kind": "water", "interval_minutes": 0 } }
    })
    .to_string();
    let (status, body) = raw_http_post(addr, "/mcp", &host, None, Some(&auth), &bad_call).await;
    assert_eq!(status, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["error"]["code"], -32602);

    // 9. Clean shutdown on CancellationToken.
    server.shutdown().await;
    assert!(TcpStream::connect(addr).await.is_err());
}

// ── Test 10: Legacy -32601 reconnect replay via session.events.since ────────

#[tokio::test]
async fn legacy_32601_fallback_replays_watermarks_via_session_events_since() {
    let cfg = MockGatewayConfig {
        resumed_handshake: Some(true),
        support_client_hello: false,
        ..MockGatewayConfig::default()
    };
    let replay_map = Arc::clone(&cfg.replay_events_on_reconnect);
    let gw = start_mock_gateway(cfg).await;

    let connector = Arc::new(RotatingTicketConnector {
        url: gw.ws_url(),
        counter: AtomicUsize::new(0),
    });
    let client = HermesClient::start_with_connector(connector, fast_client_config());
    let mut rx = client.subscribe();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    gw.push_frame(json!({
        "jsonrpc": "2.0", "method": "event",
        "params": { "type": "message.start", "session_id": "sess-legacy", "seq": 1, "payload": {} }
    }));
    let _ = recv_event_matching(&mut rx, |e| matches!(e, HermesEvent::MessageStart { .. })).await;

    replay_map.lock().unwrap().insert(
        "sess-legacy".into(),
        vec![json!({
            "type": "message.complete",
            "session_id": "sess-legacy",
            "seq": 2,
            "payload": { "text": "Replayed via session.events.since!", "status": "complete" }
        })],
    );

    gw.drop_current_connection();

    let completed = recv_event_matching(&mut rx, |e| {
        matches!(e, HermesEvent::MessageComplete { replayed: true, .. })
    })
    .await;
    assert!(matches!(
        completed,
        HermesEvent::MessageComplete { ref text, replayed: true, .. }
            if text == "Replayed via session.events.since!"
    ));
    assert!(gw.rpcs().iter().any(|r| {
        r.method == "session.events.since"
            && r.params["session_id"] == json!("sess-legacy")
            && r.params["last_seen"] == json!(1)
    }));

    client.disconnect().await;
    gw.shutdown();
}

// ── Test 11: Real subprocess CLI discovery, attach, and memory reset ────────

#[cfg(unix)]
#[tokio::test]
async fn cli_probe_attach_and_memory_reset_subprocesses() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let fake_hermes = dir.path().join("hermes");
    let log_file = dir.path().join("args.log");
    let script = format!(
        r#"#!/bin/sh
echo "$@" >> "{}"
case "$*" in
  "--version")
    echo "Hermes Agent v1.1.2 (2026.9.25) · stable"
    exit 0
    ;;
  "gateway service-status --json")
    echo '{{"available":true,"backend":"systemd","choice":"install","enabled":true,"installed":true,"managed":false,"reason":null}}'
    exit 0
    ;;
  *"gateway attach --json"*)
    echo '{{"state":"ready","reason_code":null,"start_context":{{"windows_service_session":false}},"url":"ws://127.0.0.1:9999/api/ws","protocol":"hermes-gateway-v1","protocols":["hermes-gateway-v1","hermes-gateway-ticket.cli-secret-777"],"ticket":"cli-secret-777"}}'
    exit 0
    ;;
  *"memory reset --yes --target user"*)
    echo "Reset USER.md"
    exit 0
    ;;
  *)
    echo "unexpected args: $*" >&2
    exit 2
    ;;
esac
"#,
        log_file.display()
    );
    std::fs::write(&fake_hermes, script).unwrap();
    let mut perms = std::fs::metadata(&fake_hermes).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&fake_hermes, perms).unwrap();

    // 1. probe_hermes runs --version and gateway service-status --json (without -p).
    let probe = pet_hermes::probe_hermes(Some(&fake_hermes)).await;
    assert!(probe.installed);
    assert_eq!(probe.version.as_deref(), Some("1.1.2"));
    assert_eq!(
        probe
            .service_status
            .as_ref()
            .and_then(|s| s.backend.as_deref()),
        Some("systemd")
    );
    assert!(probe.service_status.as_ref().is_some_and(|s| s.enabled));

    // 2. attach_gateway_with_options passes -p <profile> gateway attach --json --recover and redacts ticket.
    let attached = pet_hermes::attach_gateway_with_options(&pet_hermes::AttachOptions {
        binary_override: Some(fake_hermes.clone()),
        profile: Some("u76ae-u5361-u4e18".into()),
        recover: true,
        timeout_secs: Some(15),
    })
    .await
    .unwrap();
    assert_eq!(attached.url, "ws://127.0.0.1:9999/api/ws");
    assert!(!format!("{attached:?}").contains("cli-secret-777"));
    assert!(format!("{attached:?}").contains("[REDACTED]"));
    assert_eq!(
        attached.dial_subprotocols(),
        vec![
            "hermes-gateway-v1".to_string(),
            "hermes-gateway-ticket.cli-secret-777".to_string()
        ]
    );

    // 3. reset_profile_memory_with_binary passes -p <profile> memory reset --yes --target user.
    let reset = pet_hermes::reset_profile_memory_with_binary(
        Some(&fake_hermes),
        Some("u76ae-u5361-u4e18"),
        pet_hermes::MemoryResetTarget::User,
    )
    .await
    .unwrap();
    assert!(reset.stdout.contains("Reset USER.md"));

    let logged = std::fs::read_to_string(&log_file).unwrap();
    assert!(logged.contains("gateway service-status --json\n"));
    assert!(logged.contains("-p u76ae-u5361-u4e18 gateway attach --json --recover --timeout 15\n"));
    assert!(logged.contains("-p u76ae-u5361-u4e18 memory reset --yes --target user\n"));
}

// ── Test 12: Canonical session.mutate omits `profile` & session.prune skipped fails ──

#[tokio::test]
async fn canonical_session_mutate_omits_profile_and_prune_skipped_returns_error() {
    let gw = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        ..MockGatewayConfig::default()
    })
    .await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("tok-canonical").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    // 1. session.create returns `"open_requests": null` and `revision: 1`, `execution_generation: 1`.
    let created = client
        .create_session(CreateSessionParams {
            profile: Some("u76ae-u5361-u4e18".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(created.open_requests.is_empty());

    // 2. list_sessions handles `"preview": null` cleanly.
    let listed = client
        .list_sessions(ListSessionsParams::default())
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].preview, "");

    // 3. Canonical rename, rewind+submit, and delete MUST NOT send `profile` in `session.mutate`.
    let renamed = client
        .rename_session(
            &created.session_id,
            "Canonical Title",
            Some("u76ae-u5361-u4e18"),
        )
        .await
        .unwrap();
    assert_eq!(renamed.title, "Canonical Title");

    let _submitted = client
        .submit_prompt(SubmitPromptParams {
            session_id: created.session_id.clone(),
            text: "Rewind canonical".into(),
            profile: Some("u76ae-u5361-u4e18".into()),
            regenerate_from_row_id: Some(7),
            ..Default::default()
        })
        .await
        .unwrap();

    let deleted = client
        .delete_session(&created.session_id, Some("u76ae-u5361-u4e18"))
        .await
        .unwrap();
    assert_eq!(deleted.deleted, created.session_id);

    // 4. Canonical fallback to `session.prune` when no fence is cached: skipped session MUST fail!
    let skip_err = client
        .delete_session("sess-busy-skip", Some("u76ae-u5361-u4e18"))
        .await
        .expect_err("skipped prune must return error, not false Ok");
    assert!(matches!(skip_err, HermesError::Rpc(_)));

    // Confirm all 3 session.mutate calls omitted `profile`.
    let mutate_rpcs: Vec<_> = gw
        .rpcs()
        .into_iter()
        .filter(|r| r.method == "session.mutate")
        .collect();
    assert_eq!(mutate_rpcs.len(), 3);
    for rpc in &mutate_rpcs {
        assert!(
            rpc.params.get("profile").is_none(),
            "session.mutate must not contain profile: {:?}",
            rpc.params
        );
    }

    client.disconnect().await;
    gw.shutdown();
}

#[tokio::test]
async fn regenerate_rewind_retries_once_after_4009_revision_conflict() {
    let gw = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        conflict_first_rewind: true,
        ..Default::default()
    })
    .await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("tok-rewind-retry").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(3)).await.unwrap();

    // Seed stale revision=1 via session.create (server requires revision=5 for rewind).
    let created = client
        .create_session(CreateSessionParams {
            profile: Some("u76ae-u5361-u4e18".into()),
            ..Default::default()
        })
        .await
        .unwrap();

    let _submitted = client
        .submit_prompt(SubmitPromptParams {
            session_id: created.session_id.clone(),
            text: "hi".into(),
            profile: Some("u76ae-u5361-u4e18".into()),
            regenerate_from_row_id: Some(10),
            ..Default::default()
        })
        .await
        .unwrap();

    let rpcs = gw.rpcs();
    let rewinds: Vec<_> = rpcs
        .iter()
        .filter(|r| r.method == "session.mutate" && r.params["operation"] == "rewind")
        .collect();
    assert_eq!(rewinds.len(), 2);
    assert_eq!(rewinds[0].params["expected_revision"], 1);
    assert_eq!(rewinds[1].params["expected_revision"], 5);
    assert_eq!(rewinds[1].params["payload"]["target_message_id"], 10);
    assert!(rpcs.iter().any(|r| r.method == "session.resume"));

    client.disconnect().await;
    gw.shutdown();
}

// ── Test 13: Explicit JSON `null` deserialization across Hermes wire models ──

#[test]
fn wire_models_deserialize_explicit_json_nulls_cleanly() {
    let snap: pet_hermes::SessionSnapshot = serde_json::from_value(json!({
        "session_id": "s1",
        "message_count": null,
        "messages": null,
        "open_requests": null
    }))
    .expect("SessionSnapshot with nulls");
    assert_eq!(snap.session_id, "s1");
    assert!(snap.messages.is_empty());
    assert!(snap.open_requests.is_empty());

    let row: pet_hermes::SessionSummary = serde_json::from_value(json!({
        "id": "s1",
        "title": null,
        "preview": null,
        "message_count": null
    }))
    .expect("SessionSummary with nulls");
    assert_eq!(row.title, "");
    assert_eq!(row.preview, "");

    let since: pet_hermes::SessionEventsSinceResult = serde_json::from_value(json!({
        "events": null,
        "latest_seq": null,
        "truncated": null,
        "count": null,
        "open_requests": null
    }))
    .expect("SessionEventsSinceResult with nulls");
    assert!(since.events.is_empty());
    assert!(since.open_requests.is_empty());

    let resumed: pet_hermes::SessionResumedResult = serde_json::from_value(json!({
        "capabilities_result": null,
        "skin_etag": null,
        "per_session_replay": null,
        "open_requests": null
    }))
    .expect("SessionResumedResult with nulls");
    assert!(resumed.per_session_replay.is_empty());
    assert!(resumed.open_requests.is_empty());
}

// ── Test 14: Duplicate Origin/Host over raw HTTP rejected with 403 ──────────

#[tokio::test]
async fn mcp_bridge_rejects_duplicate_origin_and_host_headers_over_tcp() {
    let bridge = Arc::new(MockPetBridge::default());
    let cancel = CancellationToken::new();
    let server = McpBridgeServer::start(bridge, cancel).await.unwrap();
    let addr = server.addr();
    let auth = format!("Bearer {}", server.token().expose());
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{}}"#;

    // Duplicate Origin: first loopback, second evil -> 403 Forbidden.
    let raw_dup_origin = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://127.0.0.1:3000\r\nOrigin: https://evil.example\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        addr.port(),
        body.len()
    );
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(raw_dup_origin.as_bytes()).await.unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.unwrap();
    let first_line = String::from_utf8_lossy(&resp)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(first_line.contains("403"), "expected 403, got {first_line}");

    // Duplicate Host -> 403 Forbidden.
    let raw_dup_host = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nHost: evil.example\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        addr.port(),
        body.len()
    );
    let mut stream2 = TcpStream::connect(addr).await.unwrap();
    stream2.write_all(raw_dup_host.as_bytes()).await.unwrap();
    let mut resp2 = Vec::new();
    stream2.read_to_end(&mut resp2).await.unwrap();
    let first_line2 = String::from_utf8_lossy(&resp2)
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
    assert!(
        first_line2.contains("403") || first_line2.contains("400"),
        "expected 403/400 on duplicate Host, got {first_line2}"
    );

    server.shutdown().await;
}

// ── Test 15: prompt.submit strips invalid surfaces & supports canonical attachments ──

#[tokio::test]
async fn prompt_submit_strips_invalid_surface_and_sends_canonical_attachments() {
    let gw = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        ..Default::default()
    })
    .await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("ticket-surface").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(5)).await.unwrap();

    // Passing invalid surface "spotlight" is silently omitted so Hermes never returns 4001!
    let res = client
        .submit_prompt(SubmitPromptParams {
            session_id: "sess-1".into(),
            text: "你好皮卡丘".into(),
            surface: Some("spotlight".into()),
            attachments: Some(vec![CanonicalAttachment {
                path: "/tmp/hermes/cache/images/upload_1.png".into(),
                mime: "image/png".into(),
            }]),
            ..Default::default()
        })
        .await
        .expect("submit_prompt must succeed when invalid surface is stripped");
    assert_eq!(res.status.as_deref(), Some("streaming"));

    // Valid surface "hud" is forwarded, and empty attachments vec is omitted (never triggers 4001).
    client
        .submit_prompt(SubmitPromptParams {
            session_id: "sess-1".into(),
            text: "hud check".into(),
            surface: Some("hud".into()),
            attachments: Some(Vec::new()),
            ..Default::default()
        })
        .await
        .expect("hud surface with empty attachments succeeds");

    let submits: Vec<_> = gw
        .rpcs()
        .into_iter()
        .filter(|r| r.method == "prompt.submit")
        .collect();
    assert_eq!(submits.len(), 2);
    assert!(
        submits[0].params.get("surface").is_none(),
        "invalid surface 'spotlight' must be omitted from prompt.submit"
    );
    assert_eq!(
        submits[0].params["attachments"],
        json!([{ "path": "/tmp/hermes/cache/images/upload_1.png", "mime": "image/png" }])
    );
    assert_eq!(submits[1].params["surface"], json!("hud"));
    assert!(submits[1].params.get("attachments").is_none());

    client.disconnect().await;
    gw.shutdown();
}

// ── Test 16: open_bot_chat canonical resolution ladder ──────────────────────

#[tokio::test]
async fn open_bot_chat_resolves_canonical_session_then_title_then_creates() {
    // 1. Resolved directly via profiles.list(true) -> canonical_session.resolved_id.
    let gw1 = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        canonical_bot_chat_id: Some("bot-chat-tip-9".into()),
        ..Default::default()
    })
    .await;
    let c1 = HermesClient::start_direct(
        gw1.ws_url(),
        RedactedTicket::new("ticket-bc1").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    c1.wait_connected(Duration::from_secs(5)).await.unwrap();
    let snap1 = c1.open_bot_chat(Some("u76ae-u5361-u4e18")).await.unwrap();
    assert_eq!(snap1.session_id, "bot-chat-tip-9");
    c1.disconnect().await;
    gw1.shutdown();

    // 2. Fallback to session.resume { title: "Bot Chat", profile }.
    let gw2 = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        canonical_bot_chat_id: None,
        resume_by_title_id: Some("bot-chat-by-title".into()),
        ..Default::default()
    })
    .await;
    let c2 = HermesClient::start_direct(
        gw2.ws_url(),
        RedactedTicket::new("ticket-bc2").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    c2.wait_connected(Duration::from_secs(5)).await.unwrap();
    let snap2 = c2.open_bot_chat(Some("u76ae-u5361-u4e18")).await.unwrap();
    assert_eq!(snap2.session_id, "bot-chat-by-title");
    assert!(gw2.rpcs().iter().any(|r| {
        r.method == "session.resume"
            && r.params["title"] == "Bot Chat"
            && r.params["profile"] == "u76ae-u5361-u4e18"
    }));
    c2.disconnect().await;
    gw2.shutdown();

    // 3. Fallback to session.create { title: "Bot Chat", source: "gui", profile }.
    let gw3 = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        canonical_bot_chat_id: None,
        resume_by_title_id: None,
        ..Default::default()
    })
    .await;
    let c3 = HermesClient::start_direct(
        gw3.ws_url(),
        RedactedTicket::new("ticket-bc3").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    c3.wait_connected(Duration::from_secs(5)).await.unwrap();
    let snap3 = c3.open_bot_chat(Some("u76ae-u5361-u4e18")).await.unwrap();
    assert_eq!(snap3.session_id, "sess-1");
    assert!(gw3.rpcs().iter().any(|r| {
        r.method == "session.create"
            && r.params["title"] == "Bot Chat"
            && r.params["source"] == "gui"
            && r.params["profile"] == "u76ae-u5361-u4e18"
    }));
    c3.disconnect().await;
    gw3.shutdown();
}

// ── Test 17: complete.slash & slash.exec (+ command.dispatch fallback) ──────

#[tokio::test]
async fn slash_completion_and_exec_match_hermes_contracts() {
    let gw = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        support_slash_exec: true,
        ..Default::default()
    })
    .await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("ticket-slash").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(5)).await.unwrap();

    let comp = client
        .complete_slash("/st", Some("sess-1"), None)
        .await
        .expect("complete.slash must omit null profile");
    assert_eq!(comp.items.len(), 2);
    assert_eq!(comp.items[0].text, "/status");
    assert_eq!(comp.replace_from, Some(0));

    let exec = client
        .exec_slash("status", "sess-1", None)
        .await
        .expect("slash.exec normalizes leading /");
    assert_eq!(exec.output.as_deref(), Some("Executed /status"));
    client.disconnect().await;
    gw.shutdown();

    // Verify `-32601` fallback to `command.dispatch`.
    let gw2 = start_mock_gateway(MockGatewayConfig {
        support_slash_exec: false,
        ..Default::default()
    })
    .await;
    let c2 = HermesClient::start_direct(
        gw2.ws_url(),
        RedactedTicket::new("ticket-slash2").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    c2.wait_connected(Duration::from_secs(5)).await.unwrap();
    let fallback = c2
        .exec_slash("/status verbose", "sess-1", None)
        .await
        .unwrap();
    assert_eq!(fallback.output.as_deref(), Some("Dispatched status"));
    c2.disconnect().await;
    gw2.shutdown();
}

// ── Test 18: image / media / pdf attach_bytes + size cap + fallback ─────────

#[tokio::test]
async fn attach_bytes_rpcs_enforce_caps_and_wire_contracts() {
    let gw = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        support_pdf_attach: true,
        ..Default::default()
    })
    .await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("ticket-att").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(5)).await.unwrap();

    // 1. Valid PNG upload (magic header `\x89PNG\r\n\x1a\n` + 4 bytes) with traversal filename sanitized.
    // Base64 of b"\x89PNG\r\n\x1a\n\x00\x00\x00\x00" = "iVBORw0KGgoAAAAA"
    let img = client
        .attach_image_bytes(
            "sess-1",
            Some("../../evil.png"),
            "data:image/png;base64,iVBORw0KGgoAAAAA",
            None,
        )
        .await
        .unwrap();
    assert!(img.attached);
    assert_eq!(img.mime.as_deref(), Some("image/png"));
    assert_eq!(img.name.as_deref(), Some("evil.png"));

    // 2. Valid MP3 media upload + extensionless pasted blob with MIME fallback.
    let media = client
        .attach_media_bytes("sess-1", Some("clip.mp3"), None, "SUQzAwAAAAAA", None)
        .await
        .unwrap();
    assert!(media.attached);
    assert_eq!(media.mime.as_deref(), Some("audio/mpeg"));

    let blob_media = client
        .attach_media_bytes(
            "sess-1",
            Some("pasted-audio"),
            Some("audio/webm;codecs=opus"),
            "SUQzAwAAAAAA",
            None,
        )
        .await
        .unwrap();
    assert!(blob_media.attached);
    assert!(gw.rpcs().iter().any(|r| {
        r.method == "media.attach_bytes"
            && r.params["ext"] == "weba"
            && r.params["filename"] == "pasted-audio.weba"
    }));

    // 3. Valid PDF upload via pdf.attach.
    let pdf = client
        .attach_pdf_bytes("sess-1", Some("notes.pdf"), "JVBERi0xLjQK", None)
        .await
        .unwrap();
    assert!(pdf.attached);
    assert_eq!(pdf.mime.as_deref(), Some("image/png"));
    assert_eq!(pdf.pages.as_ref().map(Vec::len), Some(1));

    // 4. Reject > 16 MiB image payload before touching wire.
    let huge_b64 = "A".repeat(((MAX_IMAGE_ATTACH_BYTES + 3) / 3) * 4 + 4);
    let too_big = client
        .attach_image_bytes("sess-1", Some("huge.png"), &huge_b64, None)
        .await
        .unwrap_err();
    assert!(matches!(too_big, HermesError::ContentTooLarge { .. }));

    // 5. Reject empty payload.
    assert!(client
        .attach_image_bytes("sess-1", Some("empty.png"), "", None)
        .await
        .is_err());

    client.disconnect().await;
    gw.shutdown();

    // 6. PDF upload on canonical gateway returning 4001 "session not found" falls back cleanly to file.attach!
    let gw_canon = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        legacy_session_not_found_for_pdf: true,
        ..Default::default()
    })
    .await;
    let c_canon = HermesClient::start_direct(
        gw_canon.ws_url(),
        RedactedTicket::new("ticket-pdf-fb").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    c_canon
        .wait_connected(Duration::from_secs(5))
        .await
        .unwrap();
    let pdf_fb = c_canon
        .attach_pdf_bytes("sess-1", Some("spec.pdf"), "JVBERi0xLjQK", None)
        .await
        .unwrap();
    assert!(pdf_fb.attached);
    assert!(pdf_fb.path.is_none());
    assert_eq!(
        pdf_fb.ref_text.as_deref(),
        Some("@file:.hermes/attachments/doc.pdf")
    );
    c_canon.disconnect().await;
    gw_canon.shutdown();

    // 7. When both pdf.attach and file.attach answer 4001 "session not found", surface clear 5028 guidance code.
    let gw_both = start_mock_gateway(MockGatewayConfig {
        session_authority: true,
        legacy_session_not_found_for_pdf: true,
        legacy_session_not_found_for_file: true,
        ..Default::default()
    })
    .await;
    let c_both = HermesClient::start_direct(
        gw_both.ws_url(),
        RedactedTicket::new("ticket-pdf-both").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    c_both.wait_connected(Duration::from_secs(5)).await.unwrap();
    let pdf_err = c_both
        .attach_pdf_bytes("sess-1", Some("spec.pdf"), "JVBERi0xLjQK", None)
        .await
        .unwrap_err();
    assert!(matches!(
        pdf_err,
        HermesError::Rpc(ref rpc)
            if rpc.code == 5028 && rpc.message == "pdf_attach_canonical_unsupported"
    ));
    c_both.disconnect().await;
    gw_both.shutdown();
}

// ── Test 19: voice 4015 recovery + fresh voice.toggle(status) probe ─────────

#[tokio::test]
async fn voice_toggle_unblocks_4015_and_status_probe_recovers_freshly() {
    let avail_flag = Arc::new(Mutex::new(false));
    let gw = start_mock_gateway(MockGatewayConfig {
        require_voice_mode_on: true,
        voice_available: Arc::clone(&avail_flag),
        ..Default::default()
    })
    .await;
    let client = HermesClient::start_direct(
        gw.ws_url(),
        RedactedTicket::new("ticket-voice4015").unwrap(),
        fast_client_config(),
    )
    .unwrap();
    client.wait_connected(Duration::from_secs(5)).await.unwrap();

    // Initially voice mode is off -> voice.record(Start) returns RPC 4015.
    let err = client
        .voice_record(VoiceRecordAction::Start, Some("sess-1"), None)
        .await
        .unwrap_err();
    assert!(matches!(err, HermesError::Rpc(ref rpc) if rpc.code == 4015));

    // Initial status probe sees available=false.
    let status1 = client
        .voice_toggle(VoiceToggleAction::Status, None)
        .await
        .unwrap();
    assert_eq!(status1.available, Some(false));
    assert!(!status1.enabled);

    // Enable voice mode via voice.toggle(On) -> voice.record(Start) succeeds!
    let on = client
        .voice_toggle(VoiceToggleAction::On, None)
        .await
        .unwrap();
    assert!(on.enabled);
    let rec = client
        .voice_record(VoiceRecordAction::Start, Some("sess-1"), None)
        .await
        .unwrap();
    assert_eq!(rec.status, pet_hermes::VoiceRecordStatus::Recording);

    // Simulate mic hot-plug: fresh voice.toggle(Status) now reports available=true!
    *avail_flag.lock().unwrap() = true;
    let status2 = client
        .voice_toggle(VoiceToggleAction::Status, None)
        .await
        .unwrap();
    assert_eq!(status2.available, Some(true));
    assert!(status2.enabled);

    client.disconnect().await;
    gw.shutdown();
}
