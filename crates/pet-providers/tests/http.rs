#![cfg(target_os = "linux")]
use pet_core::{BillingSource, ProviderId};
use pet_providers::*;
use pet_security::{DataClass::*, SecretStore};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::{io::AsyncWriteExt, net::TcpListener};
use tokio_util::sync::CancellationToken;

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

fn req() -> ChatRequest {
    let mut r = ChatRequest::new(
        "mini",
        vec![
            ChatMessage::new(MessageRole::System, "system", NormalMemory),
            ChatMessage::new(MessageRole::User, "hello sk-importantsecret", NormalMemory),
        ],
    );
    r.tools.push(ToolDefinition {
        name: "weather".into(),
        description: "Bearer secretvalue".into(),
        parameters: json!({"type":"object"}),
    });
    r
}
fn id() -> ProviderId {
    ProviderId::new("api").unwrap()
}
fn store() -> Arc<SecretStore> {
    let s = SecretStore::new(Arc::new(pet_platform::InMemorySecretBackend::default()));
    s.set_secret("api", "api_key", b"fixture-key").unwrap();
    Arc::new(s)
}
#[test]
fn endpoint_and_auth_policy() {
    for url in [
        "http://127.1",
        "http://example.com",
        "http://127.0.0.2",
        "http://localhost.example.com",
        "http://localhost@evil",
        "http://[::2]",
        "https://x?token=key",
        "ftp://localhost",
        "http://2130706433",
    ] {
        assert!(OllamaProvider::new(id(), url).is_err(), "{url}");
    }
    for url in [
        "http://localhost:3000",
        "http://127.0.0.1",
        "http://[::1]",
        "https://example.com",
    ] {
        let provider = OllamaProvider::new(id(), url).unwrap();
        assert_eq!(
            provider.descriptor().billing_source,
            BillingSource::LocalFree
        );
        assert_eq!(provider.descriptor().auth_mode, AuthMode::NoneLocal);
    }
}
#[tokio::test]
async fn privacy_checked_before_transport_and_secret_lookup() {
    let remote = OpenAiCompatProvider::new(id(), "http://localhost:1", store()).unwrap();
    let ollama = OllamaProvider::new(id(), "https://example.com").unwrap();
    for class in [LocalOnlyMemory, RestrictedMemory, Secrets] {
        let mut r = req();
        r.messages[0].class = class;
        for p in [&remote as &dyn ModelProvider, &ollama] {
            assert_eq!(
                p.complete(r.clone(), CancellationToken::new()).await,
                Err(ProviderError::Privacy)
            );
        }
    }
}

fn sse(events: Vec<Value>) -> String {
    events
        .iter()
        .map(|v| format!("event: message\r\ndata: {v}\r\n\r\n"))
        .collect()
}
fn fixtures(i: usize) -> (Value, String) {
    match i {
        0 => {
            let call = json!({"id":"id","function":{"name":"weather","arguments":"{\"a\":1}"}});
            let normal = json!({"choices":[{"message":{"content":"你好","tool_calls":[call]}}],"usage":{"prompt_tokens":4,"completion_tokens":2}});
            let stream = sse(vec![
                json!({"choices":[{"delta":{"content":"你","tool_calls":[{"index":0,"id":"id","function":{"name":"weather","arguments":"{\"a\":"}}]}}]}),
                json!({"choices":[{"delta":{"content":"好","tool_calls":[{"index":0,"function":{"arguments":"1}"}}]}}]}),
                json!({"choices":[],"usage":normal["usage"]}),
            ]) + "data: [DONE]\n\n";
            (normal, stream)
        }
        1 => {
            let call = json!({"type":"tool_use","id":"id","name":"weather","input":{"a":1}});
            let normal = json!({"content":[{"type":"text","text":"你好"},call],"usage":{"input_tokens":4,"output_tokens":2}});
            (
                normal,
                sse(vec![
                    json!({"type":"message_start","message":{"usage":{"input_tokens":4}}}),
                    json!({"type":"content_block_delta","index":0,"delta":{"text":"你好"}}),
                    json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"id","name":"weather","input":{}}}),
                    json!({"type":"content_block_delta","index":1,"delta":{"partial_json":"{\"a\":1}"}}),
                    json!({"type":"message_delta","usage":{"output_tokens":2}}),
                    json!({"type":"message_stop"}),
                ]),
            )
        }
        2 => {
            let v = json!({"candidates":[{"content":{"parts":[{"text":"你好"},{"functionCall":{"name":"weather","args":{"a":1}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":2}});
            (v.clone(), sse(vec![v]))
        }
        _ => {
            let v = json!({"message":{"content":"你好","tool_calls":[{"function":{"name":"weather","arguments":{"a":1}}}]},"done":true,"prompt_eval_count":4,"eval_count":2});
            (v.clone(), format!("{v}\n"))
        }
    }
}

#[tokio::test]
async fn all_wire_formats_completion_stream_tools_redaction_and_error() {
    for i in 0..4 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let provider: Box<dyn ModelProvider> = match i {
            0 => Box::new(OpenAiCompatProvider::new(id(), &base, store()).unwrap()),
            1 => Box::new(AnthropicProvider::new(id(), &base, store()).unwrap()),
            2 => Box::new(GeminiProvider::new(id(), &base, store()).unwrap()),
            _ => Box::new(OllamaProvider::new(id(), &base).unwrap()),
        };
        let server = tokio::spawn(async move {
            let (normal, stream) = fixtures(i);
            for (j, body) in [normal.to_string(), stream, "fixture-key".to_owned()]
                .iter()
                .enumerate()
            {
                let (mut sock, _) = listener.accept().await.unwrap();
                let (headers, v) = request(&mut sock).await;
                let path = [
                    "/chat/completions",
                    "/v1/messages",
                    if j == 1 {
                        "/v1beta/models/mini:streamGenerateContent?alt=sse"
                    } else {
                        "/v1beta/models/mini:generateContent"
                    },
                    "/api/chat",
                ][i];
                assert!(headers.starts_with(&format!("POST {path} ")));
                match i {
                    0 => assert!(headers.contains("authorization: Bearer fixture-key")),
                    1 => {
                        assert!(
                            headers.contains("anthropic-version: 2023-06-01")
                                && headers.contains("x-api-key: fixture-key")
                        );
                        assert_eq!(v["system"], "system");
                        assert!(v["tools"][0]["input_schema"].is_object());
                    }
                    2 => {
                        assert!(headers.contains("x-goog-api-key: fixture-key"));
                        assert!(v["tools"][0]["functionDeclarations"].is_array());
                        assert!(v["contents"][0]["parts"].is_array());
                    }
                    _ => assert!(!headers.contains("fixture-key")),
                }
                let text = v.to_string();
                assert!(text.contains("[REDACTED_SECRET]"));
                for secret in ["fixture-key", "importantsecret", "secretvalue"] {
                    assert!(!text.contains(secret));
                }
                let status = if j == 2 {
                    "429 Too Many Requests"
                } else {
                    "200 OK"
                };
                let typ = if j == 1 {
                    "text/event-stream"
                } else {
                    "application/json"
                };
                sock.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: {typ}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).as_bytes()).await.unwrap();
                for part in body.as_bytes().chunks(5) {
                    sock.write_all(part).await.unwrap();
                }
            }
        });
        let mut r = req();
        if i == 3 {
            r.messages[1].class = LocalOnlyMemory;
        }
        let normal = provider
            .complete(r.clone(), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(normal.text, "你好");
        assert_eq!(normal.tool_calls[0].arguments, json!({"a":1}));
        assert_eq!(
            normal.usage,
            Some(TokenUsage {
                input_tokens: 4,
                output_tokens: 2
            })
        );
        let deltas = Arc::new(Mutex::new(vec![]));
        let copy = deltas.clone();
        let streamed = provider
            .stream(
                r.clone(),
                CancellationToken::new(),
                Box::new(move |d| copy.lock().unwrap().push(d)),
            )
            .await
            .unwrap();
        assert_eq!(streamed, normal);
        assert!(deltas
            .lock()
            .unwrap()
            .iter()
            .any(|d| matches!(d, StreamDelta::ToolCall(_))));
        let error = provider
            .complete(r, CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(error, ProviderError::Http(429));
        assert!(!format!("{error:?} {error}").contains("fixture-key"));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn first_delta_arrives_before_eof_and_cancellation_interrupts_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = OpenAiCompatProvider::new(
        id(),
        &format!("http://{}", listener.local_addr().unwrap()),
        store(),
    )
    .unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        request(&mut socket).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n").await.unwrap();
        let mut buf = [0u8; 1];
        assert_eq!(
            tokio::io::AsyncReadExt::read(&mut socket, &mut buf)
                .await
                .unwrap(),
            0
        );
    });
    let cancel = CancellationToken::new();
    let copy = cancel.clone();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        provider.stream(
            req(),
            cancel,
            Box::new(move |d| {
                assert_eq!(d, StreamDelta::Text("first".into()));
                copy.cancel();
            }),
        ),
    )
    .await
    .unwrap();
    assert_eq!(result, Err(ProviderError::Cancelled));
    server.await.unwrap();
}
#[tokio::test]
async fn no_secret_before_configuration_or_across_redirects() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let secrets = store();
    secrets.delete_secret("api", "api_key").unwrap();
    let provider = OpenAiCompatProvider::new(id(), &base, secrets.clone()).unwrap();
    assert_eq!(
        provider.health_check(CancellationToken::new()).await,
        Err(ProviderError::Credential)
    );
    secrets.set_secret("api", "api_key", b"rotated").unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (headers, _) = request(&mut socket).await;
        assert!(
            headers.starts_with("GET /models ")
                && headers.contains("authorization: Bearer rotated")
        );
        socket.write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {base}/redirect\r\nContent-Length: 0\r\n\r\n").as_bytes()).await.unwrap();
    });
    assert_eq!(
        provider.health_check(CancellationToken::new()).await,
        Err(ProviderError::Http(307))
    );
    server.await.unwrap();
}
