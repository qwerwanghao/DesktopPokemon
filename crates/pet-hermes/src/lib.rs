//! Standalone Hermes Agent gateway client, discovery/attach, profile persona/memory
//! access, and reverse local MCP control bridge for DesktopPokemon.

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");
pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME, pet_platform::CRATE_NAME];

pub mod client;
pub mod discover;
pub mod error;
pub mod mcp_bridge;
pub mod persona;
pub mod protocol;
pub mod secret;
pub mod state;

pub use client::{
    CliGatewayConnector, DirectGatewayConnector, GatewayConnector, HermesClient,
    HermesClientConfig, ReconnectPolicy,
};
pub use discover::{
    attach_gateway, attach_gateway_with_options, parse_attach_json, parse_hermes_version,
    parse_service_status_json, probe_hermes, resolve_hermes_binary, validate_gateway_ws_url,
    validate_profile_name, AttachOptions, AttachResult, GatewayEndpointInfo, GatewayServiceStatus,
    HermesProbe,
};
pub use error::{
    HermesError, RpcError, HERMES_ALREADY_EXISTS_CODE, HERMES_NOT_FOUND_CODE,
    JSON_RPC_INTERNAL_ERROR, JSON_RPC_INVALID_PARAMS, JSON_RPC_METHOD_NOT_FOUND,
    JSON_RPC_PARSE_ERROR,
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
    classify_stt_provider, classify_tts_provider, disclosure_from_config_show,
    disclosure_from_full_config, ApprovalChoice, ApprovalJob, ApprovalRequestPayload,
    CanonicalClientIdentity, ClarifyOutcome, ClarifyQuestion, ClarifyRequestPayload,
    ClientCapabilitiesParams, ClientCapabilitiesResult, ClientHelloParams, ConfigGetResult,
    ConfigSection, ConfigShowResult, ConfigureProfileParams, ConfigureProfileResult,
    CreateProfileParams, CreateProfileResult, CreateSessionParams, DeleteSessionResult,
    GatewayReadyPayload, InterruptSessionResult, ListSessionsParams, McpProbeTool,
    McpServersAddResult, McpServersRemoveResult, McpServersTestResult, OpenRequestEntry,
    PersistedTurn, ProfileCapabilityEntry, ProfileDescription, ProfileMcpEntry, ProfileModelPin,
    ProfileRow, ProfileSessionPreview, ProfilesListResult, RawGatewayEvent, RenameSessionResult,
    SecretRequestPayload, ServerRequestResponse, SessionEventsSinceResult, SessionHistory,
    SessionListScope, SessionReplaySnapshot, SessionResumedResult, SessionSnapshot, SessionSummary,
    SubmitPromptParams, SubmitPromptResult, SudoRequestPayload, TranscriptMessage, TurnStatus,
    UsageSnapshot, VoicePrivacyDisclosure, VoiceProviderLocality, VoiceRecordAction,
    VoiceRecordResult, VoiceRecordStatus, VoiceToggleAction, VoiceToggleResult, VoiceTtsResult,
    GATEWAY_WS_PROTOCOL, GATEWAY_WS_TICKET_PREFIX,
};
pub use secret::{RedactedSecret, RedactedTicket, REDACTED_LABEL};
pub use state::{
    make_preview, ClientState, ConnectionState, EphemeralSessionEntry, HermesEvent,
    PendingServerRequest, ServerRequestKind, UnreadCompletion, MAX_REPLAY_CURSORS,
    MESSAGE_PREVIEW_CHARS,
};
