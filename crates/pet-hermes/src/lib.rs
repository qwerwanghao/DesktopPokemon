//! Standalone Hermes Agent gateway client, discovery/attach, profile persona/memory
//! access, and reverse local MCP control bridge for DesktopPokemon.

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");
pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME, pet_platform::CRATE_NAME];

pub mod audio_http;
pub mod client;
pub mod discover;
pub mod error;
pub mod local_tts;
pub mod mcp_bridge;
pub mod persona;
pub mod protocol;
pub mod secret;
pub mod state;

pub use audio_http::{
    validate_gateway_http_origin, AudioSpeakResult, AudioSttLeaseResult, AudioTranscribeResult,
    HermesAudioHttpClient, MintedTicket, TicketSource, MAX_AUDIO_UPLOAD_BYTES,
    NATIVE_HTTP_TICKET_HEADER,
};

pub use client::{
    CliGatewayConnector, DirectGatewayConnector, GatewayConnector, HermesClient,
    HermesClientConfig, ReconnectPolicy,
};
pub use discover::{
    attach_gateway, attach_gateway_with_options, normalize_hermes_stt_language,
    normalize_hermes_stt_model, parse_attach_json, parse_hermes_version, parse_service_status_json,
    probe_hermes, resolve_hermes_binary, set_hermes_stt_config_cli, set_hermes_stt_language_cli,
    validate_gateway_ws_url, validate_hermes_stt_idle_unload_seconds, validate_profile_name,
    AttachOptions, AttachResult, GatewayEndpointInfo, GatewayServiceStatus, HermesProbe,
    HermesSttConfigPatch, MAX_HERMES_STT_IDLE_UNLOAD_SECONDS, VALID_HERMES_LOCAL_STT_MODELS,
};
pub use error::{
    HermesError, RpcError, HERMES_ALREADY_EXISTS_CODE, HERMES_NOT_FOUND_CODE,
    JSON_RPC_INTERNAL_ERROR, JSON_RPC_INVALID_PARAMS, JSON_RPC_METHOD_NOT_FOUND,
    JSON_RPC_PARSE_ERROR,
};
pub use local_tts::{
    LocalTtsConfig, LocalTtsStatus, LOCAL_TTS_AUTOSTART_NAME, LOCAL_TTS_DEFAULT_HOST,
    LOCAL_TTS_DEFAULT_PORT, LOCAL_TTS_LEGACY_TASK_NAME,
};
pub use mcp_bridge::{
    mcp_tool_definitions, register_desktoppokemon_mcp, test_desktoppokemon_mcp,
    unregister_desktoppokemon_mcp, unregister_desktoppokemon_mcp_cli, BridgeError,
    CreateReminderInput, McpBridgeServer, PausePreset, PauseRemindersResult, PetControlBridge,
    PetKind, PetStatusSnapshot, ReminderCompletionSummary, ReminderListSnapshot,
    ReminderRuleSummary, SwitchPetResult, WorkScheduleInput, DESKTOP_POKEMON_MCP_NAME,
    MCP_HTTP_PATH, MCP_PROTOCOL_VERSION,
};
pub use persona::{
    read_profile_memory, read_profile_soul, read_validated_profile_file, reset_profile_memory,
    reset_profile_memory_with_binary, resolve_profile_dir, validate_path_within_profile,
    write_profile_soul, MemoryResetResult, MemoryResetTarget, ProfileMemoryFiles, MAX_MEMORY_BYTES,
    MAX_SOUL_BYTES,
};
pub use protocol::{
    classify_stt_provider, classify_tts_provider, decode_base64_bounded,
    decode_unicode_profile_slug, disclosure_from_config_show, disclosure_from_full_config,
    infer_image_mime_from_bytes_or_name, infer_media_ext_and_mime, infer_media_ext_from_mime,
    is_admissible_attachment_mime, is_valid_hermes_surface, resolve_profile_display_name,
    sanitize_attachment_filename, strip_base64_data_url_prefix, ApprovalChoice, ApprovalJob,
    ApprovalRequestPayload, AttachBytesResult, CanonicalAttachment, CanonicalClientIdentity,
    ClarifyOutcome, ClarifyQuestion, ClarifyRequestPayload, ClientCapabilitiesParams,
    ClientCapabilitiesResult, ClientHelloParams, CompleteSlashResult, ConfigGetResult,
    ConfigSection, ConfigShowResult, ConfigureProfileParams, ConfigureProfileResult,
    CreateProfileParams, CreateProfileResult, CreateSessionParams, DeleteSessionResult,
    GatewayReadyPayload, InterruptSessionResult, ListSessionsParams, McpProbeTool,
    McpServersAddResult, McpServersRemoveResult, McpServersTestResult, OpenRequestEntry, PdfPage,
    PersistedTurn, ProfileCanonicalSession, ProfileCapabilityEntry, ProfileDescription,
    ProfileMcpEntry, ProfileModelPin, ProfileRow, ProfileSessionPreview, ProfilesListResult,
    RawGatewayEvent, RenameSessionResult, SecretRequestPayload, ServerRequestResponse,
    SessionEventsSinceResult, SessionHistory, SessionListScope, SessionReplaySnapshot,
    SessionResumedResult, SessionSnapshot, SessionSummary, SlashCompletionItem, SlashExecResult,
    SubmitPromptParams, SubmitPromptResult, SudoRequestPayload, TranscriptMessage, TurnStatus,
    UsageSnapshot, VoicePrivacyDisclosure, VoiceProviderLocality, VoiceRecordAction,
    VoiceRecordResult, VoiceRecordStatus, VoiceToggleAction, VoiceToggleResult, VoiceTtsResult,
    GATEWAY_WS_PROTOCOL, GATEWAY_WS_TICKET_PREFIX, MAX_IMAGE_ATTACH_BYTES, MAX_MEDIA_ATTACH_BYTES,
    MAX_PDF_ATTACH_BYTES, MAX_PROMPT_ATTACHMENTS, MAX_TEXT_ATTACH_BYTES, VALID_HERMES_SURFACES,
};
pub use secret::{RedactedSecret, RedactedTicket, REDACTED_LABEL};
pub use state::{
    make_preview, ClientState, ConnectionState, EphemeralSessionEntry, HermesEvent,
    PendingServerRequest, ServerRequestKind, UnreadCompletion, MAX_REPLAY_CURSORS,
    MESSAGE_PREVIEW_CHARS,
};
