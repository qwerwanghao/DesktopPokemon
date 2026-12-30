use crate::VoiceError;
use pet_core::{BillingSource, ProviderId};
use pet_security::SecretStore;
use reqwest::{
    header::{HeaderValue, AUTHORIZATION},
    Client, RequestBuilder, Url,
};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

const RESPONSE_LIMIT: usize = 256 * 1024;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(30);

pub enum VoiceAuth {
    NoneLocal,
    ApiKeyDpapi(Arc<SecretStore>),
}

pub(crate) struct VoiceHttp {
    client: Client,
    base: String,
    auth: VoiceAuth,
    pub local: bool,
}

fn endpoint(raw: &str) -> Option<(Url, bool)> {
    let (scheme, rest) = raw.split_once("://")?;
    let authority = rest.split('/').next()?;
    if authority.is_empty()
        || authority.contains(['@', '%'])
        || authority.ends_with(':')
        || raw.contains(['\\', '?', '#'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !scheme.eq_ignore_ascii_case(url.scheme()) {
        return None;
    }
    let host = url.host_str()?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]");
    // URL parsing normalizes aliases such as 127.1 and expanded IPv6.
    if local
        && !authority
            .to_ascii_lowercase()
            .strip_prefix(host)
            .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(':'))
    {
        return None;
    }
    (url.scheme() == "https" || (url.scheme() == "http" && local)).then_some((url, local))
}

impl VoiceHttp {
    pub fn new(base: &str, auth: VoiceAuth, disclosed: bool) -> Result<Self, VoiceError> {
        let (url, local) = endpoint(base).ok_or(VoiceError::InvalidEndpoint)?;
        if !local && !disclosed {
            return Err(VoiceError::PrivacyUndisclosed);
        }
        if !local && matches!(auth, VoiceAuth::NoneLocal) {
            return Err(VoiceError::Credential);
        }
        let _ = rustls_graviola::default_provider().install_default();
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(TIMEOUT)
            .build()
            .map_err(network)?;
        Ok(Self {
            client,
            base: url.as_str().trim_end_matches('/').into(),
            auth,
            local,
        })
    }

    pub fn billing(&self) -> BillingSource {
        match self.auth {
            VoiceAuth::NoneLocal => BillingSource::LocalFree,
            VoiceAuth::ApiKeyDpapi(_) => BillingSource::ApiPayAsYouGo,
        }
    }

    pub fn post(
        &self,
        id: &ProviderId,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<RequestBuilder, VoiceError> {
        if cancel.is_cancelled() {
            return Err(VoiceError::Cancelled);
        }
        let mut req = self.client.post(format!("{}{path}", self.base));
        if let VoiceAuth::ApiKeyDpapi(store) = &self.auth {
            let key = store
                .get_secret(id.as_str(), "api_key")
                .map_err(|_| VoiceError::Credential)?
                .ok_or(VoiceError::Credential)?;
            if key.expose().is_empty() || !key.expose().iter().all(u8::is_ascii_graphic) {
                return Err(VoiceError::Credential);
            }
            let mut bearer = Zeroizing::new(Vec::with_capacity(7 + key.expose().len()));
            bearer.extend_from_slice(b"Bearer ");
            bearer.extend_from_slice(key.expose());
            let mut header =
                HeaderValue::from_bytes(&bearer).map_err(|_| VoiceError::Credential)?;
            header.set_sensitive(true);
            req = req.header(AUTHORIZATION, header);
        }
        Ok(req)
    }
}

fn network(err: reqwest::Error) -> VoiceError {
    if err.is_timeout() {
        VoiceError::Timeout
    } else {
        VoiceError::Transport
    }
}

pub(crate) async fn send(
    req: RequestBuilder,
    cancel: &CancellationToken,
) -> Result<Zeroizing<Vec<u8>>, VoiceError> {
    let receive = async {
        let mut response = req.send().await.map_err(network)?;
        if !response.status().is_success() {
            return Err(VoiceError::Http(response.status().as_u16()));
        }
        if response
            .content_length()
            .is_some_and(|n| n > RESPONSE_LIMIT as u64)
        {
            return Err(VoiceError::OutputLimit);
        }
        let mut data = Zeroizing::new(Vec::with_capacity(RESPONSE_LIMIT));
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            if chunk.len() > RESPONSE_LIMIT - data.len() {
                return Err(VoiceError::OutputLimit);
            }
            data.extend_from_slice(&chunk);
        }
        Ok(data)
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(VoiceError::Cancelled),
        result = receive => result,
    }
}
