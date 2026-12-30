use crate::{
    traits::*,
    wire::{self, Decoder},
};
use async_trait::async_trait;
use pet_core::{BillingSource, ProviderId};
use pet_security::{Redactor, SecretStore};
use reqwest::{header::HeaderValue, Client, RequestBuilder};
use std::{future::Future, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use ProviderError::{Cancelled, Configuration, Credential, OutputLimit, Timeout, Transport};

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

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Protocol {
    OpenAi,
    Anthropic,
    Gemini,
    Ollama,
}
use Protocol::*;

struct Http {
    descriptor: ProviderDescriptor,
    base: String,
    protocol: Protocol,
    client: Client,
    store: Option<Arc<SecretStore>>,
    local: bool,
}
impl Http {
    fn new(
        id: ProviderId,
        base: &str,
        protocol: Protocol,
        store: Option<Arc<SecretStore>>,
    ) -> Result<Self, ProviderError> {
        let (url, loopback) = endpoint(base).ok_or(Configuration)?;
        let local = protocol == Ollama && loopback;
        let (key, name) = match protocol {
            OpenAi => ("openai_compat", "OpenAI compatible"),
            Anthropic => ("anthropic", "Anthropic"),
            Gemini => ("gemini", "Gemini"),
            Ollama => ("ollama", "Ollama"),
        };
        let descriptor = ProviderDescriptor {
            id,
            display_name: name.into(),
            protocol: key.into(),
            auth_mode: if protocol == Ollama {
                AuthMode::NoneLocal
            } else {
                AuthMode::ApiKeyDpapi
            },
            billing_source: if protocol == Ollama {
                BillingSource::LocalFree
            } else {
                BillingSource::ApiPayAsYouGo
            },
            subscription_scope_note: if protocol == Ollama {
                "Ollama 无 API 费用，仅回环地址可处理本地记忆。"
            } else {
                "API 按量计费，不使用本机 CLI 订阅。"
            }
            .into(),
            tos_compliance_note: "请遵守服务商条款与速率限制。回环 HTTP 使用明文传输。".into(),
            capabilities: ProviderCapabilities {
                supports_streaming: true,
                supports_tool_calling: true,
                supports_json_mode: false,
                supports_vision: false,
                max_context_tokens: 0,
                pure_inference_only: false,
            },
        };
        // Preserve a provider already installed by the host.
        let _ = rustls_graviola::default_provider().install_default();
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|_| Transport)?;
        Ok(Self {
            descriptor,
            base: url.as_str().trim_end_matches('/').into(),
            protocol,
            client,
            store,
            local,
        })
    }
    fn auth(&self, mut req: RequestBuilder) -> Result<RequestBuilder, ProviderError> {
        if self.protocol == Anthropic {
            req = req.header("anthropic-version", "2023-06-01");
        }
        if let Some(store) = &self.store {
            let secret = store
                .get_secret(self.descriptor.id.as_str(), "api_key")
                .map_err(|_| Credential)?
                .ok_or(Credential)?;
            let key = std::str::from_utf8(secret.expose()).map_err(|_| Credential)?;
            if key.trim().is_empty() {
                return Err(Credential);
            }
            let (name, value) = match self.protocol {
                OpenAi => (
                    "authorization",
                    HeaderValue::from_str(&format!("Bearer {key}")),
                ),
                Anthropic => ("x-api-key", HeaderValue::from_str(key)),
                Gemini => ("x-goog-api-key", HeaderValue::from_str(key)),
                Ollama => return Err(Configuration),
            };
            let mut header = value.map_err(|_| Credential)?;
            header.set_sensitive(true);
            req = req.header(name, header);
        }
        Ok(req)
    }
    async fn check(&self) -> Result<(), ProviderError> {
        let path = match self.protocol {
            OpenAi => "/models",
            Anthropic => "/v1/models",
            Gemini => "/v1beta/models",
            Ollama => "/api/tags",
        };
        send(self.auth(self.client.get(format!("{}{path}", self.base)))?).await?;
        Ok(())
    }
    async fn infer(
        &self,
        req: ChatRequest,
        sink: Option<DeltaSink>,
    ) -> Result<ChatResponse, ProviderError> {
        req.validate(self.local)?;
        let stream = sink.is_some();
        let path = match self.protocol {
            OpenAi => "/chat/completions".into(),
            Anthropic => "/v1/messages".into(),
            Ollama => "/api/chat".into(),
            Gemini => {
                if !req
                    .model
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
                {
                    return Err(Configuration);
                }
                let action = if stream {
                    "streamGenerateContent?alt=sse"
                } else {
                    "generateContent"
                };
                format!("/v1beta/models/{}:{action}", req.model)
            }
        };
        let payload = Redactor::default().redact_json(&wire::payload(self.protocol, &req, stream));
        let mut response = send(
            self.auth(self.client.post(format!("{}{path}", self.base)))?
                .json(&payload),
        )
        .await?;
        let mut decoder = Decoder::new(self.protocol, sink);
        let mut bytes = 0;
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            bytes += chunk.len();
            if bytes > 8 * 1024 * 1024 {
                return Err(OutputLimit);
            }
            if decoder.push(&chunk)? {
                break;
            }
        }
        decoder.finish()
    }
}
fn network(err: reqwest::Error) -> ProviderError {
    if err.is_timeout() {
        Timeout
    } else {
        Transport
    }
}
async fn send(req: RequestBuilder) -> Result<reqwest::Response, ProviderError> {
    let response = req.send().await.map_err(network)?;
    if !response.status().is_success() {
        return Err(ProviderError::Http(response.status().as_u16()));
    }
    Ok(response)
}
async fn cancellable<T>(
    token: CancellationToken,
    f: impl Future<Output = Result<T, ProviderError>>,
) -> Result<T, ProviderError> {
    tokio::select! {biased; _=token.cancelled()=>Err(Cancelled), r=f=>r}
}
macro_rules! adapter {
    ($name:ident,$proto:ident $(,$store:ident)?)=>{
        pub struct $name(Http);
        impl $name {
            pub fn new(id:ProviderId,base_url:&str $(,$store:Arc<SecretStore>)?)->Result<Self,ProviderError>{
                Http::new(id,base_url,$proto,adapter!(@store $($store)?)).map(Self)
            }
        }
        #[async_trait]
        impl ModelProvider for $name{
            fn descriptor(&self)->&ProviderDescriptor{&self.0.descriptor}
            async fn health_check(&self,cancel:CancellationToken)->Result<(),ProviderError>{cancellable(cancel,self.0.check()).await}
            async fn complete(&self,req:ChatRequest,cancel:CancellationToken)->Result<ChatResponse,ProviderError>{cancellable(cancel,self.0.infer(req,None)).await}
            async fn stream(&self,req:ChatRequest,cancel:CancellationToken,sink:DeltaSink)->Result<ChatResponse,ProviderError>{cancellable(cancel,self.0.infer(req,Some(sink))).await}
        }
    };
    (@store $s:ident)=>{Some($s)};
    (@store)=>{None};
}
adapter!(OpenAiCompatProvider, OpenAi, store);
adapter!(AnthropicProvider, Anthropic, store);
adapter!(GeminiProvider, Gemini, store);
adapter!(OllamaProvider, Ollama);
