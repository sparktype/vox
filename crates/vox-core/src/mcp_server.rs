// MCP stdio JSON-RPC 서버
use crate::daemon_control::{Control, DaemonReply};
use crate::mcp_speak_tool::{BriefingPhase, McpSpeakTool, McpToolCallResult};
use crate::mode_policy::SpeechSuppression;
use crate::speech_request::SpeechPriority;
use crate::vox_version::VoxVersion;
use serde_json::{json, Value};

const MODERN_VERSION: &str = "2026-07-28";
const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2024-11-05"];
const PROTOCOL_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpTool {
    Speak,
    Install,
    Status,
    Replay,
}

impl McpTool {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "speak" => Some(McpTool::Speak),
            "install" => Some(McpTool::Install),
            "status" => Some(McpTool::Status),
            "replay" => Some(McpTool::Replay),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            McpTool::Speak => "speak",
            McpTool::Install => "install",
            McpTool::Status => "status",
            McpTool::Replay => "replay",
        }
    }
}

/// 순수 JSON-RPC 메소드 디스패치 (FileHandle 없이 테스트 가능).
pub struct McpJsonRpc;

impl McpJsonRpc {
    pub fn handle(
        request: &Value,
        call_tool: impl Fn(&str, &serde_json::Map<String, Value>) -> McpToolCallResult,
    ) -> Option<Value> {
        Self::handle_typed(request, false, false, |tool, args| {
            call_tool(tool.as_str(), args)
        })
    }

    fn handle_typed(
        request: &Value,
        permission_relay: bool,
        require_metadata: bool,
        call_tool: impl Fn(McpTool, &serde_json::Map<String, Value>) -> McpToolCallResult,
    ) -> Option<Value> {
        let Value::Object(request) = request else {
            return Some(Self::error_response(None, -32600, "Invalid Request"));
        };
        let id = request.get("id").cloned();
        let valid_id = id
            .as_ref()
            .filter(|id| id.is_string() || id.is_i64() || id.is_u64());
        let method = request.get("method").and_then(Value::as_str);
        if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || method.is_none()
            || (id.is_some() && valid_id.is_none())
        {
            return Some(Self::error_response(
                valid_id.cloned(),
                -32600,
                "Invalid Request",
            ));
        }
        // 알림(id 없음)은 응답하거나 도구를 실행하지 않는다.
        let id = id?;
        let method = method.unwrap();
        let invalid_params = || {
            Some(Self::error_response(
                Some(id.clone()),
                -32602,
                "Invalid params",
            ))
        };
        let empty = serde_json::Map::new();
        let params = match request.get("params") {
            None => &empty,
            Some(Value::Object(params)) => params,
            _ => return invalid_params(),
        };
        let meta = params.get("_meta").and_then(Value::as_object);
        let declares_version = meta.is_some_and(|meta| meta.contains_key(PROTOCOL_VERSION_KEY));
        let modern = method == "server/discover"
            || declares_version
            || (require_metadata && !matches!(method, "initialize" | "ping"));
        if modern {
            if permission_relay && method == "server/discover" {
                return Some(Self::error_response(
                    Some(id),
                    -32601,
                    "Claude channel relay uses initialize",
                ));
            }
            let Some(meta) = meta else {
                return invalid_params();
            };
            let Some(version) = meta.get(PROTOCOL_VERSION_KEY).and_then(Value::as_str) else {
                return invalid_params();
            };
            if !meta
                .get(CLIENT_CAPABILITIES_KEY)
                .is_some_and(Value::is_object)
            {
                return invalid_params();
            }
            if version != MODERN_VERSION || permission_relay {
                let supported = if permission_relay {
                    LEGACY_VERSIONS.to_vec()
                } else {
                    Self::supported_versions()
                };
                let mut error =
                    Self::error_response(Some(id), -32022, "Unsupported protocol version");
                error["error"]["data"] = json!({"supported": supported, "requested": version});
                return Some(error);
            }
        }

        let mut response = match method {
            "server/discover" => Some(Self::success_response(
                Some(id),
                json!({
                    "supportedVersions": Self::supported_versions(),
                    "capabilities": {"tools": {}},
                }),
            )),
            "initialize" if !modern => {
                let Some(requested) = params.get("protocolVersion").and_then(Value::as_str) else {
                    return invalid_params();
                };
                let protocol_version = if LEGACY_VERSIONS.contains(&requested) {
                    requested
                } else {
                    LEGACY_VERSIONS[0]
                };
                let capabilities = if permission_relay {
                    json!({"tools": {}, "experimental": {"claude/channel": {}, "claude/channel/permission": {}}})
                } else {
                    json!({"tools": {}})
                };
                Some(Self::success_response(
                    Some(id),
                    json!({
                        "protocolVersion": protocol_version,
                        "capabilities": capabilities,
                        "serverInfo": Self::server_info(),
                    }),
                ))
            }
            "tools/list" => Some(Self::success_response(
                Some(id),
                json!({"tools": [Self::speak_tool_definition(), Self::install_tool_definition(),
                                  Self::status_tool_definition(), Self::replay_tool_definition()]}),
            )),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str());
                let Some(tool) = name.and_then(McpTool::from_name) else {
                    return Some(Self::error_response(
                        Some(id),
                        -32602,
                        &format!("Invalid params: unknown tool {}", name.unwrap_or("(nil)")),
                    ));
                };
                let arguments = match params.get("arguments") {
                    None => &empty,
                    Some(Value::Object(arguments)) => arguments,
                    _ => return invalid_params(),
                };
                let tool_result = call_tool(tool, arguments);
                let mut result = json!({
                    "content": [{"type": "text", "text": tool_result.message}],
                    "isError": tool_result.is_error,
                });
                if let Ok(Value::Object(payload)) = serde_json::from_str(&tool_result.message) {
                    result["structuredContent"] = Value::Object(payload);
                }
                Some(Self::success_response(Some(id), result))
            }
            "ping" => Some(Self::success_response(Some(id), json!({}))),
            other => Some(Self::error_response(
                Some(id),
                -32601,
                &format!("Method not found: {other}"),
            )),
        }?;
        if modern && response.get("result").is_some() {
            let result = &mut response["result"];
            result["resultType"] = json!("complete");
            result["_meta"]["io.modelcontextprotocol/serverInfo"] = Self::server_info();
            if matches!(method, "server/discover" | "tools/list") {
                result["ttlMs"] = json!(0);
                result["cacheScope"] = json!("private");
            }
        }
        Some(response)
    }

    fn server_info() -> Value {
        json!({"name": "vox", "version": VoxVersion::CURRENT})
    }

    fn supported_versions() -> Vec<&'static str> {
        std::iter::once(MODERN_VERSION)
            .chain(LEGACY_VERSIONS.iter().copied())
            .collect()
    }

    fn speak_tool_definition() -> Value {
        json!({
            "name": "speak",
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false},
            "description":
                "At the end of each user-visible turn, speak once: two short sentences — what changed, then the one next action. \
        Follow the hook's style and English instructions. Use optional start, progress or resume phases only when prompted. The agent writes the line. After code work, the next action names what the user must verify to keep code ownership. \
        Silence only if nothing new. \
        VoxCPM2 streams 48kHz Korean and English speech seamlessly, supporting voice presets, custom reference audio cloning, 10 emotions, and natural-language tone hints. Pass session to keep the same voice. \
        On Claude Code: mcp__vox__speak; on Grok: vox__speak (search_tool/use_tool). \
        Do not put HTML comments or JSON speech metadata in the assistant message body.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": {"type": "string"},
                    "voice": {
                        "type": "string",
                        "description": "VoxCPM2 presets (announcer, warm_female, bright_female, calm_female, announcer_male, warm_male, crisp_male, deep_male), custom:<name> from ~/.vox/voices/, or legacy aliases (F1–M5, sohee, ryan, af_heart). Omit on the companion lane.",
                    },
                    "speed": {"type": "number", "description": "default 0.93"},
                    "volume": {"type": "number", "description": "default 0.85"},
                    "phase": {
                        "type": "string",
                        "enum": ["start", "progress", "resume", "final"],
                        "default": "final",
                        "description": "Final briefing by default. Use start for the plan, progress for milestones, or resume after compaction. These require session and main priority, without decision intent.",
                    },
                    "priority": {
                        "type": "string",
                        "description": "main (default) or subagent; focus/quiet/night suppress subagent",
                        "enum": ["main", "subagent"],
                    },
                    "lane": {
                        "type": "string",
                        "description": "companion (default briefing) or work (factual report)",
                        "enum": ["companion", "work"],
                    },
                    "emotion": {
                        "type": "string",
                        "description": "vocal affect for companion: neutral (default), warm, focused, concerned, relieved, tired, excited, calm, urgent, curious",
                        "enum": ["neutral", "warm", "focused", "concerned", "relieved", "tired", "excited", "calm", "urgent", "curious"],
                    },
                    "tone": {
                        "type": "string",
                        "description": "Companion lane only. Optional natural-language delivery style (≤ 200 chars), e.g. 'warm and upbeat' or 'calm broadcast tone', applied directly by VoxCPM2.",
                    },
                    "session": {
                        "type": "string",
                        "description": "Use the host session id provided by the Vox hook for the session voice, mute, and replay history.",
                    },
                    "intent": {
                        "type": "string",
                        "description": "decision: the user must decide or approve before work can continue; plays through quiet/night/companion-off (not mute)",
                        "enum": ["decision"],
                    },
                },
                "required": ["text"],
            },
            "outputSchema": {
                "type": "object", "required": ["ok", "status"],
                "properties": {
                    "ok": {"type": "boolean"},
                    "status": {"enum": ["queued", "submitted", "skipped", "failed"]},
                    "reasonCode": {"type": "string"}, "mode": {"type": "string"},
                    "muted": {"type": "boolean"}, "skipped": {"type": "boolean"},
                    "reason": {"type": "string"}, "message": {"type": "string"},
                },
            },
        })
    }

    fn install_tool_definition() -> Value {
        json!({
            "name": "install",
            "annotations": {"readOnlyHint": false, "destructiveHint": true, "openWorldHint": false},
            "description":
                "Install or repair the vox daemon (MCP registration, start-family hooks, skills, LaunchAgent). \
        On Claude Code this may appear as mcp__vox__install; on Grok as vox__install (search_tool / use_tool). \
        Specify only the hosts the user wants to repair. Use status for diagnosis. Follow the returned hostActions and nextStep.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hosts": {
                        "type": "array",
                        "description": "Explicit hosts to install or repair.",
                        "minItems": 1,
                        "items": {"type": "string", "enum": ["codex", "claude", "grok", "gemini"]},
                    },
                    "repair": {
                        "type": "boolean",
                        "description": "Compatibility flag (default true).",
                    },
                },
                "required": ["hosts"],
            },
            "outputSchema": {
                "type": "object", "required": ["ok", "hosts", "hostActions"],
                "properties": {
                    "ok": {"type": "boolean"}, "hosts": {"type": "array", "items": {"type": "string"}},
                    "hostActions": {"type": "object", "additionalProperties": {"type": "string"}},
                    "repair": {"type": "boolean"}, "codexReviewRequired": {"type": "boolean"},
                    "preserved": {"type": "array", "items": {"type": "string"}},
                    "nextStep": {"type": "string"},
                },
            },
        })
    }

    fn status_tool_definition() -> Value {
        json!({
            "name": "status",
            "description": "Check why Vox is quiet without playing audio. Use the session id supplied by the Vox hook to check that session's mute state.",
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "openWorldHint": false},
            "inputSchema": {"type": "object", "properties": {"session": {"type": "string", "minLength": 1}}},
            "outputSchema": {
                "type": "object",
                "required": ["ok", "muted", "mode", "companionEnabled", "daemonRunning", "socketReachable", "runtimeReady"],
                "properties": {
                    "ok": {"type": "boolean"}, "muted": {"type": "boolean"},
                    "sessionMuted": {"type": "boolean"}, "mode": {"type": "string"},
                    "companionEnabled": {"type": "boolean"}, "daemonRunning": {"type": "boolean"},
                    "socketReachable": {"type": "boolean"}, "runtimeReady": {"type": "boolean"},
                    "reason": {"type": "string"}, "lastErrorCode": {"type": "string"},
                    "nextStep": {"type": "string"},
                },
            },
        })
    }

    fn replay_tool_definition() -> Value {
        json!({
            "name": "replay",
            "description": "Replay recent companion briefings from the current conversation only when the user asks. Use the session id supplied by the Vox hook.",
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false},
            "inputSchema": {
                "type": "object", "required": ["session"],
                "properties": {
                    "session": {"type": "string", "minLength": 1},
                    "count": {"type": "integer", "minimum": 1, "maximum": Control::MAXIMUM_REPLAY, "default": 1},
                },
            },
            "outputSchema": {
                "type": "object", "required": ["ok", "status", "queued"],
                "properties": {
                    "ok": {"type": "boolean"}, "status": {"enum": ["queued", "empty", "skipped"]},
                    "queued": {"type": "integer"}, "reasonCode": {"type": "string"},
                },
            },
        })
    }

    fn success_response(id: Option<Value>, result: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id.unwrap_or(Value::Null), "result": result})
    }

    pub fn parse_error_response() -> Value {
        Self::error_response(None, -32700, "Parse error")
    }

    fn error_response(id: Option<Value>, code: i64, message: &str) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "error": {"code": code, "message": message},
        })
    }
}

/// Content-Length 프레이밍 한도 (FrameReader와 공유).
pub struct McpFraming;

impl McpFraming {
    pub const MAX_CONTENT_LENGTH: i64 = 1_000_000;

    pub fn validated_content_length(length: i64) -> Option<i64> {
        if (0..=Self::MAX_CONTENT_LENGTH).contains(&length) {
            Some(length)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpWireFormat {
    ContentLength,
    NewlineDelimited,
}

/// stdio 프레임 하나(Content-Length 헤더가 있는 블록 또는 한 줄 NDJSON).
pub struct Frame {
    pub body: Vec<u8>,
    pub format: McpWireFormat,
}

/// stdin 스트림에서 MCP 프레임을 누적·추출하는 버퍼드 리더.
pub struct FrameReader<R: std::io::Read> {
    reader: R,
    buffer: Vec<u8>,
    discard_until_newline: bool,
}

impl<R: std::io::Read> FrameReader<R> {
    pub fn new(reader: R) -> Self {
        FrameReader {
            reader,
            buffer: Vec::new(),
            discard_until_newline: false,
        }
    }

    pub fn read_frame(&mut self) -> Option<Frame> {
        loop {
            if let Some(frame) = self.try_extract_frame() {
                return Some(frame);
            }
            let mut chunk = [0u8; 4096];
            let n = loop {
                match self.reader.read(&mut chunk) {
                    Ok(n) => break n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return None,
                }
            };
            if n == 0 {
                return self.flush_eof_frame();
            }
            self.buffer.extend_from_slice(&chunk[..n]);
        }
    }

    fn flush_eof_frame(&mut self) -> Option<Frame> {
        if self.discard_until_newline {
            self.buffer.clear();
            self.discard_until_newline = false;
            return None;
        }
        self.skip_leading_whitespace();
        if self.buffer.is_empty() || self.starts_framed_header() {
            self.buffer.clear();
            return None;
        }
        let mut body = std::mem::take(&mut self.buffer);
        while matches!(body.last(), Some(b'\r' | b'\n')) {
            body.pop();
        }
        if body.is_empty() || body.len() > McpFraming::MAX_CONTENT_LENGTH as usize {
            return None;
        }
        Some(Frame {
            body,
            format: McpWireFormat::NewlineDelimited,
        })
    }

    fn try_extract_frame(&mut self) -> Option<Frame> {
        let max_bytes = McpFraming::MAX_CONTENT_LENGTH as usize;
        loop {
            if self.discard_until_newline {
                if let Some(nl) = self.buffer.iter().position(|&b| b == b'\n') {
                    self.buffer.drain(..=nl);
                    self.discard_until_newline = false;
                    continue;
                }
                self.buffer.clear();
                return None;
            }

            self.skip_leading_whitespace();
            if self.buffer.is_empty() {
                return None;
            }

            if !self.starts_framed_header() {
                if let Some(nl) = self.buffer.iter().position(|&b| b == b'\n') {
                    let body_end = if nl > 0 && self.buffer[nl - 1] == b'\r' {
                        nl - 1
                    } else {
                        nl
                    };
                    if body_end > max_bytes {
                        self.buffer.drain(..=nl);
                        continue;
                    }
                    let body = self.buffer[..body_end].to_vec();
                    self.buffer.drain(..=nl);
                    if body.is_empty() {
                        continue;
                    }
                    return Some(Frame {
                        body,
                        format: McpWireFormat::NewlineDelimited,
                    });
                }
                if self.buffer.len() > max_bytes {
                    self.buffer.clear();
                    self.discard_until_newline = true;
                }
                return None;
            }

            let Some(header_end) = Self::index_of_header_terminator(&self.buffer) else {
                if self.buffer.len() > max_bytes {
                    self.buffer.clear();
                }
                return None;
            };
            let body_start = header_end + 4;
            if header_end > max_bytes {
                self.buffer.drain(..body_start);
                continue;
            }
            let Some(length) = Self::content_length_from(&self.buffer[..header_end]) else {
                // 잘못된 헤더 구분자까지만 버리고 뒤따르는 유효한 바이트는 보존한다.
                self.buffer.drain(..body_start);
                continue;
            };
            let length = length as usize;
            if self.buffer.len() < body_start + length {
                return None;
            }
            let body = self.buffer[body_start..body_start + length].to_vec();
            self.buffer.drain(..body_start + length);
            return Some(Frame {
                body,
                format: McpWireFormat::ContentLength,
            });
        }
    }

    fn skip_leading_whitespace(&mut self) {
        let mut i = 0;
        while i < self.buffer.len() {
            match self.buffer[i] {
                0x20 | 0x09 | 0x0A | 0x0D => i += 1,
                _ => break,
            }
        }
        if i > 0 {
            self.buffer.drain(..i);
        }
    }

    fn index_of_header_terminator(data: &[u8]) -> Option<usize> {
        let pattern = [0x0D, 0x0A, 0x0D, 0x0A];
        data.windows(4).position(|window| window == pattern)
    }

    fn starts_framed_header(&self) -> bool {
        [b"Content-Length:".as_slice(), b"Content-Type:"]
            .iter()
            .any(|prefix| {
                let len = self.buffer.len().min(prefix.len());
                self.buffer[..len].eq_ignore_ascii_case(&prefix[..len])
            })
    }

    fn content_length_from(header_data: &[u8]) -> Option<i64> {
        let header = std::str::from_utf8(header_data).ok()?;
        for line in header.lines() {
            let trimmed = line.trim();
            let Some(colon) = trimmed.find(':') else {
                continue;
            };
            let name = trimmed[..colon].trim().to_lowercase();
            if name != "content-length" {
                continue;
            }
            let value = trimmed[colon + 1..].trim();
            let raw: i64 = value.parse().ok()?;
            return McpFraming::validated_content_length(raw);
        }
        None
    }
}

pub fn write_frame<W: std::io::Write>(output: &mut W, value: &Value, format: McpWireFormat) {
    let Ok(mut data) = serde_json::to_vec(value) else {
        return;
    };
    // 한 번에 쓴다 — 권한 중계 스레드도 같은 stdout에 프레임을 쓰므로 섞이면 안 된다.
    match format {
        McpWireFormat::ContentLength => {
            let mut frame = format!("Content-Length: {}\r\n\r\n", data.len()).into_bytes();
            frame.append(&mut data);
            let _ = output.write_all(&frame);
        }
        McpWireFormat::NewlineDelimited => {
            data.push(b'\n');
            let _ = output.write_all(&data);
        }
    }
    let _ = output.flush();
}

struct McpConnection {
    legacy_initialized: bool,
    permission_relay: bool,
}

/// 호스트가 spawn하는 stdio MCP 서버.
pub struct McpServer<
    Sink: crate::mcp_speak_tool::SpeechSink,
    Runner: crate::mcp_install_tool::McpInstallRunning,
> {
    home: std::path::PathBuf,
    sink: Sink,
    diagnostics: crate::diagnostics::Diagnostics<'static>,
    install_runner: Runner,
}

impl<Sink, Runner> McpServer<Sink, Runner>
where
    Sink: crate::mcp_speak_tool::SpeechSink,
    Runner: crate::mcp_install_tool::McpInstallRunning,
{
    pub fn new(home: std::path::PathBuf, sink: Sink, install_runner: Runner) -> Self {
        let diagnostics = crate::diagnostics::Diagnostics::new(&home);
        McpServer {
            home,
            sink,
            diagnostics,
            install_runner,
        }
    }

    /// 훅이 전달한 세션 id로 도우미 음성을 고정한다.
    fn companion_voice(
        arguments: &crate::mcp_speak_tool::McpSpeakArguments,
        configuration: &crate::configuration::VoxConfiguration,
        paths: &crate::paths::VoxPaths,
    ) -> Option<String> {
        if !matches!(arguments.lane, crate::speech_lane::SpeechLane::Companion) {
            return None;
        }
        if let Some(voice) = configuration.fixed_companion_voice() {
            return Some(voice);
        }
        let key = arguments.session.as_deref()?;
        let store =
            crate::session_voice_rotation::SessionVoiceStore::new(paths.session_voices_url.clone());
        store.claim(key).ok()
    }

    fn prepend_session_label(text: &str, label: &str) -> String {
        let clean: String = label.chars().filter(|c| !c.is_control()).collect();
        let clean = clean.trim();
        if clean.is_empty() {
            return text.to_string();
        }
        let combined = format!("{clean}. {text}");
        if combined.chars().count() <= 800 {
            combined
        } else {
            combined.chars().take(800).collect()
        }
    }

    fn call_tool(
        &self,
        tool: McpTool,
        arguments: &serde_json::Map<String, Value>,
    ) -> McpToolCallResult {
        match tool {
            McpTool::Speak => match McpSpeakTool::parse_arguments(arguments) {
                Ok(mut parsed) => {
                    // 프로젝트 레이블을 붙이기 전에 원본 텍스트를 먼저 검증한다(빈 텍스트 통과·800자 초과 거부 방지).
                    if crate::speech_envelope::SpeechEnvelope::validate_text(&parsed.text).is_err()
                    {
                        return McpToolCallResult {
                            is_error: true,
                            message: "잘못된 speak 인자입니다.".to_string(),
                        };
                    }
                    let paths = crate::paths::VoxPaths::for_home(&self.home);
                    let (effective, restriction) =
                        crate::configuration::VoxConfiguration::load_effective_detail(
                            &paths.config_url,
                            &self.home,
                        );
                    let session_state = parsed.session.as_ref().map(|session| {
                        let store = crate::session_state::SessionStateStore::new(
                            paths.session_state_url.clone(),
                        );
                        let state = store.load();
                        (store, session, crate::session_state::now_seconds(), state)
                    });
                    if let Some((_, session, now, state)) = &session_state {
                        if effective.session_label {
                            if let Some(label) = state.label_for(session, *now) {
                                parsed.text = Self::prepend_session_label(&parsed.text, &label);
                            }
                        }
                    }
                    let companion_voice = Self::companion_voice(&parsed, &effective, &paths);
                    let admit = || {
                        use crate::configuration::VoxMode;
                        if parsed.phase == BriefingPhase::Final {
                            return true;
                        }
                        let Some((store, session, now, _)) = &session_state else {
                            return false;
                        };
                        if effective.muted
                            || effective.muted_sessions.contains(session)
                            || !matches!(effective.mode, VoxMode::Normal | VoxMode::Verbose)
                            || (parsed.lane == crate::speech_lane::SpeechLane::Companion
                                && !effective.companion_enabled)
                        {
                            return false;
                        }
                        store
                            .update(*now, |states| {
                                if !matches!(states.peek_turn(session, *now), Some((_, false))) {
                                    return false;
                                }
                                match parsed.phase {
                                    BriefingPhase::Start => {
                                        effective.briefing_start && states.allow_opening(session)
                                    }
                                    BriefingPhase::Resume => {
                                        effective.briefing_resume && states.allow_opening(session)
                                    }
                                    BriefingPhase::Progress => states.allow_progress(
                                        session,
                                        *now,
                                        effective.progress_interval_seconds,
                                    ),
                                    BriefingPhase::Final => unreachable!(),
                                }
                            })
                            .unwrap_or(false)
                    };
                    let result = McpSpeakTool::execute_if(
                        &parsed,
                        &self.sink,
                        &self.diagnostics,
                        companion_voice.as_deref(),
                        admit,
                    );
                    let reply = match result {
                        Ok(reply) => reply,
                        Err(error) => return error,
                    };
                    let mut fields = McpSpeakTool::receipt_fields(reply);
                    fields["mode"] = json!(effective.mode.as_str());
                    if let Some(restriction) = restriction {
                        fields["reason"] = json!(restriction.sentence());
                    }
                    let session_muted = parsed
                        .session
                        .as_ref()
                        .is_some_and(|session| effective.muted_sessions.contains(session));
                    if effective.muted
                        || session_muted
                        || matches!(
                            reply,
                            Some(DaemonReply::Suppressed(
                                SpeechSuppression::Muted | SpeechSuppression::SessionMuted
                            ))
                        )
                    {
                        fields["muted"] = json!(true);
                    }
                    if let (
                        Some(DaemonReply::Queued),
                        BriefingPhase::Final,
                        SpeechPriority::Main,
                        Some((store, session, now, state)),
                    ) = (reply, parsed.phase, parsed.priority, &session_state)
                    {
                        let active_turn = state.active_turn(session);
                        let _ = store.update(*now, |states| {
                            if active_turn.is_some() && states.active_turn(session) == active_turn {
                                states.mark_spoken(session);
                            }
                        });
                    }
                    McpToolCallResult::success(fields)
                }
                Err(error) => McpToolCallResult {
                    is_error: true,
                    message: format!("{error:?}"),
                },
            },
            McpTool::Install => {
                if !arguments.get("hosts").is_some_and(Value::is_array) {
                    return McpToolCallResult::error("복구할 호스트를 hosts 배열에 지정해 주세요.");
                }
                let mut result =
                    match crate::mcp_install_tool::McpInstallTool::parse_arguments_for_home(
                        arguments, &self.home,
                    ) {
                        Ok(parsed) => crate::mcp_install_tool::McpInstallTool::execute(
                            &parsed,
                            &self.install_runner,
                            &self.diagnostics,
                        ),
                        Err(error) => McpToolCallResult {
                            is_error: true,
                            message: format!("{error:?}"),
                        },
                    };
                if !result.is_error {
                    if let Some(next) =
                        crate::install_chime::InstallChime::play_or_next_step(&self.home)
                    {
                        result.message = crate::mcp_install_tool::McpInstallTool::with_next_step(
                            &result.message,
                            next,
                        );
                    }
                }
                result
            }
            McpTool::Status => self.status(arguments),
            McpTool::Replay => self.replay(arguments),
        }
    }

    fn status(&self, arguments: &serde_json::Map<String, Value>) -> McpToolCallResult {
        let session = match McpSpeakTool::optional_session(arguments.get("session")) {
            Ok(session) => session,
            Err(_) => return McpToolCallResult::error("올바른 세션 ID를 지정해 주세요."),
        };
        let paths = crate::paths::VoxPaths::for_home(&self.home);
        let snapshot = self.diagnostics.status();
        let (effective, restriction) =
            crate::configuration::VoxConfiguration::load_effective_detail(
                &paths.config_url,
                &self.home,
            );
        let session_muted = session
            .as_ref()
            .is_some_and(|id| effective.muted_sessions.contains(id));
        let mut fields = json!({
            "ok": true, "muted": effective.muted, "mode": effective.mode.as_str(),
            "companionEnabled": effective.companion_enabled,
            "daemonRunning": snapshot.process == crate::diagnostics::DaemonProcessState::Running,
            "socketReachable": snapshot.socket_reachable, "runtimeReady": snapshot.runtime_healthy,
        });
        if session.is_some() {
            fields["sessionMuted"] = json!(session_muted);
        }
        if let Some(restriction) = restriction {
            fields["reason"] = json!(restriction.sentence());
        }
        if let Some(error) = self.diagnostics.current_error() {
            fields["lastErrorCode"] = json!(format!("{}/{}", error.component, error.code));
        }
        if let Some(next_step) = if effective.muted {
            Some("vox ui".to_owned())
        } else if session_muted {
            Some("vox session on".to_owned())
        } else if !snapshot.runtime_healthy {
            Some("vox init".to_owned())
        } else if snapshot.socket_present && !snapshot.socket_reachable {
            Some("vox restart".to_owned())
        } else if !snapshot.socket_reachable {
            let recovery = crate::diagnostics::Diagnostics::operational_recovery(&snapshot);
            Some(if recovery == "vox install --repair" {
                "vox doctor".to_owned()
            } else {
                recovery
            })
        } else if !effective.companion_enabled {
            Some("vox ui".to_owned())
        } else {
            None
        } {
            fields["nextStep"] = json!(next_step);
        }
        McpToolCallResult::success(fields)
    }

    fn replay(&self, arguments: &serde_json::Map<String, Value>) -> McpToolCallResult {
        let Ok(Some(session)) = McpSpeakTool::optional_session(arguments.get("session")) else {
            return McpToolCallResult::error("다시 들을 대화의 세션 ID를 지정해 주세요.");
        };
        let count = match arguments.get("count") {
            None => 1,
            Some(value) => match value.as_u64() {
                Some(count) if (1..=u64::from(Control::MAXIMUM_REPLAY)).contains(&count) => {
                    count as u8
                }
                _ => {
                    return McpToolCallResult::error(
                        "다시 들을 브리핑 개수는 1~10으로 지정해 주세요.",
                    )
                }
            },
        };
        let result = match self.sink.replay(&session, count) {
            Ok(DaemonReply::Replayed(count)) => {
                json!({"ok": true, "status": if count == 0 { "empty" } else { "queued" }, "queued": count})
            }
            Ok(DaemonReply::Suppressed(reason)) => {
                json!({"ok": true, "status": "skipped", "queued": 0, "reasonCode": reason})
            }
            _ => {
                return McpToolCallResult::error(
                    "다시 듣기를 데몬에 전달하지 못했습니다. vox status로 확인해 주세요.",
                )
            }
        };
        McpToolCallResult::success(result)
    }
    pub const PERMISSION_REQUEST: &'static str = "notifications/claude/channel/permission_request";

    pub fn permission_relay_enabled(&self) -> bool {
        crate::configuration::VoxConfiguration::load(
            &crate::paths::VoxPaths::for_home(&self.home).config_url,
        )
        .permission_relay
    }

    fn connection(&self) -> McpConnection {
        McpConnection {
            legacy_initialized: false,
            permission_relay: self.permission_relay_enabled(),
        }
    }

    fn process_frame(&self, frame: &Frame, connection: &mut McpConnection) -> Option<Value> {
        let Ok(request) = serde_json::from_slice::<Value>(&frame.body) else {
            return Some(McpJsonRpc::parse_error_response());
        };
        let method = request.get("method").and_then(|v| v.as_str());
        if method == Some(Self::PERMISSION_REQUEST)
            && connection.legacy_initialized
            && connection.permission_relay
            && self.permission_relay_enabled()
            && request["jsonrpc"] == "2.0"
            && request.get("id").is_none()
            && request["params"].is_object()
        {
            let relay = crate::permission_relay::PermissionRelay::new(
                crate::paths::VoxPaths::for_home(&self.home).permissions_directory,
            );
            let params = request.get("params").cloned().unwrap_or_default();
            if let Err(error) = relay.record(
                &params,
                std::process::id(),
                crate::session_state::now_seconds(),
            ) {
                let _ = self.diagnostics.record_error(
                    "mcp",
                    "permission_relay_failed",
                    &format!("{error:?}"),
                );
            }
            return None;
        }
        let response = McpJsonRpc::handle_typed(
            &request,
            connection.permission_relay,
            !connection.legacy_initialized,
            |tool, args| self.call_tool(tool, args),
        )?;
        if method == Some("initialize") && response.get("result").is_some() {
            connection.legacy_initialized = true;
        }
        Some(response)
    }

    pub fn run<R: std::io::Read, W: std::io::Write>(&self, input: R, mut output: W) {
        let mut reader = FrameReader::new(input);
        let mut connection = self.connection();
        while let Some(frame) = reader.read_frame() {
            if let Some(response) = self.process_frame(&frame, &mut connection) {
                write_frame(&mut output, &response, frame.format);
            }
        }
    }

    /// 권한 중계 판정 폴링 스레드와 stdout·와이어 포맷을 동기화해 실행한다.
    pub fn run_with_permission_relay<R: std::io::Read, W: std::io::Write + Send + 'static>(
        &self,
        input: R,
        output: W,
    ) {
        self.run_with_permission_relay_interval(
            input,
            output,
            std::time::Duration::from_millis(300),
        );
    }

    fn run_with_permission_relay_interval<R: std::io::Read, W: std::io::Write + Send + 'static>(
        &self,
        input: R,
        output: W,
        poll_interval: std::time::Duration,
    ) {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Condvar, Mutex,
        };

        let shared_output = Arc::new(Mutex::new(output));
        let active_format = Arc::new(Mutex::new(McpWireFormat::NewlineDelimited));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let mut connection = self.connection();
        let permission_relay = connection.permission_relay;

        let poll_home = self.home.clone();
        let poll_output = Arc::clone(&shared_output);
        let poll_format = Arc::clone(&active_format);
        let poll_stop_flag = Arc::clone(&stop_flag);
        let poll_stop_signal = Arc::clone(&stop_signal);

        let poller = std::thread::spawn(move || {
            let paths = crate::paths::VoxPaths::for_home(&poll_home);
            let relay = crate::permission_relay::PermissionRelay::new(paths.permissions_directory);
            let pid = std::process::id();
            while !poll_stop_flag.load(Ordering::Acquire) {
                if permission_relay
                    && crate::configuration::VoxConfiguration::load(&paths.config_url)
                        .permission_relay
                {
                    for (request_id, behavior) in
                        relay.take_verdicts(pid, crate::session_state::now_seconds())
                    {
                        let notification =
                            crate::permission_relay::PermissionRelay::verdict_notification(
                                &request_id,
                                behavior,
                            );
                        let format = *poll_format.lock().unwrap_or_else(|e| e.into_inner());
                        let mut out = poll_output.lock().unwrap_or_else(|e| e.into_inner());
                        write_frame(&mut *out, &notification, format);
                    }
                }
                let (lock, cvar) = &*poll_stop_signal;
                let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                if *guard || poll_stop_flag.load(Ordering::Acquire) {
                    break;
                }
                let (guard, _) = cvar
                    .wait_timeout(guard, poll_interval)
                    .unwrap_or_else(|e| e.into_inner());
                if *guard {
                    break;
                }
            }
        });

        let mut reader = FrameReader::new(input);
        while let Some(frame) = reader.read_frame() {
            *active_format.lock().unwrap_or_else(|e| e.into_inner()) = frame.format;
            if let Some(response) = self.process_frame(&frame, &mut connection) {
                let mut out = shared_output.lock().unwrap_or_else(|e| e.into_inner());
                write_frame(&mut *out, &response, frame.format);
            }
        }

        stop_flag.store(true, Ordering::Release);
        {
            let (lock, cvar) = &*stop_signal;
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            cvar.notify_all();
        }
        let _ = poller.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_discovery_and_version_errors_are_stateless() {
        let handle = |method, version| {
            McpJsonRpc::handle(
                &json!({
                    "jsonrpc": "2.0", "id": 1, "method": method,
                    "params": {"_meta": {
                        "io.modelcontextprotocol/protocolVersion": version,
                        "io.modelcontextprotocol/clientCapabilities": {},
                    }},
                }),
                |_, _| panic!("unexpected tool call"),
            )
            .unwrap()
        };
        let discover = handle("server/discover", "2026-07-28");
        assert_eq!(discover["result"]["resultType"], "complete");
        assert_eq!(discover["result"]["supportedVersions"][0], "2026-07-28");
        assert_eq!(discover["result"]["ttlMs"], 0);
        let tools = handle("tools/list", "2026-07-28");
        assert_eq!(tools["result"]["cacheScope"], "private");
        assert_eq!(tools["result"]["ttlMs"], 0);
        assert_eq!(
            handle("ping", "2026-07-28")["result"]["resultType"],
            "complete"
        );
        assert_eq!(handle("tools/list", "2099-01-01")["error"]["code"], -32022);
    }

    #[test]
    fn invalid_install_envelope_never_reaches_runner() {
        for request in [
            json!({"jsonrpc":"1.0", "id":1, "method":"tools/call", "params":{"name":"install"}}),
            json!({"jsonrpc":"2.0", "id":null, "method":"tools/call", "params":{"name":"install"}}),
            json!({"jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{"name":"install", "arguments":[]}}),
        ] {
            let response = McpJsonRpc::handle(&request, |_, _| panic!("invalid install ran"));
            assert!(response.unwrap().get("error").is_some());
        }
    }

    #[test]
    fn modern_requests_without_metadata_cannot_run_tools() {
        let home = tempfile::tempdir().unwrap();
        let server = McpServer::new(
            home.path().into(),
            RecordingSink(Default::default()),
            NoopInstallRunner,
        );
        let input = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"speak","arguments":{"text":"ignored"}}}"#;
        let mut out = Vec::new();
        server.run(input.as_slice(), &mut out);
        assert_eq!(
            serde_json::from_slice::<Value>(&out).unwrap()["error"]["code"],
            -32602
        );
        assert!(server.sink.0.borrow().is_empty());
    }

    #[test]
    fn legacy_initialization_never_echoes_an_unsupported_version() {
        let response = McpJsonRpc::handle(
            &json!({
                "jsonrpc":"2.0", "id":1, "method":"initialize",
                "params":{"protocolVersion":"2099-01-01", "capabilities":{},
                          "clientInfo":{"name":"test", "version":"1"}},
            }),
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(response["result"]["protocolVersion"], "2025-11-25");
    }

    #[test]
    fn status_can_report_mute_without_calling_the_speech_sink() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::VoxPaths::for_home(home.path());
        std::fs::create_dir_all(paths.config_url.parent().unwrap()).unwrap();
        std::fs::write(paths.config_url, r#"{"muted":true}"#).unwrap();
        let server = McpServer::new(
            home.path().into(),
            RecordingSink(Default::default()),
            NoopInstallRunner,
        );
        let frame = Frame { body: br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"status","_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}"#.to_vec(), format: McpWireFormat::NewlineDelimited };
        let response = server
            .process_frame(&frame, &mut server.connection())
            .unwrap();
        assert_eq!(response["result"]["structuredContent"]["muted"], true);
        assert_eq!(
            response["result"]["structuredContent"]["socketReachable"],
            false
        );
        assert_eq!(
            response["result"]["structuredContent"]["nextStep"],
            "vox ui"
        );
        assert!(server.sink.0.borrow().is_empty());
    }

    #[test]
    fn only_a_daemon_queue_receipt_counts_as_a_spoken_briefing() {
        struct ReplySink(DaemonReply);
        impl crate::mcp_speak_tool::SpeechSink for ReplySink {
            type Error = ();
            fn submit(&self, _: crate::SpeechRequest) -> Result<DaemonReply, ()> {
                Ok(self.0)
            }
        }
        let home = tempfile::tempdir().unwrap();
        let store = state_store(home.path());
        let now = crate::session_state::now_seconds();
        for (receipt, status, expected) in [
            (DaemonReply::Received, "submitted", false),
            (DaemonReply::QueueFull, "skipped", false),
            (
                DaemonReply::Suppressed(SpeechSuppression::CompanionDisabled),
                "skipped",
                false,
            ),
            (DaemonReply::Queued, "queued", true),
        ] {
            store
                .update(now, |states| states.begin_turn("s", now))
                .unwrap();
            let server = McpServer::new(home.path().into(), ReplySink(receipt), NoopInstallRunner);
            let result = server.call_tool(McpTool::Speak, &speak_args(Some("s"), "main"));
            assert_eq!(
                serde_json::from_str::<Value>(&result.message).unwrap()["status"],
                status
            );
            assert_eq!(store.load().sessions["s"].spoken, expected);
        }
    }

    #[test]
    fn queue_receipt_does_not_mark_a_new_turn_in_the_same_second() {
        struct NextTurnSink {
            state: crate::SessionStateStore,
            now: u64,
        }
        impl crate::SpeechSink for NextTurnSink {
            type Error = ();
            fn submit(&self, _: crate::SpeechRequest) -> Result<DaemonReply, ()> {
                self.state
                    .update(self.now, |states| states.begin_turn("s", self.now))
                    .unwrap();
                Ok(DaemonReply::Queued)
            }
        }
        let home = tempfile::tempdir().unwrap();
        let state = state_store(home.path());
        let now = crate::session_state::now_seconds();
        state
            .update(now, |states| states.begin_turn("s", now))
            .unwrap();
        let server = McpServer::new(
            home.path().into(),
            NextTurnSink { state, now },
            NoopInstallRunner,
        );
        assert!(
            !server
                .call_tool(McpTool::Speak, &speak_args(Some("s"), "main"))
                .is_error
        );
        assert!(!server.sink.state.load().sessions["s"].spoken);
    }

    #[test]
    fn install_returns_actions_only_for_explicit_hosts() {
        let home = tempfile::tempdir().unwrap();
        let server = McpServer::new(home.path().into(), NoopSink, NoopInstallRunner);
        let no_target = server.call_tool(McpTool::Install, &serde_json::Map::new());
        assert!(no_target.is_error);
        let args = json!({"hosts": ["claude"]});
        let result = server.call_tool(McpTool::Install, args.as_object().unwrap());
        let reply: Value = serde_json::from_str(&result.message).unwrap();
        assert_eq!(reply["hosts"], json!(["claude"]));
        assert_eq!(reply["hostActions"], json!({"claude": "restart"}));
    }

    #[test]
    fn initialize_returns_server_info() {
        let req = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}},
        });
        let res = McpJsonRpc::handle(&req, |_, _| McpToolCallResult {
            is_error: true,
            message: "no".to_string(),
        })
        .unwrap();
        assert!(res["result"]["protocolVersion"].is_string());
        assert_eq!(res["result"]["serverInfo"]["name"], "vox");
    }

    #[test]
    fn tools_list_contains_speak_and_install() {
        let req = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}});
        let res = McpJsonRpc::handle(&req, |_, _| McpToolCallResult {
            is_error: false,
            message: String::new(),
        })
        .unwrap();
        let tools = res["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "speak"));
        assert!(tools.iter().any(|t| t["name"] == "install"));
        let description = tools.iter().find(|t| t["name"] == "speak").unwrap()["description"]
            .as_str()
            .unwrap();
        assert!(description.contains("what changed"));
        assert!(description.contains("next action"));
        assert!(description.contains("ownership"));
        assert!(description.contains("VoxCPM2") && description.contains("48kHz"));
        assert!(!description.contains("Supertonic") && !description.contains("Kokoro"));
        assert!(!description.to_lowercase().contains("vox summarizes"));
    }

    #[test]
    fn tools_call_install_invokes_handler() {
        let req = json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "install", "arguments": {"hosts": ["claude"], "repair": true}},
        });
        let seen = std::cell::RefCell::new(String::new());
        let res = McpJsonRpc::handle(&req, |name, args| {
            *seen.borrow_mut() = name.to_string();
            assert_eq!(args.get("hosts").unwrap(), &json!(["claude"]));
            McpToolCallResult {
                is_error: false,
                message: "{\"ok\":true}".to_string(),
            }
        })
        .unwrap();
        assert_eq!(*seen.borrow(), "install");
        assert_eq!(res["result"]["isError"], false);
    }

    #[test]
    fn tools_call_speak_invokes_handler() {
        let req = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "speak", "arguments": {"text": "hi", "voice": "F1", "speed": 1.0, "volume": 0.5}},
        });
        let seen = std::cell::RefCell::new(None);
        let res = McpJsonRpc::handle(&req, |_, args| {
            *seen.borrow_mut() = args
                .get("text")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            McpToolCallResult {
                is_error: false,
                message: "{\"ok\":true}".to_string(),
            }
        })
        .unwrap();
        assert_eq!(seen.borrow().as_deref(), Some("hi"));
        assert_eq!(res["result"]["isError"], false);
    }

    #[test]
    fn notifications_return_nil_response() {
        let req = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let res = McpJsonRpc::handle(&req, |_, _| McpToolCallResult {
            is_error: false,
            message: String::new(),
        });
        assert!(res.is_none());
    }

    #[test]
    fn parse_error_response_uses_code_32700_and_null_id() {
        let res = McpJsonRpc::parse_error_response();
        assert_eq!(res["jsonrpc"], "2.0");
        assert!(res["id"].is_null());
        assert_eq!(res["error"]["code"], -32700);
        assert_eq!(res["error"]["message"], "Parse error");
    }

    #[test]
    fn content_length_rejects_negative_and_absurd_large() {
        assert_eq!(McpFraming::validated_content_length(0), Some(0));
        assert_eq!(McpFraming::validated_content_length(42), Some(42));
        assert_eq!(
            McpFraming::validated_content_length(McpFraming::MAX_CONTENT_LENGTH),
            Some(McpFraming::MAX_CONTENT_LENGTH)
        );
        assert_eq!(McpFraming::validated_content_length(-1), None);
        assert_eq!(
            McpFraming::validated_content_length(McpFraming::MAX_CONTENT_LENGTH + 1),
            None
        );
    }

    #[test]
    fn frame_reader_extracts_content_length_frame() {
        let body = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let mut input = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        input.extend_from_slice(body);
        let mut reader = FrameReader::new(std::io::Cursor::new(input));
        let frame = reader.read_frame().unwrap();
        assert_eq!(frame.format, McpWireFormat::ContentLength);
        assert_eq!(frame.body, body);
    }

    #[test]
    fn frame_reader_extracts_newline_delimited_frame() {
        let mut input = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#.to_vec();
        input.push(b'\n');
        let mut reader = FrameReader::new(std::io::Cursor::new(input));
        let frame = reader.read_frame().unwrap();
        assert_eq!(frame.format, McpWireFormat::NewlineDelimited);
        assert_eq!(frame.body, br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
    }

    struct NoopSink;
    impl crate::mcp_speak_tool::SpeechSink for NoopSink {
        type Error = ();
        fn submit(
            &self,
            _request: crate::speech_request::SpeechRequest,
        ) -> Result<DaemonReply, ()> {
            Ok(DaemonReply::Queued)
        }
    }

    struct NoopInstallRunner;
    impl crate::mcp_install_tool::McpInstallRunning for NoopInstallRunner {
        type Error = ();
        fn install(
            &self,
            _hosts: &std::collections::HashSet<crate::hook_event::HostSource>,
            _repair: bool,
        ) -> Result<crate::host_installer::HostInstallResult, ()> {
            Ok(crate::host_installer::HostInstallResult {
                codex_review_required: false,
                preserved_modified_files: Vec::new(),
            })
        }
    }

    fn temporary_home() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!("vox-mcp-{nanos}-{counter}"));
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    fn initialize_body(id: i64) -> Vec<u8> {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"initialize","params":{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"t","version":"0"}}}}}}"#
        )
        .into_bytes()
    }

    fn content_length_frame(body: &[u8]) -> Vec<u8> {
        let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        frame.extend_from_slice(body);
        frame
    }

    #[test]
    fn initialize_responds_with_content_length_framing() {
        let home = temporary_home();
        let server = McpServer::new(home.clone(), NoopSink, NoopInstallRunner);
        let request = content_length_frame(&initialize_body(1));
        let mut output = Vec::new();
        server.run(std::io::Cursor::new(request), &mut output);

        let header_end = output
            .windows(4)
            .position(|w| w == [0x0D, 0x0A, 0x0D, 0x0A])
            .unwrap();
        let body = &output[header_end + 4..];
        let response: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(response["id"], 1);
        assert_eq!(response["result"]["serverInfo"]["name"], "vox");

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn permission_relay_is_declared_and_records_requests_only_when_enabled() {
        let home = temporary_home();
        let paths = crate::paths::VoxPaths::for_home(&home);
        let relay =
            crate::permission_relay::PermissionRelay::new(paths.permissions_directory.clone());
        let mut input = initialize_body(0);
        input.push(b'\n');
        input.extend_from_slice(br#"{"jsonrpc":"2.0","method":"notifications/claude/channel/permission_request","params":{"request_id":"abcde","tool_name":"Bash","description":"Run tests","input_preview":"cargo test"}}"#);
        input.push(b'\n');
        let run = || {
            let mut output = Vec::new();
            McpServer::new(home.clone(), NoopSink, NoopInstallRunner)
                .run(std::io::Cursor::new(input.clone()), &mut output);
            let nl = output.iter().position(|&b| b == b'\n').unwrap();
            assert_eq!(output.len(), nl + 1, "알림에는 응답하지 않는다");
            serde_json::from_slice::<Value>(&output[..nl]).unwrap()
        };

        let off = run();
        assert!(off["result"]["capabilities"].get("experimental").is_none());
        assert!(relay
            .pending(crate::session_state::now_seconds())
            .is_empty());

        crate::configuration::VoxConfiguration {
            permission_relay: true,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        let on = run();
        let experimental = &on["result"]["capabilities"]["experimental"];
        assert!(
            experimental["claude/channel"].is_object()
                && experimental["claude/channel/permission"].is_object()
        );
        let pending = relay.pending(crate::session_state::now_seconds());
        assert_eq!(pending.len(), 1);
        assert_eq!(
            (pending[0].tool_name.as_str(), pending[0].owner_pid),
            ("Bash", std::process::id())
        );

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn initialize_responds_to_newline_delimited_json() {
        let home = temporary_home();
        let server = McpServer::new(home.clone(), NoopSink, NoopInstallRunner);
        let mut request = initialize_body(0);
        request.push(b'\n');
        let mut output = Vec::new();
        server.run(std::io::Cursor::new(request), &mut output);

        assert!(!output.starts_with(b"Content-Length:"));
        let nl = output.iter().position(|&b| b == b'\n').unwrap();
        let response: Value = serde_json::from_slice(&output[..nl]).unwrap();
        assert_eq!(response["id"], 0);
        assert_eq!(response["result"]["serverInfo"]["name"], "vox");

        std::fs::remove_dir_all(&home).ok();
    }

    struct RecordingSink(std::cell::RefCell<Vec<crate::speech_request::SpeechRequest>>);
    impl crate::mcp_speak_tool::SpeechSink for RecordingSink {
        type Error = ();
        fn submit(&self, request: crate::speech_request::SpeechRequest) -> Result<DaemonReply, ()> {
            self.0.borrow_mut().push(request);
            Ok(DaemonReply::Queued)
        }
    }

    fn speak_args(session: Option<&str>, priority: &str) -> serde_json::Map<String, Value> {
        let mut args = json!({"text": "hi", "voice": "F1", "speed": 1.0, "volume": 0.5, "lane": "work", "priority": priority});
        if let Some(session) = session {
            args["session"] = json!(session);
        }
        args.as_object().unwrap().clone()
    }

    fn state_store(home: &std::path::Path) -> crate::session_state::SessionStateStore {
        crate::session_state::SessionStateStore::new(
            crate::paths::VoxPaths::for_home(home).session_state_url,
        )
    }

    #[test]
    fn briefing_phases_validate_gate_and_preserve_the_final_briefing() {
        use crate::configuration::{VoxConfiguration, VoxMode};
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::VoxPaths::for_home(home.path());
        let store = state_store(home.path());
        let now = crate::session_state::now_seconds();
        let begin = || store.update(now, |s| s.begin_turn("s", now)).unwrap();
        let server = McpServer::new(
            home.path().to_owned(),
            RecordingSink(Default::default()),
            NoopInstallRunner,
        );
        let call = |args: Value| server.call_tool(McpTool::Speak, args.as_object().unwrap());
        for args in [
            json!({"text":"x","phase":"progress"}),
            json!({"text":"x","phase":"bad","session":"s"}),
            json!({"text":"x","phase":"start","session":"s","priority":"subagent"}),
            json!({"text":"x","phase":"start","session":"s","intent":"decision"}),
        ] {
            assert!(call(args).is_error);
        }
        let send = |phase: &str| {
            let result = call(json!({"text":"Hello.\n안녕.","phase":phase,"session":"s"}));
            assert!(!result.is_error);
            serde_json::from_str::<Value>(&result.message).unwrap()["skipped"] != true
        };
        assert!(!send("start"));
        begin();
        for mode in [VoxMode::Quiet, VoxMode::Focus, VoxMode::Night] {
            VoxConfiguration {
                mode,
                ..Default::default()
            }
            .save(&paths.config_url)
            .unwrap();
            assert!(!send("start"));
        }
        VoxConfiguration {
            muted: true,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        assert!(!send("progress"));
        VoxConfiguration {
            briefing_start: false,
            briefing_resume: false,
            progress_interval_seconds: 0,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        for phase in ["start", "resume", "progress"] {
            assert!(!send(phase));
        }
        assert!(server.sink.0.borrow().is_empty());
        VoxConfiguration::default().save(&paths.config_url).unwrap();
        assert!(send("start"));
        assert!(!send("start"));
        assert!(send("progress"));
        assert!(!send("progress"));
        assert!(!store.load().sessions["s"].spoken);
        assert!(send("final"));
        assert!(store.load().sessions["s"].spoken);
        begin();
        assert!(send("resume"));
        assert!(!send("start"));
        assert!(!store.load().sessions["s"].spoken);
        assert_eq!(server.sink.0.borrow().len(), 4);
    }

    #[test]
    fn main_speak_marks_the_turn_as_spoken_but_subagent_does_not() {
        let home = temporary_home();
        let store = state_store(&home);
        let now = crate::session_state::now_seconds();
        store.update(now, |s| s.begin_turn("s1", now)).unwrap();
        let server = McpServer::new(
            home.clone(),
            RecordingSink(Default::default()),
            NoopInstallRunner,
        );

        server.call_tool(McpTool::Speak, &speak_args(Some("s1"), "subagent"));
        assert!(!store.update(now, |s| s.sessions["s1"].spoken).unwrap());

        server.call_tool(McpTool::Speak, &speak_args(Some("s1"), "main"));
        assert!(store.update(now, |s| s.sessions["s1"].spoken).unwrap());

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn speak_prefixes_project_label_only_for_concurrent_projects() {
        let home = temporary_home();
        let store = state_store(&home);
        let now = crate::session_state::now_seconds();
        store
            .update(now, |s| s.touch("a", Some("vox".into()), now))
            .unwrap();
        let server = McpServer::new(
            home.clone(),
            RecordingSink(Default::default()),
            NoopInstallRunner,
        );

        server.call_tool(McpTool::Speak, &speak_args(Some("a"), "main"));
        assert_eq!(
            server.sink.0.borrow().last().unwrap().envelope.text,
            "hi",
            "혼자일 때는 그대로"
        );

        store
            .update(now, |s| s.touch("b", Some("richell".into()), now))
            .unwrap();
        server.call_tool(McpTool::Speak, &speak_args(Some("a"), "main"));
        assert_eq!(
            server.sink.0.borrow().last().unwrap().envelope.text,
            "vox. hi"
        );

        server.call_tool(McpTool::Speak, &speak_args(None, "main"));
        assert_eq!(
            server.sink.0.borrow().last().unwrap().envelope.text,
            "hi",
            "세션이 없으면 그대로"
        );

        let config = crate::configuration::VoxConfiguration {
            session_label: false,
            ..Default::default()
        };
        config
            .save(&crate::paths::VoxPaths::for_home(&home).config_url)
            .unwrap();
        server.call_tool(McpTool::Speak, &speak_args(Some("a"), "main"));
        assert_eq!(
            server.sink.0.borrow().last().unwrap().envelope.text,
            "hi",
            "설정으로 끈다"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn speak_schema_has_intent_and_reply_reports_mode() {
        let tool = McpJsonRpc::speak_tool_definition();
        let properties = &tool["inputSchema"]["properties"];
        assert_eq!(properties["intent"]["enum"], json!(["decision"]));
        assert_eq!(
            properties["emotion"]["enum"],
            json!([
                "neutral",
                "warm",
                "focused",
                "concerned",
                "relieved",
                "tired",
                "excited",
                "calm",
                "urgent",
                "curious"
            ])
        );
        assert_eq!(properties["tone"]["type"], json!("string"));
        assert!(properties["voice"]["description"]
            .as_str()
            .unwrap()
            .contains("sohee"));

        let home = temporary_home();
        let server = McpServer::new(
            home.clone(),
            RecordingSink(Default::default()),
            NoopInstallRunner,
        );
        let mut rich_args = json!({
            "text": "빌드가 끝났습니다.",
            "voice": "sohee",
            "lane": "companion",
            "emotion": "excited",
            "tone": "밝고 경쾌하게",
        })
        .as_object()
        .unwrap()
        .clone();
        let result = server.call_tool(McpTool::Speak, &rich_args);
        let reply: Value = serde_json::from_str(&result.message).unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["mode"], "normal");
        assert!(reply.get("muted").is_none());
        let sent = server.sink.0.borrow().last().unwrap().clone();
        assert_eq!(sent.emotion, crate::speech_emotion::SpeechEmotion::Excited);
        assert_eq!(sent.tone.as_deref(), Some("밝고 경쾌하게"));

        crate::configuration::VoxConfiguration {
            muted: true,
            ..Default::default()
        }
        .save(&crate::paths::VoxPaths::for_home(&home).config_url)
        .unwrap();
        rich_args.remove("tone");
        let reply: Value =
            serde_json::from_str(&server.call_tool(McpTool::Speak, &rich_args).message).unwrap();
        assert_eq!(reply["muted"], true);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn non_object_json_returns_invalid_request_and_unknown_tool_returns_invalid_params() {
        for invalid in [json!([1, 2, 3]), json!("hello"), json!(42), json!(null)] {
            let res = McpJsonRpc::handle(&invalid, |_, _| McpToolCallResult {
                is_error: false,
                message: String::new(),
            })
            .expect("non-object JSON must return -32600 error");
            assert_eq!(res["error"]["code"], -32600);
            assert!(res["id"].is_null());
        }

        let unknown = json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "nonexistent", "arguments": {}},
        });
        let res = McpJsonRpc::handle(&unknown, |_, _| McpToolCallResult {
            is_error: false,
            message: String::new(),
        })
        .unwrap();
        assert_eq!(res["id"], 7);
        assert_eq!(res["error"]["code"], -32602);
    }

    #[test]
    fn frame_reader_flushes_eof_ndjson_caps_oversized_lines_and_recovers_from_bad_header() {
        // 1. 개행 없이 EOF로 끝난 NDJSON 프레임을 버리지 않는다.
        let body = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let mut reader = FrameReader::new(std::io::Cursor::new(body.to_vec()));
        let frame = reader.read_frame().unwrap();
        assert_eq!(frame.format, McpWireFormat::NewlineDelimited);
        assert_eq!(frame.body, body);
        assert!(reader.read_frame().is_none());

        // 2. MAX_CONTENT_LENGTH를 넘는 NDJSON 줄은 버리고 다음 정상 프레임을 읽는다.
        let mut oversized = vec![b'{'];
        oversized.resize(McpFraming::MAX_CONTENT_LENGTH as usize + 64, b'a');
        oversized.push(b'\n');
        oversized.extend_from_slice(body);
        oversized.push(b'\n');
        let mut reader = FrameReader::new(std::io::Cursor::new(oversized));
        let frame = reader.read_frame().unwrap();
        assert_eq!(frame.body, body);

        // 3. 잘못된 Content-Length 헤더는 헤더 구분자까지만 버리고 뒤따르는 정상 프레임을 보존한다.
        let mut mixed = b"Content-Length: nope\r\n\r\n".to_vec();
        mixed.extend_from_slice(&content_length_frame(body));
        let mut reader = FrameReader::new(std::io::Cursor::new(mixed));
        let frame = reader.read_frame().unwrap();
        assert_eq!(frame.format, McpWireFormat::ContentLength);
        assert_eq!(frame.body, body);

        let mut mixed = b"invalid JSON\n".to_vec();
        mixed.extend_from_slice(body);
        let mut reader = FrameReader::new(mixed.as_slice());
        assert_eq!(reader.read_frame().unwrap().body, b"invalid JSON");
        assert_eq!(reader.read_frame().unwrap().body, body);
    }

    #[test]
    fn speak_validates_text_before_session_label_and_reports_session_mute() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::VoxPaths::for_home(dir.path());
        let store = state_store(dir.path());
        let now = crate::session_state::now_seconds();
        store
            .update(now, |s| s.touch("a", Some("vox".into()), now))
            .unwrap();
        store
            .update(now, |s| s.touch("b", Some("richell".into()), now))
            .unwrap();
        let server = McpServer::new(
            dir.path().to_path_buf(),
            RecordingSink(Default::default()),
            NoopInstallRunner,
        );

        // 빈 텍스트는 session_label이 붙기 전에 거부되어야 한다.
        let mut empty_args = speak_args(Some("a"), "main");
        empty_args.insert("text".to_string(), json!(""));
        let empty_res = server.call_tool(McpTool::Speak, &empty_args);
        assert!(empty_res.is_error);
        assert!(server.sink.0.borrow().is_empty());

        // 795자 정상 텍스트는 session_label이 켜져 있어도 800자 안에서 성공해야 한다.
        let mut long_args = speak_args(Some("a"), "main");
        long_args.insert("text".to_string(), json!("가".repeat(795)));
        let long_res = server.call_tool(McpTool::Speak, &long_args);
        assert!(!long_res.is_error);
        let spoken_text = server.sink.0.borrow().last().unwrap().envelope.text.clone();
        assert!(spoken_text.starts_with("vox. "));
        assert!(spoken_text.chars().count() <= 800);

        // 전역 음소거가 꺼져 있어도 세션별 음소거면 응답에 muted: true를 돌려준다.
        let mutes = crate::session_mute::SessionMuteStore::new(paths.session_mute_url);
        mutes
            .update(|m| {
                m.request(true, now);
                m.consume("a", now);
            })
            .unwrap();
        let res = server.call_tool(McpTool::Speak, &speak_args(Some("a"), "main"));
        let reply: Value = serde_json::from_str(&res.message).unwrap();
        assert_eq!(reply["muted"], true);

        let other_res = server.call_tool(McpTool::Speak, &speak_args(Some("b"), "main"));
        let other_reply: Value = serde_json::from_str(&other_res.message).unwrap();
        assert!(other_reply.get("muted").is_none());
    }

    struct ChannelReader {
        rx: std::sync::mpsc::Receiver<Vec<u8>>,
        buf: Vec<u8>,
        pos: usize,
    }

    impl ChannelReader {
        fn new(rx: std::sync::mpsc::Receiver<Vec<u8>>) -> Self {
            ChannelReader {
                rx,
                buf: Vec::new(),
                pos: 0,
            }
        }
    }

    impl std::io::Read for ChannelReader {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            while self.pos >= self.buf.len() {
                match self.rx.recv() {
                    Ok(next) => {
                        self.buf = next;
                        self.pos = 0;
                    }
                    Err(_) => return Ok(0),
                }
            }
            let remaining = &self.buf[self.pos..];
            let n = remaining.len().min(out.len());
            out[..n].copy_from_slice(&remaining[..n]);
            self.pos += n;
            Ok(n)
        }
    }

    #[derive(Clone)]
    struct SharedWriter(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for SharedWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn test_permission_relay_wire_format(format: McpWireFormat) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::paths::VoxPaths::for_home(dir.path());
        crate::configuration::VoxConfiguration {
            permission_relay: true,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        let relay =
            crate::permission_relay::PermissionRelay::new(paths.permissions_directory.clone());

        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let out_buf = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let writer = SharedWriter(std::sync::Arc::clone(&out_buf));
        let home = dir.path().to_path_buf();

        let server_thread = std::thread::spawn(move || {
            let server = McpServer::new(home, NoopSink, NoopInstallRunner);
            server.run_with_permission_relay_interval(
                ChannelReader::new(rx),
                writer,
                std::time::Duration::from_millis(10),
            );
        });

        let wrap = |body: &[u8]| -> Vec<u8> {
            match format {
                McpWireFormat::ContentLength => content_length_frame(body),
                McpWireFormat::NewlineDelimited => {
                    let mut v = body.to_vec();
                    v.push(b'\n');
                    v
                }
            }
        };

        tx.send(wrap(&initialize_body(1))).unwrap();
        let perm_req = br#"{"jsonrpc":"2.0","method":"notifications/claude/channel/permission_request","params":{"request_id":"abcde","tool_name":"Bash","description":"Run tests","input_preview":"cargo test"}}"#;
        tx.send(wrap(perm_req)).unwrap();

        // 대기 요청이 기록될 때까지 기다린 뒤 판정을 내린다.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while relay
            .pending(crate::session_state::now_seconds())
            .is_empty()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "permission_request was not recorded"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        relay
            .decide("abcde", true, crate::session_state::now_seconds())
            .unwrap();

        // 판정 알림이 출력 버퍼에 써질 때까지 기다린 뒤 입력을 닫는다.
        while !String::from_utf8_lossy(&out_buf.lock().unwrap())
            .contains("notifications/claude/channel/permission")
        {
            assert!(
                std::time::Instant::now() < deadline,
                "verdict notification was not written"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(tx);
        server_thread.join().unwrap();

        let output = out_buf.lock().unwrap().clone();
        let mut reader = FrameReader::new(std::io::Cursor::new(output));
        let mut frames = Vec::new();
        while let Some(frame) = reader.read_frame() {
            assert_eq!(frame.format, format);
            frames.push(serde_json::from_slice::<Value>(&frame.body).unwrap());
        }
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["id"], 1);
        assert_eq!(
            frames[1]["method"],
            "notifications/claude/channel/permission"
        );
        assert_eq!(frames[1]["params"]["request_id"], "abcde");
        assert_eq!(frames[1]["params"]["behavior"], "allow");
    }

    #[test]
    fn run_with_permission_relay_uses_active_wire_format_for_ndjson_and_content_length() {
        test_permission_relay_wire_format(McpWireFormat::NewlineDelimited);
        test_permission_relay_wire_format(McpWireFormat::ContentLength);
    }
}
