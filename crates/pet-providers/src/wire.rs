use crate::{
    http::Protocol::{self, *},
    traits::*,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use ProviderError::Protocol as Invalid;

pub fn payload(p: Protocol, r: &ChatRequest, stream: bool) -> Value {
    let mut system = vec![];
    let mut messages = vec![];
    for m in &r.messages {
        if matches!(p, OpenAi | Ollama) {
            let mut msg = json!(m);
            if !m.tool_calls.is_empty() {
                let calls = m.tool_calls.iter().map(|t| {
                    let args = if p == OpenAi {
                        // Redact structured values before the OpenAI double encoding.
                        Value::String(
                            pet_security::Redactor::default()
                                .redact_json(&t.arguments)
                                .to_string(),
                        )
                    } else {
                        t.arguments.clone()
                    };
                    json!({"id":t.id,"type":"function","function":{"name":t.name,"arguments":args}})
                });
                msg["tool_calls"] = Value::Array(calls.collect());
            }
            messages.push(msg);
        } else if m.role == MessageRole::System {
            system.push(m.content.as_str());
        } else {
            let assistant = m.role == MessageRole::Assistant;
            let mut parts = vec![];
            if m.role == MessageRole::Tool {
                parts.push(if p == Anthropic {
                    json!({"type":"tool_result","tool_use_id":m.tool_call_id,"content":m.content})
                } else {
                    json!({"functionResponse":{"name":m.name,"response":{"result":m.content}}})
                });
            } else if !m.content.is_empty() {
                parts.push(if p == Anthropic {
                    json!({"type":"text","text":m.content})
                } else {
                    json!({"text":m.content})
                });
            }
            for t in &m.tool_calls {
                parts.push(if p == Anthropic {
                    json!({"type":"tool_use","id":t.id,"name":t.name,"input":t.arguments})
                } else {
                    json!({"functionCall":{"name":t.name,"args":t.arguments}})
                });
            }
            messages.push(if p == Anthropic {
                json!({"role":if assistant{"assistant"}else{"user"},"content":parts})
            } else {
                json!({"role":if assistant{"model"}else{"user"},"parts":parts})
            });
        }
    }
    let mut body = match p {
        Gemini => json!({"contents":messages,"generationConfig":{"maxOutputTokens":r.max_tokens}}),
        Ollama => {
            json!({"model":r.model,"messages":messages,"stream":stream,"options":{"num_predict":r.max_tokens}})
        }
        _ => json!({"model":r.model,"messages":messages,"max_tokens":r.max_tokens,"stream":stream}),
    };
    if p == OpenAi && stream {
        body["stream_options"] = json!({"include_usage":true});
    }
    if !system.is_empty() {
        let text = system.join("\n");
        if p == Gemini {
            body["systemInstruction"] = json!({"parts":[{"text":text}]});
        } else {
            body["system"] = text.into();
        }
    }
    if !r.tools.is_empty() {
        body["tools"] = if p == Gemini {
            json!([{"functionDeclarations":r.tools}])
        } else {
            let tools = r.tools.iter().map(|t| {
                if p == Anthropic {
                    json!({"name":t.name,"description":t.description,"input_schema":t.parameters})
                } else {
                    json!({"type":"function","function":t})
                }
            });
            Value::Array(tools.collect())
        };
    }
    body
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    fragments: String,
    args: Option<Value>,
}

pub struct Decoder {
    protocol: Protocol,
    sink: Option<DeltaSink>,
    response: ChatResponse,
    calls: BTreeMap<u64, PartialCall>,
    pending: Vec<u8>,
    event: String,
    done: bool,
    terminal: bool,
}
impl Decoder {
    pub fn new(protocol: Protocol, sink: Option<DeltaSink>) -> Self {
        Self {
            protocol,
            sink,
            response: ChatResponse::default(),
            calls: BTreeMap::new(),
            pending: vec![],
            event: String::new(),
            done: false,
            terminal: false,
        }
    }
    pub fn push(&mut self, chunk: &[u8]) -> Result<bool, ProviderError> {
        if self.sink.is_none() {
            self.pending.extend_from_slice(chunk);
            return Ok(false);
        }
        for part in chunk.split_inclusive(|&b| b == b'\n') {
            self.pending.extend_from_slice(part);
            if part.ends_with(b"\n") {
                self.line()?;
                if self.done {
                    break;
                }
            }
        }
        Ok(self.done)
    }
    fn line(&mut self) -> Result<(), ProviderError> {
        let bytes = std::mem::take(&mut self.pending);
        let line = std::str::from_utf8(&bytes)
            .map_err(|_| Invalid)?
            .trim_end_matches(['\r', '\n']);
        if self.protocol == Ollama && !line.is_empty() {
            return self.frame(line);
        }
        if line.is_empty() && !self.event.is_empty() {
            let event = std::mem::take(&mut self.event);
            self.frame(event.trim())?;
        } else if let Some(data) = line.strip_prefix("data:") {
            self.event.push_str(data);
            self.event.push('\n');
        }
        Ok(())
    }
    fn text(&mut self, v: &Value) {
        if let Some(text) = v.as_str().filter(|s| !s.is_empty()) {
            self.response.text.push_str(text);
            if let Some(sink) = &mut self.sink {
                sink(StreamDelta::Text(text.into()));
            }
        }
    }
    fn usage(&mut self, input: &Value, output: &Value) {
        if let Some(n) = input.as_u64() {
            self.response.usage.get_or_insert_default().input_tokens = n;
        }
        if let Some(n) = output.as_u64() {
            self.response.usage.get_or_insert_default().output_tokens = n;
        }
    }
    fn frame(&mut self, raw: &str) -> Result<(), ProviderError> {
        if raw == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let v: Value = serde_json::from_str(raw).map_err(|_| Invalid)?;
        if !v.is_object() || !v["error"].is_null() {
            return Err(Invalid);
        }
        let u = &v["usage"];
        match self.protocol {
            OpenAi | Ollama => {
                let c = &v["choices"][0];
                let msg = if self.protocol == Ollama {
                    self.done = v["done"] == true;
                    self.usage(&v["prompt_eval_count"], &v["eval_count"]);
                    &v["message"]
                } else {
                    self.terminal |= c["finish_reason"].is_string();
                    self.usage(&u["prompt_tokens"], &u["completion_tokens"]);
                    if c["delta"].is_object() {
                        &c["delta"]
                    } else {
                        &c["message"]
                    }
                };
                self.text(&msg["content"]);
                for (n, t) in array(&msg["tool_calls"]).iter().enumerate() {
                    let idx = if self.protocol == Ollama {
                        self.calls.len() as u64
                    } else {
                        t["index"].as_u64().unwrap_or(n as u64)
                    };
                    let call = self.calls.entry(idx).or_default();
                    call.id.push_str(t["id"].as_str().unwrap_or_default());
                    let f = &t["function"];
                    call.name.push_str(f["name"].as_str().unwrap_or_default());
                    if let Some(s) = f["arguments"].as_str() {
                        call.fragments.push_str(s);
                    } else if f["arguments"].is_object() {
                        call.args = Some(f["arguments"].clone());
                    }
                }
            }
            Anthropic => {
                if v["type"] == "error" {
                    return Err(Invalid);
                }
                self.done = v["type"] == "message_stop";
                self.usage(&v["message"]["usage"]["input_tokens"], &u["output_tokens"]);
                self.usage(&u["input_tokens"], &Value::Null);
                let idx = v["index"].as_u64().unwrap_or(0);
                for (i, b) in array(&v["content"])
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (i as u64, b))
                    .chain([(idx, &v["content_block"]), (idx, &v["delta"])])
                {
                    self.text(&b["text"]);
                    if b["type"] == "tool_use" {
                        self.calls.insert(
                            i,
                            PartialCall {
                                id: string(&b["id"])?,
                                name: string(&b["name"])?,
                                args: Some(b["input"].clone()),
                                ..Default::default()
                            },
                        );
                    }
                    if let Some(part) = b["partial_json"].as_str() {
                        self.calls
                            .get_mut(&i)
                            .ok_or(Invalid)?
                            .fragments
                            .push_str(part);
                    }
                }
            }
            Gemini => {
                let u = &v["usageMetadata"];
                self.usage(&u["promptTokenCount"], &u["candidatesTokenCount"]);
                let c = &v["candidates"][0];
                self.terminal |= c["finishReason"].is_string();
                for b in array(&c["content"]["parts"]) {
                    self.text(&b["text"]);
                    let f = &b["functionCall"];
                    if f.is_object() {
                        let i = self.calls.len() as u64;
                        self.calls.insert(
                            i,
                            PartialCall {
                                id: f["id"].as_str().unwrap_or_default().into(),
                                name: string(&f["name"])?,
                                args: Some(f["args"].clone()),
                                ..Default::default()
                            },
                        );
                    }
                }
            }
        }
        Ok(())
    }
    pub fn finish(mut self) -> Result<ChatResponse, ProviderError> {
        if self.sink.is_none() {
            let bytes = std::mem::take(&mut self.pending);
            self.frame(std::str::from_utf8(&bytes).map_err(|_| Invalid)?)?;
        } else {
            if !self.pending.is_empty() {
                self.line()?;
            }
            if !self.event.is_empty() {
                self.line()?;
            }
            if !self.done && !self.terminal {
                return Err(Invalid);
            }
        }
        for (i, c) in self.calls {
            let arguments = if c.fragments.is_empty() {
                c.args.ok_or(Invalid)?
            } else {
                serde_json::from_str(&c.fragments).map_err(|_| Invalid)?
            };
            if !arguments.is_object() || c.name.is_empty() {
                return Err(Invalid);
            }
            let call = ToolCall {
                id: if c.id.is_empty() {
                    format!("call_{i}")
                } else {
                    c.id
                },
                name: c.name,
                arguments,
            };
            if let Some(sink) = &mut self.sink {
                sink(StreamDelta::ToolCall(call.clone()));
            }
            self.response.tool_calls.push(call);
        }
        if self.response.text.is_empty() && self.response.tool_calls.is_empty() {
            return Err(Invalid);
        }
        if let (Some(mut sink), Some(usage)) = (self.sink, self.response.usage) {
            sink(StreamDelta::Usage(usage));
        }
        Ok(self.response)
    }
}
fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn string(v: &Value) -> Result<String, ProviderError> {
    v.as_str().map(str::to_owned).ok_or(Invalid)
}
