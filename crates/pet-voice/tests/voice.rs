use async_trait::async_trait;
use pet_core::{BillingSource, PetId, ProviderId, RiskLevel};
use pet_security::*;
use pet_voice::*;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

type Count = Arc<AtomicUsize>;
struct Mic(Count);
struct Handle(Count);
impl AudioCaptureHandle for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}
impl AudioCaptureSource for Mic {
    fn open(&mut self, _: u64) -> Result<Box<dyn AudioCaptureHandle>, VoiceError> {
        assert_eq!(self.0.fetch_add(1, SeqCst), 0);
        Ok(Box::new(Handle(self.0.clone())))
    }
}
fn wav() -> AudioBuffer {
    encode_wav_16khz_mono_i16(&[42; 32_000]).unwrap()
}

#[test]
fn capture_lifetime_and_empty_or_corrupt_input() {
    let count = Count::default();
    let mut ptt = PttController::new(Mic(count.clone()));
    assert_eq!(count.load(SeqCst), 0);
    assert!(matches!(ptt.poll_timeout(0), Ok(PttEvent::Idle)));
    assert!(ptt.push_chunk(&[1, 2], 0).is_err());
    ptt.press(1).unwrap();
    assert_eq!(count.load(SeqCst), 1);
    assert_eq!(ptt.press(2), Err(VoiceError::Busy));
    ptt.push_chunk(&[1, 2], 3).unwrap();
    assert_eq!(&ptt.release(4).unwrap().as_bytes()[44..], &[1, 2]);
    assert_eq!(count.load(SeqCst), 0);
    ptt.press(5).unwrap();
    ptt.cancel();
    assert_eq!(count.load(SeqCst), 0);
    ptt.press(6).unwrap();
    assert_eq!(ptt.release(7).unwrap_err(), VoiceError::AudioInvalid);
    assert_eq!(count.load(SeqCst), 0);
    ptt.press(8).unwrap();
    assert_eq!(
        ptt.push_chunk(&[1], 8).unwrap_err(),
        VoiceError::AudioInvalid
    );
    assert_eq!(count.load(SeqCst), 0);
    ptt.press(9).unwrap();
    drop(ptt);
    assert_eq!(count.load(SeqCst), 0);
}

#[test]
fn cutoff_by_deadline_without_data_on_chunk_and_at_byte_cap() {
    let count = Count::default();
    let mut ptt = PttController::new(Mic(count.clone()));
    for with_chunk in [false, true] {
        assert_eq!(ptt.press(100).unwrap(), 30_100);
        ptt.push_chunk(&[2; 32], 101).unwrap();
        assert!(matches!(ptt.poll_timeout(30_099), Ok(PttEvent::Recording)));
        let event = if with_chunk {
            ptt.push_chunk(&[4; 32], 30_100)
        } else {
            ptt.poll_timeout(30_100)
        };
        assert!(matches!(event, Ok(PttEvent::CutoffReached(_))));
        assert_eq!(count.load(SeqCst), 0);
    }
    ptt.press(0).unwrap();
    assert_eq!(
        ptt.poll_timeout(30_000).unwrap_err(),
        VoiceError::AudioInvalid
    );
    assert_eq!(count.load(SeqCst), 0);
    ptt.press(0).unwrap();
    let PttEvent::CutoffReached(audio) = ptt.push_chunk(&vec![0; MAX_PCM_BYTES + 2], 3).unwrap()
    else {
        panic!()
    };
    assert_eq!(count.load(SeqCst), 0);
    assert_eq!(audio.duration_ms(), 30_000);
    assert_eq!(audio.byte_count(), 960_044);
}

#[test]
fn exact_pcm_header_limits_and_private_debug() {
    let audio = encode_wav_16khz_mono_i16(b"sk-private").unwrap();
    assert_eq!(&audio.as_bytes()[..44], b"RIFF\x2e\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x0a\0\0\0");
    assert_eq!(&audio.as_bytes()[44..], b"sk-private");
    for bad in [&[][..], &[1], &vec![0; 960_002]] {
        assert_eq!(
            encode_wav_16khz_mono_i16(bad).unwrap_err(),
            VoiceError::AudioInvalid
        );
    }
    assert_eq!(
        format!("{audio:?}"),
        "AudioBuffer { byte_count: 54, duration_ms: 1, .. }"
    );
}

fn id(name: &str) -> ProviderId {
    ProviderId::new(name).unwrap()
}
fn whisper(
    base: &str,
    auth: VoiceAuth,
    disclosed: bool,
) -> Result<WhisperHttpAsrProvider, VoiceError> {
    WhisperHttpAsrProvider::new(id("speech"), base, auth, "whisper-1", Some("zh"), disclosed)
}
async fn listen() -> (TcpListener, String) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    (server, base)
}
async fn read_request(listener: &TcpListener) -> (TcpStream, Vec<u8>) {
    let (mut stream, _) = listener.accept().await.unwrap();
    let mut data = vec![];
    loop {
        assert!(stream.read_buf(&mut data).await.unwrap() > 0);
        if let Some(offset) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&data[..offset]).to_ascii_lowercase();
            let n: usize = headers
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            if data.len() >= offset + 4 + n {
                return (stream, data);
            }
        }
    }
}
async fn reply(server: TcpListener, response: impl AsRef<[u8]>) -> Vec<u8> {
    let (mut stream, data) = timeout(Duration::from_secs(3), read_request(&server))
        .await
        .unwrap();
    stream.write_all(response.as_ref()).await.unwrap();
    data
}
fn ok(body: &[u8]) -> Vec<u8> {
    [
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(),
        body,
    ]
    .concat()
}

#[test]
fn strict_endpoint_authorities_and_local_auth() {
    for url in [
        "http://127.1",
        "https://127.1",
        "http://localhost@evil",
        "http://localhost:80\\@evil",
        "http://localhost#",
        "http://localhost/?a",
        " http://localhost",
        "http://local\thost",
        "http://localhost.",
        "http://2130706433",
        "http://%6cocalhost",
        "http://127.0.0.2",
        "http://example.com",
        "file:///tmp",
    ] {
        assert!(
            matches!(
                whisper(url, VoiceAuth::NoneLocal, true),
                Err(VoiceError::InvalidEndpoint)
            ),
            "{url}"
        );
    }
    for url in [
        "http://localhost",
        "http://127.0.0.1:6000/v1",
        "http://[::1]:80",
    ] {
        assert!(
            whisper(url, VoiceAuth::NoneLocal, false)
                .unwrap()
                .descriptor()
                .is_local
        );
    }
    assert!(matches!(
        whisper("https://example.com", VoiceAuth::NoneLocal, false),
        Err(VoiceError::PrivacyUndisclosed)
    ));
    assert!(matches!(
        whisper("https://example.com", VoiceAuth::NoneLocal, true),
        Err(VoiceError::Credential)
    ));
}

#[cfg(target_os = "linux")]
fn secrets() -> Arc<SecretStore> {
    Arc::new(SecretStore::new(Arc::new(
        pet_platform::InMemorySecretBackend::default(),
    )))
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn whisper_runtime_secret_multipart_wav_and_transcript() {
    let (server, base) = listen().await;
    let store = secrets();
    let provider = whisper(&base, VoiceAuth::ApiKeyDpapi(store.clone()), false).unwrap();
    assert_eq!(
        provider
            .transcribe(wav(), CancellationToken::new())
            .await
            .unwrap_err(),
        VoiceError::Credential
    );
    store
        .set_secret("speech", "api_key", b"sk-runtime")
        .unwrap();
    let (transcript, data) = tokio::join!(
        provider.transcribe(wav(), CancellationToken::new()),
        reply(server, ok(br#"{"text":"sk-private","language":"en"}"#))
    );
    let text = String::from_utf8_lossy(&data);
    assert!(text.starts_with("POST /audio/transcriptions HTTP/1.1\r\n"));
    assert!(text.contains("authorization: Bearer sk-runtime\r\n"));
    let boundary = text
        .lines()
        .find_map(|s| s.strip_prefix("content-type: multipart/form-data; boundary="))
        .unwrap();
    assert!(text.ends_with(&format!("\r\n--{boundary}--\r\n")));
    assert!(text.contains("name=\"model\"\r\n\r\nwhisper-1\r\n"));
    assert!(text.contains("name=\"language\"\r\n\r\nzh\r\n"));
    assert!(
        text.contains("name=\"file\"; filename=\"ptt.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF")
    );
    let offset = text.find("RIFF").unwrap();
    assert_eq!(&data[offset..offset + 32044], wav().as_bytes());
    let transcript = transcript.unwrap();
    assert_eq!(transcript.text, "sk-private");
    assert_eq!(transcript.language.as_deref(), Some("en"));
    assert_eq!(transcript.duration_ms, 1000);
    assert!(transcript.usage_estimated);
    assert!(!format!("{transcript:?}").contains("sk-private"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn no_redirect_or_diagnostic_leak() {
    let (server, base) = listen().await;
    let (target, location) = listen().await;
    let store = secrets();
    store
        .set_secret("speech", "api_key", b"sk-runtime")
        .unwrap();
    let provider = whisper(&base, VoiceAuth::ApiKeyDpapi(store), false).unwrap();
    let response = format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 10\r\n\r\nsk-private");
    let (result, _) = tokio::join!(
        provider.transcribe(wav(), CancellationToken::new()),
        reply(server, response)
    );
    let e = result.unwrap_err();
    assert_eq!(e, VoiceError::Http(307));
    assert_eq!(format!("{e:?} {e}"), "Http(307) voice HTTP status 307");
    assert!(timeout(Duration::from_millis(50), target.accept())
        .await
        .is_err());
}

#[tokio::test]
async fn midflight_cancel_and_bounded_unknown_length_response() {
    let (server, base) = listen().await;
    let provider = whisper(&base, VoiceAuth::NoneLocal, false).unwrap();
    let cancel = CancellationToken::new();
    let (result, _) = tokio::join!(provider.transcribe(wav(), cancel.clone()), async {
        let (stream, _) = read_request(&server).await;
        cancel.cancel();
        drop(stream);
    });
    assert_eq!(result.unwrap_err(), VoiceError::Cancelled);
    let response = [
        &b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n"[..],
        &vec![42; 256 * 1024 + 1],
    ]
    .concat();
    let (result, _) = tokio::join!(
        provider.transcribe(wav(), CancellationToken::new()),
        reply(server, response)
    );
    assert_eq!(result.unwrap_err(), VoiceError::OutputLimit);
}

#[tokio::test]
async fn malformed_upstream_body_is_opaque() {
    let (server, base) = listen().await;
    let provider = whisper(&base, VoiceAuth::NoneLocal, false).unwrap();
    let (result, _) = tokio::join!(
        provider.transcribe(wav(), CancellationToken::new()),
        reply(server, ok(b"sk-private https://example.com RIFF"))
    );
    assert_eq!(result.unwrap_err(), VoiceError::Protocol);
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}
struct Recognizer {
    descriptor: AsrDescriptor,
    error: Option<VoiceError>,
    calls: AtomicUsize,
}
impl Recognizer {
    fn new(name: &str, is_local: bool, error: Option<VoiceError>) -> Self {
        Self {
            descriptor: AsrDescriptor {
                id: id(name),
                display_name: name.into(),
                billing_source: if is_local {
                    BillingSource::LocalFree
                } else {
                    BillingSource::ApiPayAsYouGo
                },
                is_local,
                remote_audio_upload_disclosed: !is_local,
            },
            error,
            calls: AtomicUsize::new(0),
        }
    }
    fn route(&self) -> AsrRoute<'_> {
        AsrRoute {
            provider: self,
            usd_per_minute: if self.descriptor.is_local { 0. } else { 0.6 },
            tokens_per_second: 10,
        }
    }
}
#[async_trait]
impl AsrProvider for Recognizer {
    fn descriptor(&self) -> &AsrDescriptor {
        &self.descriptor
    }
    fn availability(&self) -> VoiceAvailability {
        VoiceAvailability::Ready
    }
    async fn transcribe(
        &self,
        audio: AudioBuffer,
        _: CancellationToken,
    ) -> Result<Transcript, VoiceError> {
        self.calls.fetch_add(1, SeqCst);
        if let Some(e) = self.error {
            return Err(e);
        }
        Ok(Transcript {
            text: "hello".into(),
            language: None,
            duration_ms: audio.duration_ms(),
            usage_estimated: true,
        })
    }
}
fn grant(expires_at_ms: Option<i64>) -> PermissionGrantRecord {
    PermissionGrantRecord {
        id: "consent".into(),
        scope_type: GrantScope::PaidFallbackOptIn,
        scope_pattern: "paid".into(),
        risk_level: RiskLevel::L2,
        decision: GrantDecision::Allow,
        note: None,
        expires_at_ms,
        created_at_ms: 0,
    }
}

#[tokio::test]
async fn paid_retry_requires_both_flag_and_current_exact_grant() {
    let local = Recognizer::new("local", true, Some(VoiceError::Transport));
    let paid = Recognizer::new("paid", false, None);
    let store = InMemoryUsageLedgerStore::default();
    let grants = InMemoryGrantStore::default();
    let policy = VoicePolicy::new(
        BudgetLedger::new(&store, BudgetLimits::default()),
        PermissionGateway::new(&grants),
    );
    let mut router = AsrRouter::new(local.route(), &policy);
    router.fallback = Some(paid.route());
    assert!(!router.allow_paid_fallback);
    grants.save_grant(&grant(None)).unwrap();
    for (enabled, expiry) in [(false, None), (true, Some(1))] {
        router.allow_paid_fallback = enabled;
        grants.save_grant(&grant(expiry)).unwrap();
        assert_eq!(
            router
                .transcribe(wav(), CancellationToken::new())
                .await
                .unwrap_err(),
            VoiceError::PaidFallbackDenied
        );
        assert_eq!(router.attempts()[0].error, Some(VoiceError::Transport));
    }
    grants
        .save_grant(&PermissionGrantRecord {
            scope_pattern: "other".into(),
            ..grant(None)
        })
        .unwrap();
    assert_eq!(
        router
            .transcribe(wav(), CancellationToken::new())
            .await
            .unwrap_err(),
        VoiceError::PaidFallbackDenied
    );
    assert_eq!(paid.calls.load(SeqCst), 0);
    grants.save_grant(&grant(None)).unwrap();
    router
        .transcribe(wav(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(router.attempts().len(), 2);
    assert_eq!(paid.calls.load(SeqCst), 1);
    grants.revoke_grant("consent").unwrap();
    assert_eq!(
        router
            .transcribe(wav(), CancellationToken::new())
            .await
            .unwrap_err(),
        VoiceError::PaidFallbackDenied
    );
    assert_eq!(paid.calls.load(SeqCst), 1);
    let usage = store.usage_totals(Some("paid"), now()).unwrap();
    assert_eq!(usage.daily_tokens, 10);
    assert_eq!(usage.monthly_usd, 0.01);
    assert_eq!(usage.rpm, 1);
}

#[tokio::test]
async fn rate_and_budget_blocks_guard_both_routes() {
    for (limits, reason) in [
        (
            BudgetLimits {
                rpm: Some(0),
                ..Default::default()
            },
            BudgetCheckResult::RateLimited,
        ),
        (
            BudgetLimits {
                rph: Some(0),
                ..Default::default()
            },
            BudgetCheckResult::RateLimited,
        ),
        (
            BudgetLimits {
                monthly_usd: Some(0.),
                ..Default::default()
            },
            BudgetCheckResult::Blocked100Pct,
        ),
        (
            BudgetLimits {
                daily_tokens: Some(0),
                ..Default::default()
            },
            BudgetCheckResult::Blocked100Pct,
        ),
    ] {
        let local = Recognizer::new("local", true, None);
        let paid = Recognizer::new("paid", false, None);
        let store = InMemoryUsageLedgerStore::default();
        let grants = InMemoryGrantStore::default();
        let policy = VoicePolicy::new(
            BudgetLedger::new(&store, limits),
            PermissionGateway::new(&grants),
        );
        let mut router = AsrRouter::new(local.route(), &policy);
        router.fallback = Some(paid.route());
        assert_eq!(
            router
                .transcribe(wav(), CancellationToken::new())
                .await
                .unwrap_err(),
            VoiceError::PaidFallbackDenied
        );
        assert_eq!(router.attempts()[0].preflight, Some(reason));
        router.allow_paid_fallback = true;
        grants.save_grant(&grant(None)).unwrap();
        assert_eq!(
            router
                .transcribe(wav(), CancellationToken::new())
                .await
                .unwrap_err(),
            VoiceError::Budget(reason)
        );
        assert_eq!(router.attempts()[1].preflight, Some(reason));
        assert_eq!(local.calls.load(SeqCst) + paid.calls.load(SeqCst), 0);
    }
}

#[tokio::test]
async fn warns_at_eighty_and_blocks_at_one_hundred_percent() {
    use BudgetCheckResult::*;
    let paid = Recognizer::new("paid", false, None);
    let store = InMemoryUsageLedgerStore::default();
    let grants = InMemoryGrantStore::default();
    let mut ledger = BudgetLedger::new(&store, BudgetLimits::default());
    ledger.per_provider.insert(
        "paid".into(),
        BudgetLimits {
            daily_usd: Some(0.05),
            ..Default::default()
        },
    );
    let policy = VoicePolicy::new(ledger, PermissionGateway::new(&grants));
    let mut router = AsrRouter::new(paid.route(), &policy);
    for expected in [
        Allowed,
        Allowed,
        Allowed,
        AllowedWithWarning80Pct,
        Blocked100Pct,
    ] {
        router
            .transcribe(wav(), CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(router.attempts()[0].after, Some(expected));
    }
    assert_eq!(
        router.attempts()[0].preflight,
        Some(AllowedWithWarning80Pct)
    );
    assert_eq!(
        router
            .transcribe(wav(), CancellationToken::new())
            .await
            .unwrap_err(),
        VoiceError::Budget(Blocked100Pct)
    );
    assert_eq!(paid.calls.load(SeqCst), 5);
    let usage = store.usage_totals(None, now()).unwrap();
    assert_eq!(usage.daily_usd, 0.05);
    assert_eq!(usage.monthly_tokens, 50);
    assert_eq!(usage.rph, 5);
}

struct BrokenLedger {
    fail_reads: bool,
}
impl UsageLedgerStore for BrokenLedger {
    fn append_usage(&self, _: &UsageRecord) -> Result<(), StoreError> {
        Err(StoreError::Unavailable)
    }
    fn usage_record(&self, _: &str) -> Result<Option<UsageRecord>, StoreError> {
        Err(StoreError::Unavailable)
    }
    fn usage_totals(&self, _: Option<&str>, _: i64) -> Result<UsageTotals, StoreError> {
        if self.fail_reads {
            Err(StoreError::Unavailable)
        } else {
            Ok(UsageTotals::default())
        }
    }
}

#[tokio::test]
async fn accounting_failure_blocks_retries_even_with_consent() {
    for fail_reads in [false, true] {
        let local = Recognizer::new("local", true, None);
        let paid = Recognizer::new("paid", false, None);
        let store = BrokenLedger { fail_reads };
        let grants = InMemoryGrantStore::default();
        grants.save_grant(&grant(None)).unwrap();
        let policy = VoicePolicy::new(
            BudgetLedger::new(&store, BudgetLimits::default()),
            PermissionGateway::new(&grants),
        );
        let mut router = AsrRouter::new(local.route(), &policy);
        router.fallback = Some(paid.route());
        router.allow_paid_fallback = true;
        for _ in 0..2 {
            assert_eq!(
                router
                    .transcribe(wav(), CancellationToken::new())
                    .await
                    .unwrap_err(),
                VoiceError::AccountingUnavailable
            );
        }
        assert_eq!(local.calls.load(SeqCst), usize::from(!fail_reads));
        assert_eq!(paid.calls.load(SeqCst), 0);
    }
}

fn speech() -> TtsRequest {
    TtsRequest {
        text: "say sk-private and Bearer hello".into(),
        profile: VoiceProfile::new("test", 3., -20., f32::NAN),
        pet_id: PetId::new("pet").unwrap(),
    }
}
#[tokio::test]
async fn no_fake_success_for_disabled_or_unconfigured_providers() {
    assert_eq!(
        UnconfiguredNativeTts.availability(),
        VoiceAvailability::NotConfigured
    );
    assert_eq!(
        UnconfiguredNativeTts
            .speak(speech(), CancellationToken::new())
            .await,
        Err(VoiceError::NotConfigured)
    );
    assert_eq!(
        LocalWhisperCppAsr.availability(),
        VoiceAvailability::NotConfigured
    );
    assert_eq!(
        LocalWhisperCppAsr
            .transcribe(wav(), CancellationToken::new())
            .await
            .unwrap_err(),
        VoiceError::NotConfigured
    );
    let disabled = ExternalHttpTtsProvider::default();
    assert_eq!(disabled.availability(), VoiceAvailability::Disabled);
    assert_eq!(
        disabled.speak(speech(), CancellationToken::new()).await,
        Err(VoiceError::Disabled)
    );
}

struct Speaker<'a> {
    seen: &'a Mutex<Option<(String, CancellationToken)>>,
    stops: &'a AtomicUsize,
}
#[async_trait]
impl TtsProvider for Speaker<'_> {
    fn descriptor(&self) -> &TtsDescriptor {
        UnconfiguredNativeTts.descriptor()
    }
    fn availability(&self) -> VoiceAvailability {
        VoiceAvailability::Ready
    }
    async fn speak(&self, req: TtsRequest, cancel: CancellationToken) -> Result<(), VoiceError> {
        assert_eq!(
            (
                req.profile.rate(),
                req.profile.pitch(),
                req.profile.volume()
            ),
            (2., -12., 0.)
        );
        *self.seen.lock().unwrap() = Some((req.text, cancel));
        std::future::pending().await
    }
    fn stop(&self) {
        self.stops.fetch_add(1, SeqCst);
    }
}

#[tokio::test]
async fn tts_redacts_serializes_and_interrupts_even_uncooperative_playback() {
    let store = InMemoryUsageLedgerStore::default();
    let grants = InMemoryGrantStore::default();
    let policy = VoicePolicy::new(
        BudgetLedger::new(&store, BudgetLimits::default()),
        PermissionGateway::new(&grants),
    );
    let seen = Mutex::new(None);
    let stops = AtomicUsize::new(0);
    let mut controller = TtsController::new(
        Speaker {
            seen: &seen,
            stops: &stops,
        },
        &policy,
    );
    controller.focus_or_fullscreen_dnd = true;
    assert_eq!(
        controller.speak(speech(), CancellationToken::new()).await,
        Err(VoiceError::Disabled)
    );
    assert!(seen.lock().unwrap().is_none());
    controller.focus_or_fullscreen_dnd = false;
    for hotkey in [true, false] {
        let before = stops.load(SeqCst);
        let cancel = CancellationToken::new();
        let (result, _) = tokio::join!(biased;
            controller.speak(speech(),cancel.clone()),
            async {
                assert_eq!(controller.speak(speech(),CancellationToken::new()).await,Err(VoiceError::Busy));
                if hotkey { controller.stop(); } else { cancel.cancel(); }
            }
        );
        assert_eq!(result, Err(VoiceError::Cancelled));
        let (text, token) = seen.lock().unwrap().take().unwrap();
        assert_eq!(text, "say [REDACTED_SECRET] and [REDACTED_SECRET]");
        assert!(token.is_cancelled());
        assert_eq!(stops.load(SeqCst), before + 1);
    }
}

#[derive(Default)]
struct Sink(AtomicUsize);
#[async_trait]
impl WavPlayback for Sink {
    async fn play(
        &self,
        audio: &[u8],
        _: &VoiceProfile,
        _: CancellationToken,
    ) -> Result<(), VoiceError> {
        assert_eq!(audio, wav().as_bytes());
        self.0.fetch_add(1, SeqCst);
        Ok(())
    }
    fn stop(&self) {}
}

#[tokio::test]
async fn external_tts_disclosure_budget_and_playback() {
    let (server, base) = listen().await;
    let store = InMemoryUsageLedgerStore::default();
    let grants = InMemoryGrantStore::default();
    let policy = VoicePolicy::new(
        BudgetLedger::new(
            &store,
            BudgetLimits {
                rpm: Some(1),
                ..Default::default()
            },
        ),
        PermissionGateway::new(&grants),
    );
    let sink = Sink::default();
    let config = |disclosed| HttpTtsConfig {
        id: id("speaker"),
        base_url: &base,
        auth: VoiceAuth::NoneLocal,
        disclosed,
        model: "voice",
        usd_per_million_characters: 0.,
    };
    assert!(matches!(
        ExternalHttpTtsProvider::enable(config(false), &sink, &policy),
        Err(VoiceError::PrivacyUndisclosed)
    ));
    let tts = ExternalHttpTtsProvider::enable(config(true), &sink, &policy).unwrap();
    assert_eq!(tts.availability(), VoiceAvailability::Ready);
    let (spoken, data) = tokio::join!(
        tts.speak(speech(), CancellationToken::new()),
        reply(server, ok(wav().as_bytes()))
    );
    spoken.unwrap();
    let request = String::from_utf8(data).unwrap();
    assert!(request.starts_with("POST /audio/speech HTTP/1.1"));
    assert!(request.contains("[REDACTED_SECRET]"));
    assert!(!request.contains("sk-private"));
    assert_eq!(sink.0.load(SeqCst), 1);
    assert_eq!(
        tts.speak(speech(), CancellationToken::new()).await,
        Err(VoiceError::Budget(BudgetCheckResult::RateLimited))
    );
    assert_eq!(sink.0.load(SeqCst), 1);
}

#[tokio::test]
async fn external_tts_in_flight_abort_no_playback() {
    let (server, base) = listen().await;
    let store = InMemoryUsageLedgerStore::default();
    let grants = InMemoryGrantStore::default();
    let policy = VoicePolicy::new(
        BudgetLedger::new(&store, BudgetLimits::default()),
        PermissionGateway::new(&grants),
    );
    let sink = Sink::default();
    let tts = ExternalHttpTtsProvider::enable(
        HttpTtsConfig {
            id: id("speaker"),
            base_url: &base,
            auth: VoiceAuth::NoneLocal,
            disclosed: true,
            model: "voice",
            usd_per_million_characters: 0.,
        },
        &sink,
        &policy,
    )
    .unwrap();
    let (result, _) = tokio::join!(tts.speak(speech(), CancellationToken::new()), async {
        let (stream, _) = read_request(&server).await;
        tts.stop();
        drop(stream);
    });
    assert_eq!(result, Err(VoiceError::Cancelled));
    assert_eq!(sink.0.load(SeqCst), 0);
}

// Revoke consent while the fallback's provider-specific usage is being read.
struct RevokingLedger<'a>(&'a InMemoryGrantStore, InMemoryUsageLedgerStore);
impl UsageLedgerStore for RevokingLedger<'_> {
    fn append_usage(&self, record: &UsageRecord) -> Result<(), StoreError> {
        self.1.append_usage(record)
    }
    fn usage_record(&self, id: &str) -> Result<Option<UsageRecord>, StoreError> {
        self.1.usage_record(id)
    }
    fn usage_totals(&self, provider: Option<&str>, now_ms: i64) -> Result<UsageTotals, StoreError> {
        if provider == Some("paid") {
            self.0.revoke_grant("consent")?;
        }
        self.1.usage_totals(provider, now_ms)
    }
}

#[tokio::test]
async fn revoked_during_preflight_never_dispatches() {
    let grants = InMemoryGrantStore::default();
    grants.save_grant(&grant(None)).unwrap();
    let store = RevokingLedger(&grants, InMemoryUsageLedgerStore::default());
    let mut ledger = BudgetLedger::new(&store, BudgetLimits::default());
    ledger
        .per_provider
        .insert("paid".into(), BudgetLimits::default());
    let policy = VoicePolicy::new(ledger, PermissionGateway::new(&grants));
    let primary = Recognizer::new("local", true, Some(VoiceError::Http(429)));
    let paid = Recognizer::new("paid", false, None);
    let mut router = AsrRouter::new(primary.route(), &policy);
    router.fallback = Some(paid.route());
    router.allow_paid_fallback = true;
    assert_eq!(
        router
            .transcribe(wav(), CancellationToken::new())
            .await
            .unwrap_err(),
        VoiceError::PaidFallbackDenied
    );
    assert_eq!(
        router.attempts()[1].preflight,
        Some(BudgetCheckResult::Allowed)
    );
    assert_eq!(paid.calls.load(SeqCst), 0);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn paid_http_tts_fallback_is_guarded_before_secret_access() {
    let (server, base) = listen().await;
    let grants = InMemoryGrantStore::default();
    let store = InMemoryUsageLedgerStore::default();
    let policy = VoicePolicy::new(
        BudgetLedger::new(&store, BudgetLimits::default()),
        PermissionGateway::new(&grants),
    );
    let sink = Sink::default();
    let keys = secrets();
    let mut tts = ExternalHttpTtsProvider::enable(
        HttpTtsConfig {
            id: id("paid"),
            base_url: &base,
            auth: VoiceAuth::ApiKeyDpapi(keys.clone()),
            disclosed: true,
            model: "voice",
            usd_per_million_characters: 5.,
        },
        &sink,
        &policy,
    )
    .unwrap()
    .into_controller()
    .unwrap();
    tts.fallback_from = Some(BillingSource::LocalFree);
    for enable in [false, true] {
        tts.allow_paid_fallback = enable;
        assert_eq!(
            tts.speak(speech(), CancellationToken::new()).await,
            Err(VoiceError::PaidFallbackDenied)
        );
    }
    grants.save_grant(&grant(None)).unwrap();
    keys.set_secret("paid", "api_key", b"sk-rotated").unwrap();
    let (result, request) = tokio::join!(
        tts.speak(speech(), CancellationToken::new()),
        reply(server, ok(wav().as_bytes()))
    );
    result.unwrap();
    assert!(String::from_utf8_lossy(&request).contains("authorization: Bearer sk-rotated\r\n"));
    assert_eq!(sink.0.load(SeqCst), 1);
    assert!(store.usage_totals(Some("paid"), now()).unwrap().daily_usd > 0.);
}
