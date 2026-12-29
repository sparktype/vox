pub mod audio_player;
pub mod codex_paths;
pub mod codex_trust;
pub mod configuration;
pub mod daemon_control;
pub mod diagnostics;
pub mod earcon;
pub mod embedded_templates;
pub mod hook_adapter;
pub mod hook_command_runner;
pub mod hook_engine;
pub mod hook_event;
pub mod host_installer;
pub mod host_mcp_status;
pub mod install_chime;
pub mod install_manifest;
pub mod latency_log;
pub mod launch_agent_control;
pub mod macos_dnd;
pub mod macos_mic;
pub mod mcp_install_tool;
pub mod mcp_server;
pub mod mcp_speak_tool;
pub mod mcp_toml_config;
pub mod mode_policy;
pub mod paths;
pub mod permission_relay;
pub mod pronunciation;
pub mod resident_service;
pub mod runtime_init;
pub mod runtime_installer;
pub mod session_mute;
pub mod session_state;
pub mod session_voice_rotation;
pub mod speech_emotion;
pub mod speech_envelope;
pub mod speech_lane;
pub mod speech_queue;
pub mod speech_request;
pub mod tts_backend;
pub mod tts_engine;
pub mod unix_socket;
pub mod voice_catalog;
pub mod vox_command;
pub mod vox_daemon;
pub mod vox_version;

pub use audio_player::{AudioPlayerError, AudioPlaying};
pub use codex_paths::CodexPaths;
pub use configuration::{
    ConfigurationCommandError, ConfigurationCommands, EmotionMode, VoxConfiguration, VoxMode,
};
pub use daemon_control::{Control, DaemonReply, Inbound};
pub use diagnostics::{
    CurrentError, DaemonProcessState, DiagnosticFinding, Diagnostics, StatusSnapshot,
};
pub use earcon::Earcon;
pub use embedded_templates::{EmbeddedHookEntry, EmbeddedHookHandler, EmbeddedTemplates};
pub use hook_adapter::{HookAdapter, HookAdapterError};
pub use hook_command_runner::HookCommandRunner;
pub use hook_engine::{HookEngine, HookResult};
pub use hook_event::{HookEvent, HookEventName, HostSource};
pub use host_installer::{HostInstallResult, HostInstaller, HostInstallerError};
pub use host_mcp_status::{HostMcpProbe, HostMcpState, HostMcpStatus};
pub use install_manifest::{
    AtomicInstallerFile, InstallManifest, InstallManifestError, InstallerDigest, OwnedHook,
    OwnedInstalledFile, OwnedRuntimeFile,
};
pub use launch_agent_control::{
    LaunchAgentControl, LaunchctlError, LaunchctlRunning, ProcessLaunchctlRunner,
};
pub use mcp_install_tool::{
    LiveMcpInstallRunner, McpInstallArguments, McpInstallRunning, McpInstallTool,
};
pub use mcp_server::{
    write_frame, Frame, FrameReader, McpFraming, McpJsonRpc, McpServer, McpWireFormat,
};
pub use mcp_speak_tool::{
    CommandError, McpSpeakArguments, McpSpeakTool, McpToolCallResult, SpeechSink,
};
pub use mcp_toml_config::McpTomlConfig;
pub use mode_policy::{ModePolicy, SpeechSuppression};
pub use paths::{current_executable_url, executable_url_for, VoxPaths, HOMEBREW_EXECUTABLE};
pub use permission_relay::{PendingPermission, PermissionRelay, PermissionRelayError};
pub use resident_service::{
    is_foreign_host_running, ProvisioningFailed, ResidentService, ResidentServiceError,
};
pub use runtime_init::{
    LiveRuntimeCommands, RuntimeCommands, RuntimeInit, RuntimeInitError, RuntimeInitOutcome,
};
pub use runtime_installer::{RuntimeInstaller, RuntimeInstallerError, ServiceStartResult};
pub use session_state::{
    project_label, SessionEntry, SessionStateError, SessionStateStore, SessionStates,
};
pub use session_voice_rotation::{SessionVoiceError, SessionVoiceRotation, SessionVoiceStore};
pub use speech_emotion::{EmotionProsody, SpeechEmotion};
pub use speech_envelope::{EnvelopeError, SpeechEnvelope};
pub use speech_lane::SpeechLane;
pub use speech_queue::{QueueDecision, SpeechQueue};
pub use speech_request::{SpeechPriority, SpeechRequest};
pub use tts_backend::{PcmBuffer, SynthesisOptions, TtsBackend, TtsBackendError};
pub use unix_socket::{
    is_recoverable_accept_error, DirectSpeechCommand, DirectSpeechCommandError, UnixSocketClient,
    UnixSocketError, UnixSocketServer,
};
pub use voice_catalog::{VoiceAssignment, VoiceCatalog};
pub use vox_command::{CliMessages, VoxCommand};
pub use vox_daemon::{ErrorRecorder, SpeechRequestSource, VoxDaemon, VoxDaemonError};
pub use vox_version::VoxVersion;
