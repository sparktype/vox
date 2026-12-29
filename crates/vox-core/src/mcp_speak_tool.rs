// MCP speak 도구 인자 파싱·검증·UDS 제출
use crate::daemon_control::DaemonReply;
use crate::speech_emotion::{EmotionProsody, SpeechEmotion};
use crate::speech_envelope::{EnvelopeError, SpeechEnvelope};
use crate::speech_lane::SpeechLane;
use crate::speech_request::{SpeechPriority, SpeechRequest};
use crate::voice_catalog::VoiceCatalog;
use serde_json::{json, Value};

#[derive(Debug, PartialEq, Eq)]
pub enum CommandError {
    Usage(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BriefingPhase {
    Start,
    Progress,
    Resume,
    Final,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpSpeakArguments {
    pub text: String,
    pub phase: BriefingPhase,
    pub voice: String,
    pub speed: f64,
    pub volume: f64,
    pub priority: SpeechPriority,
    pub lane: SpeechLane,
    pub emotion: SpeechEmotion,
    /// 자연어 어조/발화 스타일 힌트(선택, 200자 이하).
    pub tone: Option<String>,
    /// 사용자 결정 대기 — main에서만 인정한다.
    pub decision: bool,
    /// 호스트 세션 id. 도우미 재생은 이 id에 할당된 로테이션 보이스를 쓴다.
    pub session: Option<String>,
}

impl McpSpeakArguments {
    pub fn new(text: String, voice: String, speed: f64, volume: f64) -> Self {
        McpSpeakArguments {
            text,
            voice,
            speed,
            volume,
            phase: BriefingPhase::Final,
            priority: SpeechPriority::Main,
            lane: SpeechLane::Companion,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            decision: false,
            session: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpToolCallResult {
    pub is_error: bool,
    pub message: String,
}

impl McpToolCallResult {
    pub(crate) fn success(payload: Value) -> Self {
        Self {
            is_error: false,
            message: payload.to_string(),
        }
    }

    pub(crate) fn error(message: impl Into<String>) -> Self {
        Self {
            is_error: true,
            message: message.into(),
        }
    }
}

pub trait SpeechSink {
    type Error: std::fmt::Debug;
    fn submit(&self, request: SpeechRequest) -> Result<DaemonReply, Self::Error>;
    fn replay(&self, _session: &str, _count: u8) -> Result<DaemonReply, Self::Error> {
        Ok(DaemonReply::Received)
    }
}

pub struct McpSpeakTool;

impl McpSpeakTool {
    pub fn parse_arguments(
        object: &serde_json::Map<String, Value>,
    ) -> Result<McpSpeakArguments, CommandError> {
        let text = object
            .get("text")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CommandError::Usage("speak requires string text".to_string()))?
            .to_string();
        // 도우미 레인은 세션 목소리를 쓰므로 voice·speed·volume을 생략하면 기본값으로 채운다(호출마다 출력 토큰을 줄인다).
        let voice = match object.get("voice") {
            None | Some(Value::Null) => "announcer".to_string(),
            Some(value) => value
                .as_str()
                .ok_or_else(|| CommandError::Usage("speak requires string voice".to_string()))?
                .to_string(),
        };
        let speed = Self::number_or(object.get("speed"), "speed", 0.93)?;
        let volume = Self::number_or(object.get("volume"), "volume", 0.85)?;
        let priority = Self::optional_priority(object.get("priority"))?;
        let lane = Self::optional_lane(object.get("lane"))?;
        let emotion = Self::optional_emotion(object.get("emotion"))?;
        let tone = Self::optional_tone(object.get("tone"))?;
        let session = Self::optional_session(object.get("session"))?;
        let decision = Self::optional_intent(object.get("intent"))?
            && matches!(priority, SpeechPriority::Main);
        let phase = match object.get("phase") {
            None | Some(Value::Null) => BriefingPhase::Final,
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|_| CommandError::Usage("invalid speak phase".into()))?,
        };
        if phase != BriefingPhase::Final
            && (session.is_none() || priority != SpeechPriority::Main || decision)
        {
            return Err(CommandError::Usage(
                "start, resume and progress require session, main priority and no decision intent"
                    .into(),
            ));
        }
        Ok(McpSpeakArguments {
            phase,
            text,
            voice,
            speed,
            volume,
            priority,
            lane,
            emotion,
            tone,
            decision,
            session,
        })
    }

    pub fn execute<S: SpeechSink>(
        arguments: &McpSpeakArguments,
        sink: &S,
        diagnostics: &crate::diagnostics::Diagnostics,
        companion_voice: Option<&str>,
    ) -> McpToolCallResult {
        match Self::execute_if(arguments, sink, diagnostics, companion_voice, || true) {
            Ok(reply) => McpToolCallResult::success(Self::receipt_fields(reply)),
            Err(error) => error,
        }
    }

    pub(crate) fn execute_if<S: SpeechSink>(
        arguments: &McpSpeakArguments,
        sink: &S,
        diagnostics: &crate::diagnostics::Diagnostics,
        companion_voice: Option<&str>,
        admit: impl FnOnce() -> bool,
    ) -> Result<Option<DaemonReply>, McpToolCallResult> {
        // EmotionProsody::apply가 값을 클램프하기 전에 원본 speed/volume 범위를 먼저 검증한다.
        if !(0.7..=2.0).contains(&arguments.speed) {
            return Err(Self::envelope_error(EnvelopeError::InvalidSpeed));
        }
        if !(0.0..=1.0).contains(&arguments.volume) {
            return Err(Self::envelope_error(EnvelopeError::InvalidVolume));
        }
        if let Some(tone) = arguments.tone.as_deref() {
            crate::speech_envelope::validate_tone(tone).map_err(Self::envelope_error)?;
        }
        // work 레인은 음성 바이어스로 중립적인 어조를 선호한다 (설계 §8.3).
        let emotion_for_prosody = if matches!(arguments.lane, SpeechLane::Work) {
            SpeechEmotion::Neutral
        } else {
            arguments.emotion
        };
        let (speed, volume) =
            EmotionProsody::apply(emotion_for_prosody, arguments.speed, arguments.volume);
        let voice = Self::resolved_voice(arguments, companion_voice);
        let envelope = SpeechEnvelope {
            v: 1,
            text: arguments.text.clone(),
            voice,
            speed,
            volume,
        };
        envelope.validate().map_err(Self::envelope_error)?;
        // 유효하지 않은 요청은 시작·진행 알림의 전송 기회를 소모하지 않는다.
        if !admit() {
            return Ok(None);
        }
        let request = SpeechRequest {
            envelope,
            priority: arguments.priority,
            lane: arguments.lane,
            emotion: arguments.emotion,
            tone: arguments.tone.clone(),
            agent_type: None,
            decision: arguments.decision,
            cue: arguments
                .decision
                .then_some(crate::earcon::Earcon::Decision),
            replayed: false,
            session: arguments.session.clone(),
        };
        match sink.submit(request) {
            Ok(DaemonReply::Replayed(_)) => Err(McpToolCallResult::error(
                "데몬의 발화 응답 형식이 올바르지 않습니다.",
            )),
            Ok(reply) => {
                if matches!(reply, DaemonReply::Queued | DaemonReply::Received) {
                    let _ = diagnostics.clear_current_error_keeping_runtime_parking();
                }
                Ok(Some(reply))
            }
            Err(error) => {
                let message = Self::short_error(&error);
                let _ = diagnostics.record_error(
                    "mcp",
                    "delivery_failed",
                    &format!("mcp speak: {message}"),
                );
                Err(McpToolCallResult {
                    is_error: true,
                    message: json!({"ok": false, "status": "failed", "reasonCode": "delivery_failed", "message": message}).to_string(),
                })
            }
        }
    }

    /// 에이전트가 스스로 고쳐 다시 부를 수 있게 무엇이 틀렸는지 알려 준다.
    pub(crate) fn envelope_error(error: EnvelopeError) -> McpToolCallResult {
        let reason = match error {
            EnvelopeError::UnsupportedVersion => "지원하지 않는 버전입니다.",
            EnvelopeError::InvalidText => {
                "text는 1~800자여야 하고 줄바꿈 외 제어 문자(탭 등)를 쓸 수 없습니다."
            }
            EnvelopeError::InvalidVoice => {
                "voice를 찾을 수 없습니다. 생략하거나 프리셋 이름 또는 custom:<이름>을 써 주세요."
            }
            EnvelopeError::InvalidSpeed => "speed는 0.7~2.0이어야 합니다.",
            EnvelopeError::InvalidVolume => "volume은 0.0~1.0이어야 합니다.",
            EnvelopeError::InvalidTone => {
                "tone은 200자 이하여야 하고 제어 문자를 쓸 수 없습니다."
            }
        };
        McpToolCallResult::error(format!("잘못된 speak 인자입니다. {reason}"))
    }

    pub(crate) fn receipt_fields(reply: Option<DaemonReply>) -> Value {
        let (status, reason) = match reply {
            Some(DaemonReply::Queued) => ("queued", None),
            Some(DaemonReply::Received) => ("submitted", None),
            Some(DaemonReply::Suppressed(reason)) => ("skipped", Some(json!(reason))),
            Some(DaemonReply::Duplicate) => ("skipped", Some(json!("duplicate"))),
            Some(DaemonReply::QueueFull) => ("skipped", Some(json!("queue_full"))),
            None => ("skipped", Some(json!("briefing_policy"))),
            Some(DaemonReply::Replayed(_)) => unreachable!("speak rejects replay receipts"),
        };
        let mut fields = json!({"ok": true, "status": status});
        if let Some(reason) = reason {
            fields["skipped"] = json!(true);
            fields["reasonCode"] = reason;
        }
        fields
    }

    /// 도우미 레인은 세션 로테이션을 재생한다. work 레인은 요청된 역할 보이스를 유지한다.
    fn resolved_voice(arguments: &McpSpeakArguments, companion_voice: Option<&str>) -> String {
        if matches!(arguments.lane, SpeechLane::Companion) {
            if let Some(voice) = companion_voice {
                if VoiceCatalog::is_allowed_voice(voice) {
                    return voice.to_string();
                }
            }
        }
        arguments.voice.clone()
    }

    pub(crate) fn optional_session(value: Option<&Value>) -> Result<Option<String>, CommandError> {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        let raw = value
            .as_str()
            .ok_or_else(|| CommandError::Usage("speak session must be a string".to_string()))?;
        let trimmed = raw.trim();
        Ok(if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        })
    }

    fn optional_intent(value: Option<&Value>) -> Result<bool, CommandError> {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Ok(false);
        };
        match value.as_str() {
            Some("decision") => Ok(true),
            _ => Err(CommandError::Usage(
                "speak intent must be \"decision\"".to_string(),
            )),
        }
    }

    fn optional_priority(value: Option<&Value>) -> Result<SpeechPriority, CommandError> {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Ok(SpeechPriority::Main);
        };
        match value.as_str() {
            Some("main") => Ok(SpeechPriority::Main),
            Some("subagent") => Ok(SpeechPriority::Subagent),
            _ => Err(CommandError::Usage(
                "speak priority must be \"main\" or \"subagent\"".to_string(),
            )),
        }
    }

    fn optional_lane(value: Option<&Value>) -> Result<SpeechLane, CommandError> {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Ok(SpeechLane::Companion);
        };
        match value.as_str() {
            Some("companion") => Ok(SpeechLane::Companion),
            Some("work") => Ok(SpeechLane::Work),
            _ => Err(CommandError::Usage(
                "speak lane must be \"companion\" or \"work\"".to_string(),
            )),
        }
    }

    fn optional_emotion(value: Option<&Value>) -> Result<SpeechEmotion, CommandError> {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Ok(SpeechEmotion::Neutral);
        };
        value.as_str().and_then(SpeechEmotion::from_str_value).ok_or_else(|| {
            CommandError::Usage(
                "speak emotion must be one of: neutral, warm, focused, concerned, relieved, tired, excited, calm, urgent, curious"
                    .to_string(),
            )
        })
    }

    fn optional_tone(value: Option<&Value>) -> Result<Option<String>, CommandError> {
        let Some(value) = value.filter(|v| !v.is_null()) else {
            return Ok(None);
        };
        let raw = value
            .as_str()
            .ok_or_else(|| CommandError::Usage("speak tone must be a string".to_string()))?;
        if crate::speech_envelope::validate_tone(raw).is_err() {
            return Err(CommandError::Usage(format!(
                "speak tone must be at most {} characters with no control characters",
                crate::speech_envelope::MAXIMUM_TONE_CHARACTERS
            )));
        }
        let trimmed = raw.trim();
        Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
    }

    fn number_or(value: Option<&Value>, name: &str, default: f64) -> Result<f64, CommandError> {
        match value {
            None | Some(Value::Null) => Ok(default),
            value => Self::number(value, name),
        }
    }

    fn number(value: Option<&Value>, name: &str) -> Result<f64, CommandError> {
        match value {
            Some(Value::Number(n)) => n.as_f64(),
            // 일부 호스트가 숫자 인자를 문자열로 직렬화한다.
            Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
            _ => None,
        }
        .ok_or_else(|| CommandError::Usage(format!("speak requires number {name}")))
    }

    fn short_error<E: std::fmt::Debug>(error: &E) -> String {
        format!("{error:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    #[derive(Debug)]
    enum RecordingSinkError {
        Rejected,
    }

    struct RecordingSink {
        requests: Mutex<Vec<SpeechRequest>>,
        should_fail: bool,
    }
    impl RecordingSink {
        fn new(should_fail: bool) -> Self {
            RecordingSink {
                requests: Mutex::new(Vec::new()),
                should_fail,
            }
        }
        fn recorded(&self) -> Vec<SpeechRequest> {
            self.requests.lock().unwrap().clone()
        }
    }
    impl SpeechSink for RecordingSink {
        type Error = RecordingSinkError;
        fn submit(&self, request: SpeechRequest) -> Result<DaemonReply, Self::Error> {
            if self.should_fail {
                return Err(RecordingSinkError::Rejected);
            }
            self.requests.lock().unwrap().push(request);
            Ok(DaemonReply::Queued)
        }
    }

    fn temporary_home() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!("vox-mcp-speak-{nanos}-{counter}"));
        fs::create_dir_all(&home).unwrap();
        home
    }

    fn obj(pairs: &[(&str, Value)]) -> serde_json::Map<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    }

    #[test]
    fn parse_defaults_voice_speed_and_volume_so_briefings_send_only_text() {
        assert!(
            McpSpeakTool::parse_arguments(&obj(&[])).is_err(),
            "text는 필수"
        );
        let args =
            McpSpeakTool::parse_arguments(&obj(&[("text", Value::String("hi".to_string()))]))
                .unwrap();
        assert_eq!(
            (args.voice.as_str(), args.speed, args.volume),
            ("announcer", 0.93, 0.85)
        );
        assert!(McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("speed", Value::Bool(true))
        ]))
        .is_err());
    }

    #[test]
    fn parse_reads_explicit_voice_speed_and_volume() {
        let args = McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("빌드를 완료했습니다.".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", serde_json::json!(0.93)),
            ("volume", serde_json::json!(0.85)),
        ]))
        .unwrap();
        assert_eq!(args.text, "빌드를 완료했습니다.");
        assert_eq!(args.voice, "F1");
        assert_eq!(args.speed, 0.93);
        assert_eq!(args.volume, 0.85);
    }

    #[test]
    fn parse_rejects_boolean_speed_and_volume() {
        assert!(McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", Value::Bool(true)),
            ("volume", serde_json::json!(0.85)),
        ]))
        .is_err());
        assert!(McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", serde_json::json!(0.93)),
            ("volume", Value::Bool(false)),
        ]))
        .is_err());
    }

    #[test]
    fn parse_accepts_numeric_strings_for_speed_and_volume() {
        let args = McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", Value::String("0.93".to_string())),
            ("volume", Value::String("0.85".to_string())),
        ]))
        .unwrap();
        assert_eq!(args.speed, 0.93);
        assert_eq!(args.volume, 0.85);
        assert!(McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", Value::String("fast".to_string())),
            ("volume", serde_json::json!(0.85)),
        ]))
        .is_err());
    }

    #[test]
    fn companion_playback_uses_the_session_voice() {
        let diagnostics = crate::diagnostics::Diagnostics::new(Path::new("/tmp/vox-speak-unused"));
        let sink = RecordingSink::new(false);
        let arguments = McpSpeakArguments::new("안녕".to_string(), "F1".to_string(), 0.93, 0.85);
        let result = McpSpeakTool::execute(&arguments, &sink, &diagnostics, Some("M4"));
        assert!(!result.is_error);
        assert_eq!(sink.recorded().last().unwrap().envelope.voice, "M4");
    }

    #[test]
    fn companion_playback_keeps_a_fixed_kokoro_voice() {
        let diagnostics = crate::diagnostics::Diagnostics::new(Path::new("/tmp/vox-speak-unused"));
        let sink = RecordingSink::new(false);
        let arguments = McpSpeakArguments::new("안녕".to_string(), "F1".to_string(), 0.93, 0.85);
        let result = McpSpeakTool::execute(&arguments, &sink, &diagnostics, Some("af_heart"));
        assert!(!result.is_error);
        assert_eq!(sink.recorded().last().unwrap().envelope.voice, "af_heart");
    }

    #[test]
    fn work_lane_keeps_the_requested_voice() {
        let diagnostics = crate::diagnostics::Diagnostics::new(Path::new("/tmp/vox-speak-unused"));
        let sink = RecordingSink::new(false);
        let arguments = McpSpeakArguments {
            lane: SpeechLane::Work,
            ..McpSpeakArguments::new("사실".to_string(), "M1".to_string(), 1.0, 0.8)
        };
        let result = McpSpeakTool::execute(&arguments, &sink, &diagnostics, Some("M4"));
        assert!(!result.is_error);
        assert_eq!(sink.recorded().last().unwrap().envelope.voice, "M1");
    }

    #[test]
    fn parse_reads_session() {
        let parsed = McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("안녕".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", serde_json::json!(0.93)),
            ("volume", serde_json::json!(0.85)),
            ("session", Value::String(" alpha ".to_string())),
        ]))
        .unwrap();
        assert_eq!(parsed.session, Some("alpha".to_string()));
    }

    #[test]
    fn execute_submits_valid_request() {
        let home = temporary_home();
        let sink = RecordingSink::new(false);
        let args =
            McpSpeakArguments::new("완료했습니다.".to_string(), "F1".to_string(), 0.93, 0.85);
        let result = McpSpeakTool::execute(
            &args,
            &sink,
            &crate::diagnostics::Diagnostics::new(&home),
            None,
        );
        assert!(!result.is_error);
        assert_eq!(sink.recorded().len(), 1);
        assert_eq!(sink.recorded()[0].envelope.text, "완료했습니다.");
        assert_eq!(sink.recorded()[0].priority, SpeechPriority::Main);
        assert_eq!(sink.recorded()[0].session, None);
        let in_session = McpSpeakArguments {
            session: Some("alpha".to_string()),
            ..args
        };
        McpSpeakTool::execute(
            &in_session,
            &sink,
            &crate::diagnostics::Diagnostics::new(&home),
            None,
        );
        assert_eq!(sink.recorded()[1].session, Some("alpha".to_string()));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn parse_optional_priority_defaults_to_main() {
        let main = McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", serde_json::json!(1.0)),
            ("volume", serde_json::json!(0.5)),
        ]))
        .unwrap();
        assert_eq!(main.priority, SpeechPriority::Main);
        assert_eq!(main.lane, SpeechLane::Companion);
        assert_eq!(main.emotion, SpeechEmotion::Neutral);

        let sub = McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", serde_json::json!(1.0)),
            ("volume", serde_json::json!(0.5)),
            ("priority", Value::String("subagent".to_string())),
            ("lane", Value::String("work".to_string())),
            ("emotion", Value::String("focused".to_string())),
        ]))
        .unwrap();
        assert_eq!(sub.priority, SpeechPriority::Subagent);
        assert_eq!(sub.lane, SpeechLane::Work);
        assert_eq!(sub.emotion, SpeechEmotion::Focused);

        assert!(McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", serde_json::json!(1.0)),
            ("volume", serde_json::json!(0.5)),
            ("priority", Value::String("boss".to_string())),
        ]))
        .is_err());
        assert!(McpSpeakTool::parse_arguments(&obj(&[
            ("text", Value::String("hi".to_string())),
            ("voice", Value::String("F1".to_string())),
            ("speed", serde_json::json!(1.0)),
            ("volume", serde_json::json!(0.5)),
            ("emotion", Value::String("angry".to_string())),
        ]))
        .is_err());
    }

    #[test]
    fn execute_applies_emotion_prosody_to_envelope() {
        let home = temporary_home();
        let sink = RecordingSink::new(false);
        let args = McpSpeakArguments {
            emotion: SpeechEmotion::Tired,
            ..McpSpeakArguments::new(
                "잠시 쉬어도 됩니다.".to_string(),
                "F1".to_string(),
                1.0,
                1.0,
            )
        };
        let result = McpSpeakTool::execute(
            &args,
            &sink,
            &crate::diagnostics::Diagnostics::new(&home),
            None,
        );
        assert!(!result.is_error);
        let recorded = sink.recorded();
        let envelope = &recorded[0].envelope;
        assert_eq!(envelope.speed, 1.0);
        assert_eq!(envelope.volume, 0.75);
        assert_eq!(recorded[0].lane, SpeechLane::Companion);
        assert_eq!(recorded[0].emotion, SpeechEmotion::Tired);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn execute_rejects_bad_voice_without_submit() {
        let home = temporary_home();
        let sink = RecordingSink::new(false);
        let args = McpSpeakArguments::new("x".to_string(), "BAD".to_string(), 1.0, 1.0);
        let result = McpSpeakTool::execute(
            &args,
            &sink,
            &crate::diagnostics::Diagnostics::new(&home),
            None,
        );
        assert!(result.is_error);
        assert!(sink.recorded().is_empty());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn sink_failure_is_error_and_records_diagnostics() {
        let home = temporary_home();
        let diagnostics = crate::diagnostics::Diagnostics::new(&home);
        let args = McpSpeakArguments::new("x".to_string(), "F1".to_string(), 1.0, 0.5);
        let result = McpSpeakTool::execute(&args, &RecordingSink::new(true), &diagnostics, None);
        assert!(result.is_error);
        assert!(!result.message.is_empty());
        assert!(result.message.to_lowercase().contains("rejected"));
        let error = diagnostics.current_error().unwrap();
        assert_eq!(error.component, "mcp");
        assert_eq!(error.code, "delivery_failed");
        assert!(error.message.contains("mcp speak:"));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn emotion_auto_is_rejected() {
        let object = serde_json::json!({"text": "x", "voice": "F1", "speed": 1.0, "volume": 1.0, "emotion": "auto"});
        assert!(McpSpeakTool::parse_arguments(object.as_object().unwrap()).is_err());
    }

    #[test]
    fn subagent_priority_is_submitted_unchanged() {
        let home = temporary_home();
        let sink = RecordingSink::new(false);
        let args = McpSpeakArguments {
            priority: SpeechPriority::Subagent,
            ..McpSpeakArguments::new("사소한 사실".to_string(), "M1".to_string(), 1.0, 0.8)
        };
        McpSpeakTool::execute(
            &args,
            &sink,
            &crate::diagnostics::Diagnostics::new(&home),
            None,
        );
        assert_eq!(sink.recorded()[0].priority, SpeechPriority::Subagent);
        fs::remove_dir_all(&home).ok();
    }

    fn parse(value: serde_json::Value) -> Result<McpSpeakArguments, CommandError> {
        McpSpeakTool::parse_arguments(value.as_object().unwrap())
    }

    #[test]
    fn intent_decision_marks_main_requests_only() {
        let base = serde_json::json!({"text": "x", "voice": "F1", "speed": 1.0, "volume": 1.0, "intent": "decision"});
        assert!(parse(base.clone()).unwrap().decision);
        let mut subagent = base.clone();
        subagent["priority"] = "subagent".into();
        assert!(
            !parse(subagent).unwrap().decision,
            "서브에이전트는 결정을 요청하지 않는다"
        );
        let mut bad = base;
        bad["intent"] = "urgent".into();
        assert!(parse(bad).is_err());
    }

    #[test]
    fn decision_request_carries_decision_cue() {
        let home = temporary_home();
        let sink = RecordingSink::new(false);
        let args = McpSpeakArguments {
            decision: true,
            ..McpSpeakArguments::new("결정해 주세요".to_string(), "F1".to_string(), 0.93, 0.85)
        };
        McpSpeakTool::execute(
            &args,
            &sink,
            &crate::diagnostics::Diagnostics::new(&home),
            None,
        );
        let recorded = sink.recorded();
        assert!(recorded[0].decision);
        assert_eq!(recorded[0].cue, Some(crate::earcon::Earcon::Decision));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn execute_rejects_out_of_range_speed_and_volume_before_prosody_clamping() {
        let home = temporary_home();
        let diagnostics = crate::diagnostics::Diagnostics::new(&home);
        for (speed, volume) in [
            (0.69, 0.8),
            (2.01, 0.8),
            (f64::INFINITY, 0.8),
            (f64::NAN, 0.8),
            (1.0, -0.01),
            (1.0, 1.01),
            (1.0, f64::INFINITY),
            (1.0, f64::NAN),
        ] {
            let sink = RecordingSink::new(false);
            let args = McpSpeakArguments::new("hi".to_string(), "F1".to_string(), speed, volume);
            let result = McpSpeakTool::execute(&args, &sink, &diagnostics, None);
            assert!(
                result.is_error,
                "speed={speed}, volume={volume} must be rejected"
            );
            assert!(sink.recorded().is_empty());
        }
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn parse_treats_null_optional_arguments_as_omitted() {
        let args = parse(serde_json::json!({
            "text": "hi",
            "voice": null,
            "speed": null,
            "volume": null,
            "priority": null,
            "lane": null,
            "emotion": null,
            "tone": null,
            "session": null,
            "intent": null,
        }))
        .unwrap();
        assert_eq!(args.text, "hi");
        assert_eq!(args.voice, "announcer");
        assert_eq!(args.speed, 0.93);
        assert_eq!(args.volume, 0.85);
        assert_eq!(args.priority, SpeechPriority::Main);
        assert_eq!(args.lane, SpeechLane::Companion);
        assert_eq!(args.emotion, SpeechEmotion::Neutral);
        assert_eq!(args.tone, None);
        assert_eq!(args.session, None);
        assert!(!args.decision);
    }

    #[test]
    fn parse_accepts_all_ten_emotions_and_validates_tone() {
        for emotion in SpeechEmotion::ALL {
            let args = parse(serde_json::json!({
                "text": "완료했습니다.",
                "emotion": emotion.as_str(),
                "tone": "  따뜻하고 경쾌하게  ",
            }))
            .unwrap();
            assert_eq!(args.emotion, emotion);
            assert_eq!(args.tone.as_deref(), Some("따뜻하고 경쾌하게"));
        }

        let blank_tone = parse(serde_json::json!({"text": "hi", "tone": "   "})).unwrap();
        assert_eq!(blank_tone.tone, None);

        assert!(parse(serde_json::json!({"text": "hi", "tone": "가".repeat(201)})).is_err());
        assert!(parse(serde_json::json!({"text": "hi", "tone": "warm\ncalm"})).is_err());
        assert!(parse(serde_json::json!({"text": "hi", "tone": 123})).is_err());
    }

    #[test]
    fn execute_forwards_tone_and_legacy_speaker_and_rejects_invalid_tone() {
        let home = temporary_home();
        let diagnostics = crate::diagnostics::Diagnostics::new(&home);
        let sink = RecordingSink::new(false);
        let args = McpSpeakArguments {
            emotion: SpeechEmotion::Excited,
            tone: Some("밝고 경쾌하게".to_string()),
            ..McpSpeakArguments::new(
                "테스트가 모두 통과했습니다.".to_string(),
                "sohee".to_string(),
                1.0,
                0.8,
            )
        };
        let result = McpSpeakTool::execute(&args, &sink, &diagnostics, None);
        assert!(!result.is_error);
        let recorded = sink.recorded();
        assert_eq!(recorded[0].envelope.voice, "sohee");
        assert_eq!(recorded[0].emotion, SpeechEmotion::Excited);
        assert_eq!(recorded[0].tone.as_deref(), Some("밝고 경쾌하게"));

        let bad_tone = McpSpeakArguments {
            tone: Some("a".repeat(201)),
            ..McpSpeakArguments::new("hi".to_string(), "ryan".to_string(), 1.0, 0.8)
        };
        let rejected = McpSpeakTool::execute(&bad_tone, &sink, &diagnostics, None);
        assert!(rejected.is_error);
        assert_eq!(sink.recorded().len(), 1);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn null_phase_means_final_like_other_optional_arguments() {
        let arguments = json!({"text": "끝", "phase": null});
        let parsed = McpSpeakTool::parse_arguments(arguments.as_object().unwrap()).unwrap();
        assert_eq!(parsed.phase, BriefingPhase::Final);
    }

    #[test]
    fn envelope_errors_name_the_argument_to_fix() {
        let error = |text: &str| {
            McpSpeakTool::envelope_error(SpeechEnvelope::validate_text(text).unwrap_err()).message
        };
        assert!(error(&"가".repeat(801)).contains("800자"));
        assert!(error("a\tb").contains("제어 문자"));
    }
}
