// vox 모드·음소거·도우미 설정 구조체 및 CLI 명령 적용 로직
use crate::paths::VoxPaths;
use crate::tts_engine::TtsEngine;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoxMode {
    Normal,
    Focus,
    Quiet,
    Verbose,
    Night,
}

impl VoxMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            VoxMode::Normal => "normal",
            VoxMode::Focus => "focus",
            VoxMode::Quiet => "quiet",
            VoxMode::Verbose => "verbose",
            VoxMode::Night => "night",
        }
    }

    pub fn from_str_value(value: &str) -> Option<Self> {
        match value {
            "normal" => Some(VoxMode::Normal),
            "focus" => Some(VoxMode::Focus),
            "quiet" => Some(VoxMode::Quiet),
            "verbose" => Some(VoxMode::Verbose),
            "night" => Some(VoxMode::Night),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmotionMode {
    /// 에이전트가 전달한 감정·어조를 자연스럽게 반영한다.
    #[default]
    Dynamic,
    /// 감정과 억양의 대비를 한층 풍부하게 표현한다(CFG 2.3).
    Expressive,
    /// 장시간 청취에 편한 차분한 아나운서 톤을 유지한다(결정 요청 제외).
    Calm,
}

impl EmotionMode {
    pub const ALL: [EmotionMode; 3] = [
        EmotionMode::Dynamic,
        EmotionMode::Expressive,
        EmotionMode::Calm,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            EmotionMode::Dynamic => "dynamic",
            EmotionMode::Expressive => "expressive",
            EmotionMode::Calm => "calm",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EmotionMode::Dynamic => "Dynamic",
            EmotionMode::Expressive => "Expressive",
            EmotionMode::Calm => "Calm",
        }
    }

    pub fn cfg_value(self) -> f64 {
        match self {
            EmotionMode::Dynamic => 2.0,
            EmotionMode::Expressive => 2.3,
            EmotionMode::Calm => 1.8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoxConfiguration {
    #[serde(default = "default_mode")]
    pub mode: VoxMode,
    #[serde(default)]
    pub muted: bool,
    /// 세션별 음소거(`vox session off`). 파일에 저장하지 않고 `load_effective_detail`이 채운다.
    #[serde(skip)]
    pub muted_sessions: Vec<String>,
    #[serde(default = "default_companion_enabled")]
    pub companion_enabled: bool,
    #[serde(default = "VoxConfiguration::default_volume_ceilings")]
    pub volume_ceilings: HashMap<String, f64>,
    #[serde(default)]
    pub category_voices: HashMap<String, String>,
    #[serde(default)]
    pub voice_speeds: HashMap<String, f64>,
    /// 에이전트가 말하지 않은 턴이 이 시간(초) 이상 걸렸으면 Stop 훅이 알린다. 0이면 끈다.
    #[serde(default = "default_long_turn_seconds")]
    pub long_turn_seconds: u64,
    /// 다른 프로젝트 세션이 동시에 활성이면 발화 앞에 프로젝트 이름을 붙인다.
    #[serde(default = "default_session_label")]
    pub session_label: bool,
    /// macOS 방해금지(집중 모드)가 켜져 있는 동안 유효 모드를 최소 quiet로 올린다. 기본 꺼짐.
    #[serde(default)]
    pub dnd_sync: bool,
    /// 다른 앱이 마이크를 쓰는 동안(통화·회의) 유효 모드를 최소 quiet로 올린다. 기본 꺼짐.
    #[serde(default)]
    pub mic_sync: bool,
    /// 에이전트 팀의 TeammateIdle·TaskCompleted 알림. 잦을 수 있어 기본 꺼짐.
    #[serde(default)]
    pub team_notices: bool,
    /// 결정·주의·실패·완료 알림 앞의 짧은 효과음. 일반 브리핑에는 없다.
    #[serde(default = "default_earcons")]
    pub earcons: bool,
    /// 합성 직전 단어 치환(영어 용어 → 읽을 표기). 키는 대소문자를 무시하고 단어 단위로 맞춘다.
    #[serde(default)]
    pub pronunciations: HashMap<String, String>,
    /// 말없이 `longTurnSeconds` 넘게 걸린 턴의 Stop을 한 번 되돌려 speak 브리핑을 요청한다. 기본 꺼짐.
    #[serde(default)]
    pub briefing_reminder: bool,
    #[serde(default = "default_briefing_style")]
    pub briefing_style: String,
    #[serde(default = "default_briefing_enabled")]
    pub briefing_start: bool,
    #[serde(default)]
    pub briefing_start_always: bool,
    #[serde(default = "default_briefing_enabled")]
    pub briefing_resume: bool,
    /// 주요 진행 상황을 알리는 최소 간격. 0이면 진행 알림을 끈다.
    #[serde(default = "default_progress_interval_seconds")]
    pub progress_interval_seconds: u64,
    #[serde(default = "default_english_level")]
    pub english_level: String,
    #[serde(default = "default_english_terms")]
    pub english_terms: bool,
    #[serde(default)]
    pub english_repeat: bool,
    #[serde(default)]
    pub english_bilingual: bool,
    #[serde(default = "default_shadowing_ms")]
    pub shadowing_ms: u64,
    /// Claude Code 채널 권한 중계(`vox allow|deny`). 호스트가 `--channels`로 이 서버를 골라야 동작한다. 기본 꺼짐.
    #[serde(default)]
    pub permission_relay: bool,
    /// 영어 듣기 모드: 브리핑·고정 알림을 영어로, 모든 발화를 `english_speed`로 재생한다. 기본 켜짐.
    #[serde(default = "default_english")]
    pub english: bool,
    /// 영어 듣기 모드의 재생 빠르기(허용 범위 0.7–2.0).
    #[serde(default = "default_english_speed")]
    pub english_speed: f64,
    /// 한국어(일반) 기본 말하기 빠르기(허용 범위 0.7–2.0).
    #[serde(default = "default_speech_speed")]
    pub speech_speed: f64,
    #[serde(default = "default_english_voice")]
    pub english_voice: String,
    /// VoxCPM2 감정 표현 모드: dynamic(에이전트 감정 반영) / expressive(강조) / calm(차분한 아나운서 고정).
    #[serde(default)]
    pub emotion_mode: EmotionMode,
    /// Controllable Cloning용 참조 음성 경로(절대, `~/...`, 또는 `~/.vox/voices/` 기준 상대 경로).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_audio: Option<String>,
    /// VoxCPM2 CFM diffusion 단계 수. 4–20 밖이면 기본 10.
    #[serde(default = "default_synthesis_steps")]
    pub synthesis_steps: i64,
    /// relieved·warm 문장 끝을 `!!`·`?!`로 바꿔 억양을 살린다(설정 호환 유지, 기본 켬).
    #[serde(default = "default_prosody_punctuation")]
    pub prosody_punctuation: bool,
    /// night 모드의 속삭임 지시 활성화. 기본 꺼짐.
    #[serde(default)]
    pub night_whisper: bool,
    /// 도우미 목소리를 하나로 고정한다(VoxCPM2 프리셋 또는 `custom:<파일명>`). 비어 있거나 모르는 이름이면 세션마다 순환한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub companion_voice: Option<String>,
    /// 한국어·혼용 음성 엔진. VoxCPM2 단일 모델을 사용한다.
    #[serde(default)]
    pub korean_engine: TtsEngine,
    /// 영어 음성 엔진. VoxCPM2 단일 모델을 사용한다.
    #[serde(default)]
    pub english_engine: TtsEngine,
}

/// VoxCPM2 기본 CFM diffusion 단계 수.
fn default_synthesis_steps() -> i64 {
    10
}

fn default_speech_speed() -> f64 {
    1.0
}

fn default_prosody_punctuation() -> bool {
    true
}

fn default_mode() -> VoxMode {
    VoxMode::Normal
}

fn default_briefing_style() -> String {
    "explain".into()
}
fn default_briefing_enabled() -> bool {
    true
}
fn default_progress_interval_seconds() -> u64 {
    90
}
fn default_english_level() -> String {
    "B1".into()
}

fn default_english_terms() -> bool {
    true
}

fn default_shadowing_ms() -> u64 {
    1800
}

fn default_english() -> bool {
    true
}

fn default_english_voice() -> String {
    TtsEngine::VoxCpm2.voices()[0].into()
}

fn default_english_speed() -> f64 {
    0.9
}

fn default_companion_enabled() -> bool {
    true
}

fn default_long_turn_seconds() -> u64 {
    60
}

fn default_session_label() -> bool {
    true
}

fn default_earcons() -> bool {
    true
}

/// 저장된 모드보다 유효 모드가 올라간 이유. night은 올리지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeRestriction {
    Microphone,
    DoNotDisturb,
    Both,
}

impl ModeRestriction {
    pub fn sentence(&self) -> &'static str {
        match self {
            ModeRestriction::Microphone => "다른 앱이 마이크를 사용 중입니다.",
            ModeRestriction::DoNotDisturb => "방해금지가 켜져 있습니다.",
            ModeRestriction::Both => "다른 앱이 마이크를 사용 중이고 방해금지가 켜져 있습니다.",
        }
    }

    /// 훅 지침에 붙이는 짧은 표기.
    pub fn guidance_tag(&self) -> &'static str {
        match self {
            ModeRestriction::Microphone => " (mic)",
            ModeRestriction::DoNotDisturb => " (dnd)",
            ModeRestriction::Both => " (dnd, mic)",
        }
    }
}

impl Default for VoxConfiguration {
    fn default() -> Self {
        VoxConfiguration {
            mode: VoxMode::Normal,
            muted: false,
            muted_sessions: Vec::new(),
            companion_enabled: true,
            volume_ceilings: VoxConfiguration::default_volume_ceilings(),
            category_voices: HashMap::new(),
            voice_speeds: HashMap::new(),
            long_turn_seconds: default_long_turn_seconds(),
            session_label: default_session_label(),
            dnd_sync: false,
            mic_sync: false,
            team_notices: false,
            earcons: default_earcons(),
            pronunciations: HashMap::new(),
            briefing_reminder: false,
            briefing_style: default_briefing_style(),
            briefing_start: default_briefing_enabled(),
            briefing_start_always: false,
            briefing_resume: default_briefing_enabled(),
            progress_interval_seconds: default_progress_interval_seconds(),
            english_level: default_english_level(),
            english_terms: default_english_terms(),
            english_repeat: false,
            english_bilingual: false,
            shadowing_ms: default_shadowing_ms(),
            permission_relay: false,
            english: default_english(),
            english_speed: default_english_speed(),
            speech_speed: default_speech_speed(),
            english_voice: default_english_voice(),
            emotion_mode: EmotionMode::Dynamic,
            reference_audio: None,
            synthesis_steps: default_synthesis_steps(),
            prosody_punctuation: true,
            night_whisper: false,
            // 저장된 파일의 누락된 companionVoice는 기존 순환 설정이다. 새 설치에만 announcer를 쓴다.
            companion_voice: Some("announcer".into()),
            korean_engine: TtsEngine::VoxCpm2,
            english_engine: TtsEngine::VoxCpm2,
        }
    }
}

impl VoxConfiguration {
    /// 허용된 목소리 ID면 그대로, 아니면 None(세션 순환).
    pub fn fixed_companion_voice(&self) -> Option<String> {
        if self.english && self.english_voice == "rotate" {
            return None;
        }
        self.companion_voice
            .clone()
            .filter(|voice| crate::voice_catalog::VoiceCatalog::is_allowed_voice(voice))
    }

    /// 4–20이면 그대로, 아니면 기본 10.
    pub fn valid_synthesis_steps(&self) -> usize {
        if (4..=20).contains(&self.synthesis_steps) {
            self.synthesis_steps as usize
        } else {
            default_synthesis_steps() as usize
        }
    }

    /// 0.7–2.0이면 그대로, 아니면 기본 1.0.
    pub fn valid_speech_speed(&self) -> f64 {
        if self.speech_speed.is_finite() && (0.7..=2.0).contains(&self.speech_speed) {
            self.speech_speed
        } else {
            default_speech_speed()
        }
    }

    pub fn default_volume_ceilings() -> HashMap<String, f64> {
        let mut ceilings = HashMap::new();
        ceilings.insert("normal".to_string(), 1.0);
        ceilings.insert("focus".to_string(), 1.0);
        ceilings.insert("quiet".to_string(), 0.45);
        ceilings.insert("verbose".to_string(), 1.0);
        ceilings.insert("night".to_string(), 0.20);
        ceilings
    }

    /// 방해금지 연동이 켜져 있고 집중 모드가 활성이면 저장된 모드를 바꾸지 않은 채
    /// 유효 모드만 최소 quiet로 올린 사본을 돌려준다(night은 그대로).
    pub fn with_dnd(&self, dnd_active: bool) -> Self {
        let mut effective = self.clone();
        if self.dnd_sync && dnd_active && effective.mode != VoxMode::Night {
            effective.mode = VoxMode::Quiet;
        }
        effective
    }

    /// 마이크 연동이 켜져 있고 다른 앱이 마이크를 쓰는 중이면 유효 모드만 최소 quiet로 올린다(night은 그대로).
    pub fn with_mic_in_use(&self, in_use: bool) -> Self {
        let mut effective = self.clone();
        if self.mic_sync && in_use && effective.mode != VoxMode::Night {
            effective.mode = VoxMode::Quiet;
        }
        effective
    }

    /// 방해금지를 먼저, 그다음 마이크를 반영한다. 모드가 실제로 올라갔을 때만 이유를 돌려준다.
    pub fn effective_with_reason(
        &self,
        dnd_active: bool,
        mic_in_use: bool,
    ) -> (Self, Option<ModeRestriction>) {
        let stored = self.mode;
        let effective = self.with_dnd(dnd_active).with_mic_in_use(mic_in_use);
        if effective.mode == stored {
            return (effective, None);
        }
        let dnd = self.dnd_sync && dnd_active && stored != VoxMode::Night;
        let mic = self.mic_sync && mic_in_use && stored != VoxMode::Night;
        let reason = match (dnd, mic) {
            (true, true) => Some(ModeRestriction::Both),
            (true, false) => Some(ModeRestriction::DoNotDisturb),
            (false, true) => Some(ModeRestriction::Microphone),
            (false, false) => None,
        };
        (effective, reason)
    }

    /// 데몬이 발화마다 쓰는 설정 — 저장된 설정에 방해금지·마이크 사용 상태를 반영한다.
    pub fn load_effective(url: &Path, home: &Path) -> Self {
        Self::load_effective_detail(url, home).0
    }

    /// 유효 설정과, 모드가 올라갔다면 그 이유. status와 speak가 같은 문장을 쓴다.
    pub fn load_effective_detail(url: &Path, home: &Path) -> (Self, Option<ModeRestriction>) {
        let mut stored = Self::load(url);
        stored.muted_sessions = crate::session_mute::SessionMuteStore::new(
            crate::paths::VoxPaths::for_home(home).session_mute_url,
        )
        .load()
        .muted;
        let dnd_active =
            stored.dnd_sync && crate::macos_dnd::MacosDnd::is_active(home).unwrap_or(false);
        let mic_in_use =
            stored.mic_sync && crate::macos_mic::MacosMic::is_in_use().unwrap_or(false);
        stored.effective_with_reason(dnd_active, mic_in_use)
    }

    pub fn load(url: &Path) -> Self {
        Self::load_strict(url).unwrap_or_default()
    }

    /// 파일이 없으면 기본값을 돌려주고, 파일이 있는데 읽거나 JSON으로 해석하지 못하면 오류를 돌려준다.
    pub fn load_strict(url: &Path) -> Result<Self, ConfigurationCommandError> {
        let data = match std::fs::read(url) {
            Ok(data) => data,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default())
            }
            Err(error) => return Err(ConfigurationCommandError::CorruptConfig(error.to_string())),
        };
        let mut config: Self = serde_json::from_slice(&data)
            .map_err(|error| ConfigurationCommandError::CorruptConfig(error.to_string()))?;
        if config.english_voice != "rotate"
            && !crate::tts_engine::is_valid_custom_voice_id(&config.english_voice)
        {
            config.english_voice = config
                .english_engine
                .resolve_voice(&config.english_voice)
                .into();
        }
        config.companion_voice = config.companion_voice.as_deref().and_then(|voice| {
            if crate::tts_engine::is_valid_custom_voice_id(voice) {
                Some(voice.to_owned())
            } else {
                config.korean_engine.known_voice(voice).map(str::to_owned)
            }
        });
        Ok(config)
    }

    pub fn save(&self, url: &Path) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        use std::sync::atomic::{AtomicU64, Ordering};

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        let directory = url
            .parent()
            .expect("config url must have a parent directory");
        std::fs::create_dir_all(directory)?;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))?;

        let data = serde_json::to_vec_pretty(self).expect("configuration always serializes");
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(
            ".{}.{}.{counter}.tmp",
            url.file_name().unwrap().to_string_lossy(),
            std::process::id()
        ));

        // Write, fsync, and rename — clean up the temp file on any failure after creation.
        let result = (|| -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&data)?;
            file.sync_all()?;
            drop(file);
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))?;
            std::fs::rename(&temporary, url)?;
            Ok(())
        })();

        if result.is_err() {
            std::fs::remove_file(&temporary).ok();
        }
        result
    }
}

#[derive(Debug, PartialEq)]
pub enum ConfigurationCommandError {
    InvalidMode(String),
    InvalidMuteAction(String),
    InvalidCompanionAction(String),
    InvalidDndAction(String),
    InvalidMicAction(String),
    InvalidEnglishAction(String),
    InvalidEnglishSpeed(String),
    CorruptConfig(String),
    SaveFailed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum BriefingSetting {
    Style(String),
    Start(bool),
    StartAlways,
    EnglishVoice(String),
    /// `None`이면 세션마다 순환한다.
    CompanionVoice(Option<String>),
    Resume(bool),
    Progress(u64),
    Level(String),
    Terms(bool),
    Repeat(bool),
    Bilingual(bool),
    Shadowing(u64),
    EnglishEngine(TtsEngine),
    EmotionMode(EmotionMode),
    SynthesisSteps(i64),
    NightWhisper(bool),
    SpeechSpeed(f64),
    Earcons(bool),
    Reminder(bool),
    LongTurn(u64),
    SessionLabel(bool),
    TeamNotices(bool),
    PermissionRelay(bool),
}

pub struct ConfigurationCommands;

impl ConfigurationCommands {
    pub fn apply_briefing(
        setting: BriefingSetting,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        let url = VoxPaths::for_home(home).config_url;
        let mut config = VoxConfiguration::load_strict(&url)?;
        match setting {
            BriefingSetting::Style(style) => config.briefing_style = style,
            BriefingSetting::Start(on) => {
                config.briefing_start = on;
                config.briefing_start_always = false;
            }
            BriefingSetting::StartAlways => {
                config.briefing_start = true;
                config.briefing_start_always = true;
            }
            BriefingSetting::EnglishVoice(voice) => config.english_voice = voice,
            BriefingSetting::CompanionVoice(voice) => config.companion_voice = voice,
            BriefingSetting::Resume(on) => config.briefing_resume = on,
            BriefingSetting::Progress(seconds) => config.progress_interval_seconds = seconds,
            BriefingSetting::Level(level) => config.english_level = level,
            BriefingSetting::Terms(on) => config.english_terms = on,
            BriefingSetting::Repeat(on) => config.english_repeat = on,
            BriefingSetting::Bilingual(on) => config.english_bilingual = on,
            BriefingSetting::Shadowing(ms) => config.shadowing_ms = ms,
            BriefingSetting::EnglishEngine(engine) => {
                config.english_engine = engine;
            }
            BriefingSetting::EmotionMode(mode) => config.emotion_mode = mode,
            BriefingSetting::SynthesisSteps(steps) => config.synthesis_steps = steps.clamp(4, 20),
            BriefingSetting::NightWhisper(on) => config.night_whisper = on,
            BriefingSetting::Earcons(on) => config.earcons = on,
            BriefingSetting::Reminder(on) => config.briefing_reminder = on,
            BriefingSetting::LongTurn(seconds) => config.long_turn_seconds = seconds,
            BriefingSetting::SessionLabel(on) => config.session_label = on,
            BriefingSetting::TeamNotices(on) => config.team_notices = on,
            BriefingSetting::PermissionRelay(on) => config.permission_relay = on,
            BriefingSetting::SpeechSpeed(speed) => {
                if speed.is_finite() && (0.7..=2.0).contains(&speed) {
                    config.speech_speed = speed;
                }
            }
        }
        config
            .save(&url)
            .map_err(|error| ConfigurationCommandError::SaveFailed(error.to_string()))?;
        Ok(config)
    }

    pub fn apply_mode(
        raw_value: Option<&str>,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        let url = VoxPaths::for_home(home).config_url;
        let mut configuration = VoxConfiguration::load_strict(&url)?;
        let Some(raw_value) = raw_value else {
            return Ok(configuration);
        };
        let mode = VoxMode::from_str_value(raw_value)
            .ok_or_else(|| ConfigurationCommandError::InvalidMode(raw_value.to_string()))?;
        configuration.mode = mode;
        configuration
            .save(&url)
            .map_err(|error| ConfigurationCommandError::SaveFailed(error.to_string()))?;
        Ok(configuration)
    }

    pub fn apply_mute(
        raw_value: Option<&str>,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        Self::apply_toggle(
            raw_value,
            home,
            ConfigurationCommandError::InvalidMuteAction,
            |c| &mut c.muted,
        )
    }

    pub fn apply_companion(
        raw_value: Option<&str>,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        Self::apply_toggle(
            raw_value,
            home,
            ConfigurationCommandError::InvalidCompanionAction,
            |c| &mut c.companion_enabled,
        )
    }

    pub fn apply_dnd(
        raw_value: Option<&str>,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        Self::apply_toggle(
            raw_value,
            home,
            ConfigurationCommandError::InvalidDndAction,
            |c| &mut c.dnd_sync,
        )
    }

    pub fn apply_mic(
        raw_value: Option<&str>,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        Self::apply_toggle(
            raw_value,
            home,
            ConfigurationCommandError::InvalidMicAction,
            |c| &mut c.mic_sync,
        )
    }

    pub fn apply_english(
        raw_value: Option<&str>,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        Self::apply_toggle(
            raw_value,
            home,
            ConfigurationCommandError::InvalidEnglishAction,
            |c| &mut c.english,
        )
    }

    fn apply_toggle(
        raw_value: Option<&str>,
        home: &Path,
        invalid_error: fn(String) -> ConfigurationCommandError,
        field: impl FnOnce(&mut VoxConfiguration) -> &mut bool,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        let action = raw_value.unwrap_or("toggle");
        if !matches!(action, "on" | "off" | "toggle") {
            return Err(invalid_error(action.to_string()));
        }
        let url = VoxPaths::for_home(home).config_url;
        let mut configuration = VoxConfiguration::load_strict(&url)?;
        let target = field(&mut configuration);
        match action {
            "on" => *target = true,
            "off" => *target = false,
            "toggle" => *target = !*target,
            _ => unreachable!(),
        }
        configuration
            .save(&url)
            .map_err(|error| ConfigurationCommandError::SaveFailed(error.to_string()))?;
        Ok(configuration)
    }

    /// TTS 엔진이 받는 범위(0.7..=2.0)만 허용한다.
    pub fn apply_english_speed(
        raw_value: &str,
        home: &Path,
    ) -> Result<VoxConfiguration, ConfigurationCommandError> {
        let speed = raw_value
            .parse::<f64>()
            .ok()
            .filter(|speed| speed.is_finite() && (0.7..=2.0).contains(speed))
            .ok_or_else(|| ConfigurationCommandError::InvalidEnglishSpeed(raw_value.to_string()))?;
        let url = VoxPaths::for_home(home).config_url;
        let mut configuration = VoxConfiguration::load_strict(&url)?;
        configuration.english_speed = speed;
        configuration
            .save(&url)
            .map_err(|error| ConfigurationCommandError::SaveFailed(error.to_string()))?;
        Ok(configuration)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn new_install_uses_english_and_announcer_but_saved_korean_and_rotation_survive() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("config.json");
        let mut config = VoxConfiguration::load_strict(&path).unwrap();
        assert!(config.english);
        assert_eq!(config.companion_voice.as_deref(), Some("announcer"));
        config.english = false;
        config.companion_voice = None;
        config.save(&path).unwrap();
        assert_eq!(VoxConfiguration::load_strict(&path).unwrap(), config);
    }

    #[test]
    fn legacy_engines_and_voices_migrate_to_voxcpm2_and_custom_voices_survive() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("config.json");
        for name in ["supertonic", "kokoro", "qwen", "ming"] {
            let json = serde_json::json!({
                "koreanEngine": name, "englishEngine": name, "englishVoice": "af_heart",
                "companionVoice": "ryan", "englishSpeed": 0.95
            });
            std::fs::write(&path, json.to_string()).unwrap();
            let config = VoxConfiguration::load_strict(&path).unwrap();
            assert_eq!(config.korean_engine, TtsEngine::VoxCpm2);
            assert_eq!(config.english_engine, TtsEngine::VoxCpm2);
            assert_eq!(config.english_voice, "announcer");
            assert_eq!(config.companion_voice.as_deref(), Some("announcer_male"));
            assert_eq!(config.english_speed, 0.95);
        }
        std::fs::write(
            &path,
            r#"{"englishVoice":"custom:my_voice","companionVoice":"custom:anchor_ko","emotionMode":"calm"}"#,
        )
        .unwrap();
        let config = VoxConfiguration::load(&path);
        assert_eq!(config.companion_voice.as_deref(), Some("custom:anchor_ko"));
        assert_eq!(config.english_voice, "custom:my_voice");
        assert_eq!(config.emotion_mode, EmotionMode::Calm);

        std::fs::write(&path, r#"{"companionVoice":"X9"}"#).unwrap();
        let config = VoxConfiguration::load(&path);
        assert_eq!(config.companion_voice, None);
        for defaults in [
            VoxConfiguration::default(),
            serde_json::from_str("{}").unwrap(),
        ] {
            assert_eq!(defaults.korean_engine, TtsEngine::VoxCpm2);
            assert_eq!(defaults.english_engine, TtsEngine::VoxCpm2);
            assert_eq!(defaults.english_voice, "announcer");
            assert_eq!(defaults.english_speed, 0.9);
            assert_eq!(defaults.speech_speed, 1.0);
            assert_eq!(defaults.emotion_mode, EmotionMode::Dynamic);
        }
    }

    #[test]
    fn emotion_mode_steps_whisper_and_speed_persist_through_briefing_settings() {
        let home = tempfile::tempdir().unwrap();
        let apply = |setting| ConfigurationCommands::apply_briefing(setting, home.path()).unwrap();
        assert_eq!(
            apply(BriefingSetting::EmotionMode(EmotionMode::Expressive)).emotion_mode,
            EmotionMode::Expressive
        );
        assert_eq!(
            apply(BriefingSetting::SynthesisSteps(15)).synthesis_steps,
            15
        );
        assert!(apply(BriefingSetting::NightWhisper(true)).night_whisper);
        assert_eq!(
            apply(BriefingSetting::SpeechSpeed(1.15)).speech_speed,
            1.15
        );
    }

    #[test]
    fn companion_voice_is_fixed_only_for_a_known_or_custom_voice() {
        let parse = |json: &str| {
            serde_json::from_str::<VoxConfiguration>(json)
                .unwrap()
                .fixed_companion_voice()
        };
        assert_eq!(parse("{}"), None);
        assert_eq!(
            parse(r#"{"companionVoice":"announcer"}"#),
            Some("announcer".to_string())
        );
        assert_eq!(
            parse(r#"{"companionVoice":"custom:studio"}"#),
            Some("custom:studio".to_string())
        );
        assert_eq!(parse(r#"{"companionVoice":"F3"}"#), Some("F3".to_string()));
        assert_eq!(parse(r#"{"companionVoice":"X9"}"#), None);
        assert_eq!(parse(r#"{"companionVoice":""}"#), None);
    }

    #[test]
    fn synthesis_steps_default_and_clamp() {
        let default: VoxConfiguration = serde_json::from_str("{}").unwrap();
        assert_eq!(default.valid_synthesis_steps(), 10);
        assert!(default.prosody_punctuation);
        assert!(!default.night_whisper);
        let parse = |json: &str| {
            serde_json::from_str::<VoxConfiguration>(json)
                .unwrap()
                .valid_synthesis_steps()
        };
        assert_eq!(parse(r#"{"synthesisSteps":4}"#), 4);
        assert_eq!(parse(r#"{"synthesisSteps":20}"#), 20);
        assert_eq!(parse(r#"{"synthesisSteps":2}"#), 10);
        assert_eq!(parse(r#"{"synthesisSteps":25}"#), 10);
    }

    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temporary_directory() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vox-config-tests-{}", uuid_like()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn uuid_like() -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        format!("{nanos}-{counter}")
    }

    fn permissions(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn missing_and_corrupt_files_recover_to_defaults() {
        let directory = temporary_directory();
        let url = directory.join("config.json");

        assert_eq!(VoxConfiguration::load(&url), VoxConfiguration::default());
        fs::write(&url, "not-json").unwrap();
        assert_eq!(VoxConfiguration::load(&url), VoxConfiguration::default());

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn legacy_decide_enabled_key_is_ignored_on_load() {
        let directory = temporary_directory();
        let url = directory.join("config.json");
        fs::write(&url, r#"{"mode":"focus","decideEnabled":false}"#).unwrap();

        let loaded = VoxConfiguration::load(&url);
        assert_eq!(loaded.mode, VoxMode::Focus);

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn save_atomically_replaces_configuration_with_user_only_permissions() {
        let directory = temporary_directory();
        let url = directory.join("nested/config.json");

        let first = VoxConfiguration {
            mode: VoxMode::Normal,
            muted: false,
            ..Default::default()
        };
        first.save(&url).unwrap();

        let second = VoxConfiguration {
            mode: VoxMode::Night,
            muted: true,
            ..Default::default()
        };
        second.save(&url).unwrap();

        assert_eq!(VoxConfiguration::load(&url).mode, VoxMode::Night);
        assert!(VoxConfiguration::load(&url).muted);
        assert_eq!(permissions(&url), 0o600);
        assert_eq!(permissions(url.parent().unwrap()), 0o700);
        let siblings: Vec<_> = fs::read_dir(url.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(siblings, vec![std::ffi::OsString::from("config.json")]);

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn loads_swift_shaped_config_json_with_camel_case_keys() {
        let directory = temporary_directory();
        let url = directory.join("config.json");
        let swift_shaped_json = r#"{
            "mode": "focus",
            "muted": true,
            "companionEnabled": false,
            "volumeCeilings": {"normal": 1.0},
            "categoryVoices": {"work": "F3"},
            "voiceSpeeds": {"F3": 1.1}
        }"#;
        fs::write(&url, swift_shaped_json).unwrap();

        let loaded = VoxConfiguration::load(&url);

        assert_eq!(loaded.mode, VoxMode::Focus);
        assert!(loaded.muted);
        assert!(!loaded.companion_enabled);
        assert_eq!(loaded.category_voices.get("work"), Some(&"F3".to_string()));
        assert_eq!(loaded.voice_speeds.get("F3"), Some(&1.1));

        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn notice_settings_default_and_parse() {
        let defaults: VoxConfiguration = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.long_turn_seconds, 60);
        assert!(defaults.session_label);
        assert!(!defaults.team_notices);

        let custom: VoxConfiguration =
            serde_json::from_str(r#"{"longTurnSeconds": 0, "sessionLabel": false}"#).unwrap();
        assert_eq!(custom.long_turn_seconds, 0);
        assert!(!custom.session_label);
    }

    #[test]
    fn dnd_sync_defaults_off_and_raises_mode_to_quiet_only_when_active() {
        let default = VoxConfiguration::default();
        assert!(!default.dnd_sync);
        assert_eq!(
            default.with_dnd(true).mode,
            VoxMode::Normal,
            "옵트인 전에는 바꾸지 않는다"
        );

        let synced = VoxConfiguration {
            dnd_sync: true,
            ..VoxConfiguration::default()
        };
        assert_eq!(synced.with_dnd(false).mode, VoxMode::Normal);
        for (mode, expected) in [
            (VoxMode::Normal, VoxMode::Quiet),
            (VoxMode::Verbose, VoxMode::Quiet),
            (VoxMode::Focus, VoxMode::Quiet),
            (VoxMode::Quiet, VoxMode::Quiet),
            (VoxMode::Night, VoxMode::Night),
        ] {
            let configuration = VoxConfiguration {
                mode,
                dnd_sync: true,
                ..VoxConfiguration::default()
            };
            assert_eq!(configuration.with_dnd(true).mode, expected, "{mode:?}");
        }
    }

    #[test]
    fn mic_sync_defaults_off_and_raises_mode_to_quiet_while_the_mic_is_in_use() {
        let default = VoxConfiguration::default();
        assert!(!default.mic_sync);
        assert_eq!(
            default.with_mic_in_use(true).mode,
            VoxMode::Normal,
            "옵트인 전에는 바꾸지 않는다"
        );
        let synced = VoxConfiguration {
            mic_sync: true,
            ..VoxConfiguration::default()
        };
        assert_eq!(synced.with_mic_in_use(false).mode, VoxMode::Normal);
        assert_eq!(synced.with_mic_in_use(true).mode, VoxMode::Quiet);
        let night = VoxConfiguration {
            mode: VoxMode::Night,
            ..synced
        };
        assert_eq!(night.with_mic_in_use(true).mode, VoxMode::Night);
    }

    #[test]
    fn apply_mic_toggles_and_rejects_unknown_actions() {
        let directory = temporary_directory();
        let home = directory.as_path();
        assert!(
            ConfigurationCommands::apply_mic(Some("on"), home)
                .unwrap()
                .mic_sync
        );
        assert!(
            !ConfigurationCommands::apply_mic(None, home)
                .unwrap()
                .mic_sync,
            "인자 없으면 toggle"
        );
        assert_eq!(
            ConfigurationCommands::apply_mic(Some("maybe"), home),
            Err(ConfigurationCommandError::InvalidMicAction(
                "maybe".to_string()
            ))
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn apply_english_toggles_and_validates_speed() {
        let directory = temporary_directory();
        let home = directory.as_path();
        assert!(
            ConfigurationCommands::apply_english(Some("on"), home)
                .unwrap()
                .english
        );
        assert!(
            !ConfigurationCommands::apply_english(None, home)
                .unwrap()
                .english,
            "인자 없으면 toggle"
        );
        assert_eq!(
            ConfigurationCommands::apply_english(Some("maybe"), home),
            Err(ConfigurationCommandError::InvalidEnglishAction(
                "maybe".to_string()
            ))
        );
        assert_eq!(
            ConfigurationCommands::apply_english_speed("0.8", home)
                .unwrap()
                .english_speed,
            0.8
        );
        assert_eq!(
            VoxConfiguration::load(&VoxPaths::for_home(home).config_url).english_speed,
            0.8
        );
        for bad in ["0.6", "2.1", "abc", "NaN", "inf"] {
            assert_eq!(
                ConfigurationCommands::apply_english_speed(bad, home),
                Err(ConfigurationCommandError::InvalidEnglishSpeed(
                    bad.to_string()
                ))
            );
        }
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn apply_dnd_toggles_and_rejects_unknown_actions() {
        let directory = temporary_directory();
        let home = directory.as_path();
        assert!(
            ConfigurationCommands::apply_dnd(Some("on"), home)
                .unwrap()
                .dnd_sync
        );
        assert!(
            !ConfigurationCommands::apply_dnd(Some("toggle"), home)
                .unwrap()
                .dnd_sync
        );
        assert!(
            ConfigurationCommands::apply_dnd(None, home)
                .unwrap()
                .dnd_sync,
            "인자 없으면 toggle"
        );
        assert_eq!(
            ConfigurationCommands::apply_dnd(Some("maybe"), home),
            Err(ConfigurationCommandError::InvalidDndAction(
                "maybe".to_string()
            ))
        );
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn load_effective_reads_dnd_state_from_home_and_fails_open() {
        let home = temporary_directory();
        let paths = VoxPaths::for_home(&home);
        VoxConfiguration {
            dnd_sync: true,
            ..VoxConfiguration::default()
        }
        .save(&paths.config_url)
        .unwrap();

        // 방해금지 파일을 읽을 수 없으면 저장된 모드를 그대로 쓴다(fail-open).
        assert_eq!(
            VoxConfiguration::load_effective(&paths.config_url, &home).mode,
            VoxMode::Normal
        );

        let assertions = crate::macos_dnd::MacosDnd::assertions_url(&home);
        fs::create_dir_all(assertions.parent().unwrap()).unwrap();
        fs::write(&assertions, r#"{"data":[{"storeAssertionRecords":[{}]}]}"#).unwrap();
        assert_eq!(
            VoxConfiguration::load_effective(&paths.config_url, &home).mode,
            VoxMode::Quiet
        );

        // 저장된 설정 자체는 바뀌지 않는다.
        assert_eq!(
            VoxConfiguration::load(&paths.config_url).mode,
            VoxMode::Normal
        );
        let (_, reason) = VoxConfiguration::load_effective_detail(&paths.config_url, &home);
        assert_eq!(reason, Some(ModeRestriction::DoNotDisturb));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn restriction_reason_is_absent_when_the_mode_did_not_rise() {
        let focus = VoxConfiguration {
            mode: VoxMode::Focus,
            dnd_sync: true,
            mic_sync: true,
            ..Default::default()
        };
        let (effective, reason) = focus.effective_with_reason(true, true);
        assert_eq!(effective.mode, VoxMode::Quiet);
        assert_eq!(reason, Some(ModeRestriction::Both));
        assert_eq!(
            reason.unwrap().sentence(),
            "다른 앱이 마이크를 사용 중이고 방해금지가 켜져 있습니다."
        );

        let already = VoxConfiguration {
            mode: VoxMode::Quiet,
            mic_sync: true,
            ..Default::default()
        };
        assert_eq!(already.effective_with_reason(false, true).1, None);
        let night = VoxConfiguration {
            mode: VoxMode::Night,
            dnd_sync: true,
            mic_sync: true,
            ..Default::default()
        };
        assert_eq!(night.effective_with_reason(true, true).1, None);
        let mic_only = VoxConfiguration {
            mic_sync: true,
            ..Default::default()
        };
        assert_eq!(
            mic_only.effective_with_reason(false, true).1,
            Some(ModeRestriction::Microphone)
        );
    }

    #[test]
    fn earcons_default_on_and_load_missing_as_on() {
        assert!(VoxConfiguration::default().earcons);
        let directory = temporary_directory();
        let url = directory.join("config.json");
        fs::write(&url, r#"{"earcons":false}"#).unwrap();
        assert!(!VoxConfiguration::load(&url).earcons);
        fs::write(&url, "{}").unwrap();
        assert!(VoxConfiguration::load(&url).earcons);
        fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn corrupt_config_is_not_overwritten_by_apply_mute() {
        let home = temporary_directory();
        let config_url = VoxPaths::for_home(&home).config_url;
        fs::create_dir_all(config_url.parent().unwrap()).unwrap();
        let original = b"{broken-json";
        fs::write(&config_url, original).unwrap();

        let result = ConfigurationCommands::apply_mute(Some("on"), &home);
        assert!(
            matches!(result, Err(ConfigurationCommandError::CorruptConfig(_))),
            "{result:?}"
        );
        assert_eq!(fs::read(&config_url).unwrap(), original);

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn apply_mute_returns_save_failed_when_config_parent_is_not_writable() {
        use std::os::unix::fs::PermissionsExt;

        let home = temporary_directory();
        // `.vox` 위치에 일반 파일을 두면 패닉 대신 오류를 돌려준다.
        let settings_path = VoxPaths::for_home(&home).settings_directory;
        fs::write(&settings_path, b"not-a-directory").unwrap();
        let result = ConfigurationCommands::apply_mute(Some("on"), &home);
        assert!(result.is_err(), "{result:?}");

        // 읽기 전용 부모 디렉터리도 패닉 대신 SaveFailed를 돌려준다.
        fs::remove_file(&settings_path).unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(0o500)).unwrap();
        let readonly_result = ConfigurationCommands::apply_mute(Some("on"), &home);
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        // SAFETY: geteuid() takes no arguments and cannot fail.
        if unsafe { libc::geteuid() } != 0 {
            assert!(
                matches!(
                    readonly_result,
                    Err(ConfigurationCommandError::SaveFailed(_))
                ),
                "{readonly_result:?}"
            );
        }

        fs::remove_dir_all(&home).ok();
    }
}
