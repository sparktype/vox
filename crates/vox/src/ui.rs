// vox ui: xpub 스타일(민트·슬레이트 팔레트, 2패널 리스트, Gauge, 중앙 확인 모달)의 설정 TUI

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal};
use ratatui::layout::{
    Constraint::{Length, Min},
    Layout, Rect,
};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Gauge, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use vox_core::configuration::{BriefingSetting, EmotionMode};
use vox_core::diagnostics::ServiceState;
use vox_core::runtime_init::{download_ui_model, RuntimeInitError, RuntimePaths, RuntimeState};
use vox_core::tts_engine::{
    discover_custom_voices, format_bytes, TtsEngine, CUSTOM_VOICE_PREFIX, VOXCPM2_PRESETS,
};
use vox_core::{
    ConfigurationCommandError, ConfigurationCommands, VoxConfiguration, VoxMode, VoxPaths,
    VoxVersion,
};

/// xpub 프로젝트 공통 팔레트.
pub const MINT: Color = Color::Rgb(91, 220, 190);
pub const SLATE: Color = Color::Rgb(136, 156, 183);
pub const SELECTED: Color = Color::Rgb(38, 58, 76);
pub const GAUGE_BG: Color = Color::Rgb(31, 48, 65);

const MODES: [VoxMode; 5] = [
    VoxMode::Normal,
    VoxMode::Focus,
    VoxMode::Quiet,
    VoxMode::Verbose,
    VoxMode::Night,
];
const SAVE_FAILED: &str = "Save failed. Run 'vox doctor'.";
const CORRUPT: &str = "Invalid JSON in ~/.vox/config.json. Check the file.";

const STYLES: [&str; 4] = ["summary", "explain", "learn", "review"];
const LEVELS: [&str; 3] = ["A2", "B1", "B2"];
const QUALITY_STEPS: [i64; 3] = [6, 10, 15];
const PROGRESS_STEP: u64 = 10;
const PROGRESS_MAX: u64 = 600;
const SHADOWING_STEP: u64 = 100;
const SHADOWING_MAX: u64 = 5000;
/// 속도는 0.01 단위 정수로 다뤄 부동소수 오차 없이 0.05씩 움직인다.
const SPEED_STEP: i64 = 5;
const SPEED_RANGE: (i64, i64) = (70, 200);
const WIDE_BREAKPOINT: u16 = 76;
const MAX_FRAME_WIDTH: u16 = 84;
const FRAME_HEIGHT: u16 = 16;
const FRAME_HEIGHT_DOWNLOADING: u16 = 19;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Daemon,
    Basic,
    Briefing,
    Voice,
    English,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Daemon,
        Tab::Basic,
        Tab::Briefing,
        Tab::Voice,
        Tab::English,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Daemon => "Daemon",
            Tab::Basic => "General",
            Tab::Briefing => "Briefing",
            Tab::Voice => "Voice",
            Tab::English => "English",
        }
    }

    pub fn items(self) -> &'static [Item] {
        match self {
            Tab::Daemon => &[Item::Power, Item::Restart, Item::Install],
            Tab::Basic => &[
                Item::Language,
                Item::Mute,
                Item::Mode,
                Item::Companion,
                Item::NightWhisper,
                Item::Dnd,
                Item::Mic,
            ],
            Tab::Briefing => &[
                Item::BriefingStyle,
                Item::BriefingStart,
                Item::BriefingResume,
                Item::Progress,
            ],
            Tab::Voice => &[
                Item::Model,
                Item::Download,
                Item::Voice,
                Item::EmotionMode,
                Item::SpeechSpeed,
                Item::Quality,
            ],
            Tab::English => &[
                Item::EnglishVoice,
                Item::EnglishSpeed,
                Item::EnglishLevel,
                Item::Terms,
                Item::Repeat,
                Item::Bilingual,
                Item::Shadowing,
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Power,
    Restart,
    Install,
    Mute,
    Mode,
    Companion,
    NightWhisper,
    Dnd,
    Mic,
    BriefingStyle,
    BriefingStart,
    BriefingResume,
    Progress,
    Language,
    Model,
    Download,
    Voice,
    EmotionMode,
    SpeechSpeed,
    Quality,
    EnglishVoice,
    EnglishSpeed,
    EnglishLevel,
    Terms,
    Repeat,
    Bilingual,
    Shadowing,
}

impl Item {
    pub fn label(self, service: ServiceState) -> &'static str {
        match self {
            Item::Power if service.is_running() => "Stop daemon",
            Item::Power => "Start daemon",
            Item::Restart => "Restart daemon",
            Item::Install => "Install hooks & MCP",
            Item::Mute => "Mute",
            Item::Mode => "Mode",
            Item::Companion => "Companion voice",
            Item::NightWhisper => "Night whisper",
            Item::Dnd => "Do Not Disturb sync",
            Item::Mic => "Microphone sync",
            Item::BriefingStyle => "Style",
            Item::BriefingStart => "Startup briefing",
            Item::BriefingResume => "After compaction",
            Item::Progress => "Progress interval",
            Item::Language => "Language",
            Item::Model => "Voice model",
            Item::Download => "Download model",
            Item::Voice => "Speaker voice",
            Item::EmotionMode => "Emotion style",
            Item::SpeechSpeed => "Speech speed",
            Item::Quality => "Diffusion quality",
            Item::EnglishVoice => "English voice",
            Item::EnglishSpeed => "Speed",
            Item::EnglishLevel => "Level",
            Item::Terms => "Explain terms",
            Item::Repeat => "Repeat",
            Item::Bilingual => "Korean translation",
            Item::Shadowing => "Sentence pause",
        }
    }

    fn description(self, service: ServiceState) -> &'static str {
        match self {
            Item::Power if service.is_running() => "End playback and clear replay history",
            Item::Power => "Start the background speech service",
            Item::Restart => "Reload the model and clear replay history",
            Item::Install => "Wire MCP tools, hooks, and skills for agents",
            Item::Language => "Choose the spoken language (English or Korean)",
            Item::Mute => "Silence all speech output",
            Item::Mode => "Set speech detail and volume ceiling",
            Item::Companion => "Enable assistant turn-end briefings",
            Item::NightWhisper => "Use a soft whisper voice in night mode",
            Item::Dnd => "Automatically quiet speech in Do Not Disturb",
            Item::Mic => "Automatically quiet speech while a mic is active",
            Item::BriefingStyle => "Choose how the agent explains completed work",
            Item::BriefingStart => "Choose when to announce a new task",
            Item::BriefingResume => "Recap progress after context compaction",
            Item::Progress => "Minimum interval between progress updates",
            Item::Model => "Single 48kHz Korean/English streaming model",
            Item::Download => "Download and prepare VoxCPM2 (~3.23 GB)",
            Item::Voice => "Preset or custom clip in ~/.vox/voices/",
            Item::EmotionMode => "Dynamic (agent), Expressive, or Calm announcer",
            Item::SpeechSpeed => "Korean and default speaking speed (0.70x–2.00x)",
            Item::Quality => "CFM diffusion steps — higher steps improve clarity",
            Item::EnglishVoice => "Preset or custom clip in ~/.vox/voices/",
            Item::EnglishSpeed => "Set English listening playback speed",
            Item::EnglishLevel => "Set English vocabulary difficulty (A2/B1/B2)",
            Item::Terms => "Briefly define one relevant technical term",
            Item::Repeat => "Play each English sentence twice",
            Item::Bilingual => "Read Korean translation after English",
            Item::Shadowing => "Pause length between sentences for shadowing",
        }
    }

    /// 켜짐/꺼짐이 아니라 여러 값 중 하나를 고르는 항목은 ‹ › 로 감싼다.
    fn cycles(self) -> bool {
        matches!(
            self,
            Item::Mode
                | Item::Language
                | Item::BriefingStyle
                | Item::BriefingStart
                | Item::Progress
                | Item::Voice
                | Item::EmotionMode
                | Item::SpeechSpeed
                | Item::Quality
                | Item::EnglishVoice
                | Item::EnglishSpeed
                | Item::EnglishLevel
                | Item::Shadowing
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Next,
    Prev,
    NextTab,
    PrevTab,
    GoTab(usize),
    Preview,
    Activate,
    Run(Item),
    Quit,
}

pub fn action_for(key: KeyEvent) -> Option<Action> {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        return Some(Action::Quit);
    }
    Some(match key.code {
        KeyCode::Up | KeyCode::Char('k') => Action::Up,
        KeyCode::Down | KeyCode::Char('j') => Action::Down,
        KeyCode::Right | KeyCode::Char('l') => Action::Next,
        KeyCode::Enter | KeyCode::Char(' ') => Action::Activate,
        KeyCode::Left | KeyCode::Char('h') => Action::Prev,
        KeyCode::Tab => Action::NextTab,
        KeyCode::BackTab => Action::PrevTab,
        KeyCode::Char(c @ '1'..='5') => Action::GoTab(c as usize - '1' as usize),
        KeyCode::Char('p') => Action::Preview,
        KeyCode::Char('r') => Action::Run(Item::Restart),
        KeyCode::Char('i') => Action::Run(Item::Install),
        KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
        _ => return None,
    })
}

fn display_voice_name(voice: &str) -> String {
    if let Some(stem) = voice.strip_prefix(CUSTOM_VOICE_PREFIX) {
        return format!("Custom: {stem}");
    }
    if let Some(preset) = VOXCPM2_PRESETS.iter().find(|p| p.id == voice) {
        return preset.label.to_string();
    }
    voice.to_string()
}

fn quality_label(steps: usize) -> String {
    match steps {
        0..=7 => format!("Fast ({steps})"),
        8..=12 => format!("Balanced ({steps})"),
        _ => format!("High ({steps})"),
    }
}

/// 중앙 확인 모달(xpub 스타일). `confirm_yes`는 "Yes (y)" 버튼 강조 여부.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadPrompt {
    pub engine: TtsEngine,
    pub detail: String,
    pub confirm_yes: bool,
}

pub struct QuickSettings {
    pub tab: usize,
    pub selected: usize,
    pub config: VoxConfiguration,
    pub message: Option<String>,
    pub message_is_error: bool,
    pub confirm_download: Option<DownloadPrompt>,
    home: PathBuf,
    downloading: Option<(TtsEngine, std::time::Instant)>,
}

impl QuickSettings {
    pub fn load(home: &Path) -> Self {
        // 깨진 파일을 기본값으로 조용히 보여 주지 않도록 엄격하게 읽는다.
        let loaded = VoxConfiguration::load_strict(&VoxPaths::for_home(home).config_url);
        let is_err = loaded.is_err();
        Self {
            tab: 0,
            selected: 0,
            message: is_err.then(|| CORRUPT.to_string()),
            message_is_error: is_err,
            confirm_download: None,
            config: loaded.unwrap_or_default(),
            home: home.to_path_buf(),
            downloading: None,
        }
    }

    pub fn current_tab(&self) -> Tab {
        Tab::ALL[self.tab]
    }

    pub fn item(&self) -> Item {
        self.current_tab().items()[self.selected]
    }

    pub fn value_text(&self, item: Item) -> String {
        let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();
        let c = &self.config;
        match item {
            Item::Power | Item::Restart | Item::Install => "Enter".into(),
            Item::Mute => on_off(c.muted),
            Item::Mode => c.mode.as_str().to_string(),
            Item::Companion => on_off(c.companion_enabled),
            Item::NightWhisper => on_off(c.night_whisper),
            Item::Dnd => on_off(c.dnd_sync),
            Item::Mic => on_off(c.mic_sync),
            Item::BriefingStyle => c.briefing_style.clone(),
            Item::BriefingStart => match (c.briefing_start, c.briefing_start_always) {
                (true, true) => "Always",
                (true, false) => "Complex tasks",
                (false, _) => "Off",
            }
            .to_string(),
            Item::BriefingResume => on_off(c.briefing_resume),
            Item::Progress => match c.progress_interval_seconds {
                0 => "Off".to_string(),
                seconds => format!("{seconds}s"),
            },
            Item::Language => if c.english { "English" } else { "Korean" }.into(),
            Item::Model => "VoxCPM2 · 48kHz".into(),
            Item::Download => {
                let engine = TtsEngine::VoxCpm2;
                let status = if self.active_model() == Some(engine) {
                    "Downloading"
                } else if self.ready(engine) {
                    "Ready"
                } else if engine.model_ready(&self.home) {
                    "Setup needed"
                } else {
                    "Press Enter"
                };
                format!("{status} · {}", engine.download_size())
            }
            Item::Voice => c
                .companion_voice
                .as_deref()
                .map(display_voice_name)
                .unwrap_or_else(|| "Rotate".to_string()),
            Item::EmotionMode => c.emotion_mode.label().to_string(),
            Item::SpeechSpeed => format!("{:.2}×", c.valid_speech_speed()),
            Item::Quality => quality_label(c.valid_synthesis_steps()),
            Item::EnglishVoice => match c.english_voice.as_str() {
                "rotate" => "Rotate".to_string(),
                voice => display_voice_name(voice),
            },
            Item::EnglishSpeed => format!("{:.2}×", c.english_speed),
            Item::EnglishLevel => c.english_level.clone(),
            Item::Terms => on_off(c.english_terms),
            Item::Repeat => on_off(c.english_repeat),
            Item::Bilingual => on_off(c.english_bilingual),
            Item::Shadowing => format!("{}ms", c.shadowing_ms),
        }
    }

    fn active_model(&self) -> Option<TtsEngine> {
        self.downloading.map(|(target, _)| target)
    }

    fn runtime_ready(&self) -> bool {
        RuntimeState::inspect(&RuntimePaths::for_home(&self.home)).healthy()
    }

    fn ready(&self, engine: TtsEngine) -> bool {
        engine.model_ready(&self.home) && self.runtime_ready()
    }

    pub fn request_download(&mut self) -> Option<TtsEngine> {
        let engine = TtsEngine::VoxCpm2;
        let name = engine.label();
        if self.ready(engine) {
            self.set_notice(format!("{name} is already installed."), false);
            return None;
        }
        let detail = if self.runtime_ready() {
            format!(
                "Download {name} ({}) from Hugging Face",
                engine.download_size()
            )
        } else {
            format!(
                "Set up Python runtime + {name} ({})",
                engine.download_size()
            )
        };
        self.confirm_download = Some(DownloadPrompt {
            engine,
            detail,
            confirm_yes: false,
        });
        Some(engine)
    }

    /// 확인 모달의 키 입력을 처리한다. `Some(engine)`을 돌려주면 즉시 다운로드를 시작한다.
    pub fn handle_download_prompt(&mut self, key: KeyEvent) -> Option<TtsEngine> {
        let prompt = self.confirm_download.as_mut()?;
        match key.code {
            KeyCode::Char('y' | 'Y') => {
                let engine = prompt.engine;
                self.confirm_download = None;
                Some(engine)
            }
            KeyCode::Enter => {
                let start = prompt.confirm_yes;
                let engine = prompt.engine;
                self.confirm_download = None;
                start.then_some(engine)
            }
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Char('h' | 'l') => {
                prompt.confirm_yes = !prompt.confirm_yes;
                None
            }
            KeyCode::Char('n' | 'N' | 'q') | KeyCode::Esc => {
                self.confirm_download = None;
                None
            }
            _ => None,
        }
    }

    fn set_notice(&mut self, text: String, is_error: bool) {
        self.message = Some(text);
        self.message_is_error = is_error;
    }

    fn preview_english(&self) -> bool {
        match self.current_tab() {
            Tab::English => true,
            Tab::Voice => false,
            _ => self.config.english,
        }
    }

    fn hint(&self, item: Item, service: ServiceState) -> &'static str {
        match item {
            Item::Voice => match self.config.companion_voice.as_deref() {
                Some(v) if v.starts_with(CUSTOM_VOICE_PREFIX) => {
                    "Cloned reference clip (~/.vox/voices) · p to preview"
                }
                Some(v) => TtsEngine::preset(v).description,
                None => "Rotate voice per session · p to preview",
            },
            Item::EnglishVoice => match self.config.english_voice.as_str() {
                "rotate" => "Rotate voice per session · p to preview",
                v if v.starts_with(CUSTOM_VOICE_PREFIX) => {
                    "Cloned reference clip (~/.vox/voices) · p to preview"
                }
                v => TtsEngine::preset(v).description,
            },
            _ => item.description(service),
        }
    }

    pub fn preview_voice(&self) -> String {
        let c = &self.config;
        if self.preview_english() {
            match c.english_voice.as_str() {
                "rotate" => TtsEngine::VoxCpm2.voices()[0].to_string(),
                voice => voice.to_string(),
            }
        } else {
            c.companion_voice
                .clone()
                .unwrap_or_else(|| TtsEngine::VoxCpm2.voices()[0].to_string())
        }
    }

    fn available_voices(&self) -> Vec<String> {
        let mut voices: Vec<String> = TtsEngine::VoxCpm2
            .voices()
            .iter()
            .map(|v| (*v).to_string())
            .collect();
        voices.extend(discover_custom_voices(&self.home));
        voices
    }

    /// 화면을 계속 띄울지 돌려준다(Quit이면 false).
    pub fn apply(&mut self, action: Action) -> bool {
        let len = self.current_tab().items().len();
        let tabs = Tab::ALL.len();
        match action {
            Action::Quit => return false,
            Action::Up => self.selected = (self.selected + len - 1) % len,
            Action::Down => self.selected = (self.selected + 1) % len,
            Action::Activate | Action::Next => self.change(true),
            Action::Prev => self.change(false),
            Action::NextTab => self.go_tab((self.tab + 1) % tabs),
            Action::PrevTab => self.go_tab((self.tab + tabs - 1) % tabs),
            Action::GoTab(tab) if tab < tabs => self.go_tab(tab),
            Action::GoTab(_) | Action::Preview | Action::Run(_) => {}
        }
        true
    }

    fn go_tab(&mut self, tab: usize) {
        self.tab = tab;
        self.selected = 0;
    }

    fn change(&mut self, forward: bool) {
        let home = self.home.as_path();
        let toggle = Some("toggle");
        let c = &self.config;
        let briefing = |setting| ConfigurationCommands::apply_briefing(setting, home);
        let cycle = |values: &[&str], current: &str| {
            let at = values.iter().position(|v| *v == current).unwrap_or(0);
            values[step(at, values.len(), forward)].to_string()
        };
        let nudge = |value: u64, by: u64, max: u64| {
            if forward {
                (value + by).min(max)
            } else {
                value.saturating_sub(by)
            }
        };
        let result = match self.item() {
            Item::Power | Item::Restart | Item::Install | Item::Download | Item::Model => return,
            Item::Mute => ConfigurationCommands::apply_mute(toggle, home),
            Item::Companion => ConfigurationCommands::apply_companion(toggle, home),
            Item::NightWhisper => briefing(BriefingSetting::NightWhisper(!c.night_whisper)),
            Item::Language => ConfigurationCommands::apply_english(toggle, home),
            Item::Dnd => ConfigurationCommands::apply_dnd(toggle, home),
            Item::Mic => ConfigurationCommands::apply_mic(toggle, home),
            Item::Mode => {
                let at = MODES.iter().position(|m| *m == c.mode).unwrap_or(0);
                let next = MODES[step(at, MODES.len(), forward)];
                ConfigurationCommands::apply_mode(Some(next.as_str()), home)
            }
            Item::BriefingStyle => {
                briefing(BriefingSetting::Style(cycle(&STYLES, &c.briefing_style)))
            }
            Item::BriefingStart => {
                // 매번 → 복잡한 작업 → 꺼짐 순서로 돈다.
                let at = match (c.briefing_start, c.briefing_start_always) {
                    (true, true) => 0,
                    (true, false) => 1,
                    (false, _) => 2,
                };
                briefing(match step(at, 3, forward) {
                    0 => BriefingSetting::StartAlways,
                    1 => BriefingSetting::Start(true),
                    _ => BriefingSetting::Start(false),
                })
            }
            Item::BriefingResume => briefing(BriefingSetting::Resume(!c.briefing_resume)),
            Item::Progress => briefing(BriefingSetting::Progress(nudge(
                c.progress_interval_seconds,
                PROGRESS_STEP,
                PROGRESS_MAX,
            ))),
            Item::Voice => {
                // 0번은 세션마다 순환(None), 그 뒤는 내장 프리셋 + ~/.vox/voices/ 커스텀 음성.
                let mut choices: Vec<Option<String>> = vec![None];
                choices.extend(self.available_voices().into_iter().map(Some));
                let at = choices
                    .iter()
                    .position(|v| *v == c.companion_voice)
                    .unwrap_or(0);
                let next = choices[step(at, choices.len(), forward)].clone();
                briefing(BriefingSetting::CompanionVoice(next))
            }
            Item::EmotionMode => {
                let at = EmotionMode::ALL
                    .iter()
                    .position(|m| *m == c.emotion_mode)
                    .unwrap_or(0);
                let next = EmotionMode::ALL[step(at, EmotionMode::ALL.len(), forward)];
                briefing(BriefingSetting::EmotionMode(next))
            }
            Item::SpeechSpeed => {
                let hundredths = (c.valid_speech_speed() * 100.0).round() as i64;
                let delta = if forward { SPEED_STEP } else { -SPEED_STEP };
                let next = (hundredths + delta).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
                briefing(BriefingSetting::SpeechSpeed(next as f64 / 100.0))
            }
            Item::Quality => {
                let current = c.valid_synthesis_steps() as i64;
                let at = QUALITY_STEPS
                    .iter()
                    .position(|&s| s == current)
                    .unwrap_or(1);
                let next = QUALITY_STEPS[step(at, QUALITY_STEPS.len(), forward)];
                briefing(BriefingSetting::SynthesisSteps(next))
            }
            Item::EnglishVoice => {
                let mut choices = vec!["rotate".to_string()];
                choices.extend(self.available_voices());
                let at = choices
                    .iter()
                    .position(|v| *v == c.english_voice)
                    .unwrap_or(0);
                let next = choices[step(at, choices.len(), forward)].clone();
                briefing(BriefingSetting::EnglishVoice(next))
            }
            Item::EnglishSpeed => {
                let hundredths = (c.english_speed * 100.0).round() as i64;
                let delta = if forward { SPEED_STEP } else { -SPEED_STEP };
                let next = (hundredths + delta).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
                ConfigurationCommands::apply_english_speed(
                    &format!("{:.2}", next as f64 / 100.0),
                    home,
                )
            }
            Item::EnglishLevel => {
                briefing(BriefingSetting::Level(cycle(&LEVELS, &c.english_level)))
            }
            Item::Terms => briefing(BriefingSetting::Terms(!c.english_terms)),
            Item::Repeat => briefing(BriefingSetting::Repeat(!c.english_repeat)),
            Item::Bilingual => briefing(BriefingSetting::Bilingual(!c.english_bilingual)),
            Item::Shadowing => briefing(BriefingSetting::Shadowing(nudge(
                c.shadowing_ms,
                SHADOWING_STEP,
                SHADOWING_MAX,
            ))),
        };
        match result {
            Ok(config) => {
                self.config = config;
                self.message = None;
                self.message_is_error = false;
            }
            Err(ConfigurationCommandError::CorruptConfig(_)) => {
                self.set_notice(CORRUPT.to_string(), true)
            }
            Err(_) => self.set_notice(SAVE_FAILED.to_string(), true),
        }
    }
}

fn step(at: usize, len: usize, forward: bool) -> usize {
    if forward {
        (at + 1) % len
    } else {
        (at + len - 1) % len
    }
}

pub type Preview = fn(&Path, String, bool) -> Result<(), &'static str>;
/// 결과를 터미널에 직접 출력하는 기존 CLI 명령.
pub type Command = fn(&Path) -> i32;

pub struct Commands {
    pub start: Command,
    pub restart: Command,
    pub stop: Command,
    pub install: Command,
}

impl Commands {
    fn resolve(
        &self,
        action: Action,
        selected: Item,
        service: ServiceState,
    ) -> Option<(&'static str, Command)> {
        let item = match action {
            Action::Activate => selected,
            Action::Run(item) => item,
            _ => return None,
        };
        Some(match item {
            Item::Power if !service.is_running() => ("Start the vox daemon? [y/N] ", self.start),
            Item::Restart => (RESTART_PROMPT, self.restart),
            Item::Power => (
                "Stopping ends playback and clears replay history. Stop the daemon? [y/N] ",
                self.stop,
            ),
            Item::Install => (INSTALL_PROMPT, self.install),
            _ => return None,
        })
    }
}

const RESTART_PROMPT: &str =
    "Restarting ends playback and clears replay history. Restart the daemon? [y/N] ";
const INSTALL_PROMPT: &str = "Reinstall vox hooks and MCP for Claude, Codex and Grok? [y/N] ";

fn prepare_model(home: &Path, engine: TtsEngine) -> (String, bool) {
    match download_ui_model(home, engine, &vox_core::LiveRuntimeCommands, &|_| {}) {
        Ok(()) => (
            format!("{} ready. Press r to restart and load it.", engine.label()),
            false,
        ),
        Err(error) => {
            let (component, code) = error.record_parts();
            let _ = vox_core::Diagnostics::new(home).record_error(component, code, &error.detail());
            let text = match error {
                RuntimeInitError::UvMissing => {
                    "Missing uv. Run 'brew install uv' and retry.".into()
                }
                RuntimeInitError::DiskSpace { needed, .. } => format!(
                    "Not enough space. Need {:.1} GiB.",
                    needed as f64 / 1073741824.0
                ),
                _ => format!("Failed: {}. Run 'vox doctor'.", error.code()),
            };
            (text, true)
        }
    }
}

/// `status`는 그릴 때마다 불러 설정을 바꾼 뒤에도 상단 상태가 맞게 한다.
pub fn run(
    home: &Path,
    status: impl Fn(Option<TtsEngine>) -> (ServiceState, Vec<(&'static str, String)>),
    preview: Preview,
    commands: Commands,
) -> i32 {
    if !std::io::stdout().is_terminal() {
        eprintln!("Run 'vox ui' in a terminal.");
        return 1;
    }
    let mut state = QuickSettings::load(home);
    // init은 패닉 훅까지 걸어 패닉 때도 터미널을 되돌린다.
    let mut terminal = ratatui::init();
    let mut job: Option<std::thread::JoinHandle<(String, bool)>> = None;
    let result = loop {
        if job.as_ref().is_some_and(|handle| handle.is_finished()) {
            state.downloading = None;
            let (text, is_error) = job
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| ("Download failed.".into(), true));
            state.set_notice(text, is_error);
        }
        let (service, rows) = status(state.active_model());
        if let Err(error) = terminal.draw(|frame| draw(frame, &state, service, &rows)) {
            break Err(error);
        }
        let poll = if job.is_some() {
            std::time::Duration::from_millis(250)
        } else {
            std::time::Duration::from_secs(2)
        };
        match event::poll(poll) {
            Ok(false) => continue,
            Ok(true) => {}
            Err(error) => break Err(error),
        }
        let key = match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => key,
            Ok(_) => continue,
            Err(error) => break Err(error),
        };
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            break Ok(());
        }
        if state.confirm_download.is_some() {
            if let Some(engine) = state.handle_download_prompt(key) {
                let home = home.to_owned();
                state.downloading = Some((engine, std::time::Instant::now()));
                state.message = None;
                state.message_is_error = false;
                job = Some(std::thread::spawn(move || prepare_model(&home, engine)));
            }
            continue;
        }
        let Some(action) = action_for(key) else {
            continue;
        };
        if job.is_some() {
            if matches!(
                action,
                Action::Up | Action::Down | Action::NextTab | Action::PrevTab | Action::GoTab(_)
            ) {
                state.apply(action);
            }
            continue;
        }
        if action == Action::Activate && state.item() == Item::Download {
            state.request_download();
            continue;
        }
        if state.message.as_deref() != Some(CORRUPT) {
            state.message = None;
            state.message_is_error = false;
        }
        if action == Action::Preview {
            match preview(home, state.preview_voice(), state.preview_english()) {
                Ok(()) => state.set_notice(
                    format!(
                        "Previewing {} ({})...",
                        display_voice_name(&state.preview_voice()),
                        if state.preview_english() {
                            "English"
                        } else {
                            "Korean"
                        }
                    ),
                    false,
                ),
                Err(error) => state.set_notice(error.to_string(), true),
            }
        }
        if let Some((prompt, command)) = commands.resolve(action, state.item(), service) {
            if let Err(error) = run_outside(&mut terminal, home, prompt, command) {
                break Err(error);
            }
        } else if !state.apply(action) {
            break Ok(());
        }
    };
    ratatui::restore();
    match result {
        Ok(()) => 0,
        Err(_) => {
            eprintln!("Unable to display the interface.");
            1
        }
    }
}

/// 박스 화면을 잠시 내려 확인을 받고 기존 명령의 출력을 그대로 보여 준 뒤 돌아온다.
fn run_outside(
    terminal: &mut ratatui::DefaultTerminal,
    home: &Path,
    prompt: &str,
    command: Command,
) -> std::io::Result<()> {
    ratatui::restore();
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    if matches!(answer.trim(), "y" | "Y" | "yes") {
        command(home);
    } else {
        println!("Canceled.");
    }
    print!("Press Enter to return.");
    std::io::stdout().flush()?;
    std::io::stdin().read_line(&mut answer)?;
    // init을 다시 부르면 패닉 훅이 겹치므로 raw 모드와 대체 화면만 되살린다.
    terminal::enable_raw_mode()?;
    execute!(std::io::stdout(), terminal::EnterAlternateScreen)?;
    terminal.clear()
}

fn indicator(state: ServiceState) -> Span<'static> {
    match state {
        ServiceState::On => "● On".fg(MINT).bold(),
        ServiceState::Off => "○ Off".fg(SLATE).bold(),
        ServiceState::Warning { .. } => "▲ Check".yellow().bold(),
    }
}

/// 좁은 줄 끝에서 글자가 겹치지 않도록 한 칸의 여유를 둔다(xpub `wrap_area`).
fn wrap_area(area: Rect) -> Rect {
    Rect {
        width: area.width.saturating_sub(1),
        ..area
    }
}

/// 터미널 상하좌우 가운데에 모이는 컴팩트 프레임 영역(xpub `setup::frame` 스타일).
fn centered_area(screen: Rect, downloading: bool) -> Rect {
    let target_height = if downloading {
        FRAME_HEIGHT_DOWNLOADING
    } else {
        FRAME_HEIGHT
    };
    let width = screen.width.min(MAX_FRAME_WIDTH);
    let height = screen.height.min(target_height);
    Rect {
        x: screen.x + (screen.width - width) / 2,
        y: screen.y + (screen.height - height) / 2,
        width,
        height,
    }
}

pub fn draw(
    frame: &mut Frame,
    state: &QuickSettings,
    service: ServiceState,
    status: &[(&str, String)],
) {
    let screen = frame.area();
    if screen.width < 36 || screen.height < 10 {
        frame.render_widget(
            Paragraph::new("vox · q Quit\nResize terminal (min 36×10).")
                .fg(SLATE)
                .wrap(Wrap { trim: true }),
            screen,
        );
        return;
    }

    let downloading = state.downloading.is_some();
    let area = centered_area(screen, downloading);
    let [header, subheader, body, progress, details, hints] = Layout::vertical([
        Length(1),
        Length(1),
        Min(5),
        Length(if downloading { 3 } else { 0 }),
        Length(2),
        Length(2),
    ])
    .areas(area);

    draw_header(frame, header, subheader, service, status);

    let wide = body.width >= WIDE_BREAKPOINT;
    if wide {
        let [left, right] = Layout::horizontal([Length(20), Min(40)]).areas(body);
        draw_sections(frame, left, state);
        draw_items(frame, right, state, service);
    } else {
        let [tab_area, list_area] = Layout::vertical([Length(1), Min(4)]).areas(body);
        draw_compact_tabs(frame, tab_area, state);
        draw_items(frame, list_area, state, service);
    }

    if let Some((engine, start)) = state.downloading {
        draw_progress_gauge(frame, progress, state, engine, start);
    }

    draw_details(frame, details, state, service);
    draw_hints(frame, hints, state);

    if let Some(prompt) = &state.confirm_download {
        draw_download_prompt(frame, screen, prompt);
    }
}

fn draw_header(
    frame: &mut Frame,
    header: Rect,
    subheader: Rect,
    service: ServiceState,
    status: &[(&str, String)],
) {
    let find = |key: &str| {
        status
            .iter()
            .find(|(label, _)| *label == key)
            .map(|(_, value)| value.as_str())
    };
    let daemon_detail = find("Daemon").unwrap_or("");
    let mut head_spans = vec![
        " vox ".black().bg(MINT).bold(),
        format!("  {}   ", VoxVersion::CURRENT).bold(),
        indicator(service),
    ];
    if !daemon_detail.is_empty() {
        head_spans.push(" · ".fg(SLATE));
        head_spans.push(daemon_detail.fg(SLATE));
    }
    frame.render_widget(Line::from(head_spans), header);

    let model = find("Model").unwrap_or("VoxCPM2 · 48kHz");
    let latency = find("First audio");
    let model_span = if model.contains("Ready") {
        format!(" {model}").fg(MINT)
    } else if model.contains("Downloading") {
        format!(" {model}").yellow()
    } else {
        format!(" {model}").fg(SLATE)
    };
    let mut sub_spans = vec![model_span];
    if let Some(latency) = latency {
        sub_spans.push("  ·  First audio: ".fg(SLATE));
        sub_spans.push(latency.fg(SLATE));
    }
    frame.render_widget(Line::from(sub_spans), subheader);
}

fn draw_sections(frame: &mut Frame, area: Rect, state: &QuickSettings) {
    let rows: Vec<ListItem> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let num = format!("{} ", index + 1).fg(SLATE);
            let name = if index == state.tab {
                tab.title().fg(MINT).bold()
            } else {
                tab.title().into()
            };
            ListItem::new(Line::from(vec![num, name]))
        })
        .collect();
    let list = List::new(rows)
        .block(
            Block::bordered()
                .border_style(SLATE)
                .title(format!(" Sections · {} ", Tab::ALL.len())),
        )
        .highlight_style(Style::default().bg(SELECTED).bold())
        .highlight_symbol("▌ ");
    let mut list_state = ListState::default().with_selected(Some(state.tab));
    frame.render_stateful_widget(list, area, &mut list_state);
}

fn draw_compact_tabs(frame: &mut Frame, area: Rect, state: &QuickSettings) {
    let very_narrow = area.width < 54;
    let spans: Vec<Span> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            if index == state.tab {
                if very_narrow {
                    format!(" {} {} ", index + 1, tab.title())
                        .black()
                        .bg(MINT)
                        .bold()
                } else {
                    format!(" {} ", tab.title()).black().bg(MINT).bold()
                }
            } else if very_narrow {
                format!(" {} ", index + 1).fg(SLATE)
            } else {
                format!(" {} ", tab.title()).fg(SLATE)
            }
        })
        .collect();
    frame.render_widget(Line::from(spans), area);
}

fn styled_value(item: Item, raw: String) -> Span<'static> {
    match raw.as_str() {
        "On" => "● On".fg(MINT).bold(),
        "Off" => "○ Off".fg(SLATE),
        "Enter" => "Enter ↵".fg(SLATE),
        _ if item.cycles() => format!("‹ {raw} ›").fg(MINT),
        _ if raw.starts_with("Ready") => raw.fg(MINT),
        _ if raw.starts_with("Downloading") => raw.yellow(),
        _ => raw.fg(MINT),
    }
}

fn draw_items(frame: &mut Frame, area: Rect, state: &QuickSettings, service: ServiceState) {
    let tab = state.current_tab();
    let items = tab.items();
    // 테두리(2) + highlight_symbol("▌ ", 2) + 좌우 여백(2) 제외.
    let inner_width = usize::from(area.width).saturating_sub(6);
    let rows: Vec<ListItem> = items
        .iter()
        .map(|&item| {
            let label = item.label(service);
            let value = styled_value(item, state.value_text(item));
            let used = Line::from(label).width() + value.width();
            let gap = " ".repeat(inner_width.saturating_sub(used).max(1));
            ListItem::new(Line::from(vec![
                label.into(),
                gap.into(),
                value,
                " ".into(),
            ]))
        })
        .collect();

    let list = List::new(rows)
        .block(
            Block::bordered()
                .border_style(MINT)
                .title(format!(" {} · {} ", tab.title(), items.len()).bold()),
        )
        .highlight_style(Style::default().bg(SELECTED).bold())
        .highlight_symbol("▌ ");
    let mut list_state = ListState::default().with_selected(Some(state.selected));
    frame.render_stateful_widget(list, area, &mut list_state);
}

fn draw_progress_gauge(
    frame: &mut Frame,
    area: Rect,
    state: &QuickSettings,
    engine: TtsEngine,
    start: std::time::Instant,
) {
    let bytes = engine.downloaded_bytes(&state.home);
    let total = engine.model().snapshot_bytes.max(1);
    let ratio = (bytes as f64 / total as f64).min(0.99);
    let title = format!(
        " {} · {} / {} · {}s elapsed ",
        engine.label(),
        format_bytes(bytes),
        engine.download_size(),
        start.elapsed().as_secs()
    );
    frame.render_widget(
        Gauge::default()
            .block(Block::bordered().border_style(SLATE).title(title))
            .gauge_style(Style::default().fg(MINT).bg(GAUGE_BG))
            .ratio(ratio)
            .use_unicode(true)
            .label(format!("{:.1}%", ratio * 100.0)),
        area,
    );
}

fn draw_details(frame: &mut Frame, area: Rect, state: &QuickSettings, service: ServiceState) {
    let line = if let Some(message) = &state.message {
        let styled = if state.message_is_error {
            format!(" {message}").red()
        } else {
            format!(" {message}").fg(MINT)
        };
        Line::from(styled)
    } else {
        Line::from(format!(" {}", state.hint(state.item(), service)).fg(MINT))
    };
    frame.render_widget(
        Paragraph::new(line).wrap(Wrap { trim: true }),
        wrap_area(area),
    );
}

fn draw_hints(frame: &mut Frame, area: Rect, state: &QuickSettings) {
    let text = if state.confirm_download.is_some() {
        " y Yes   n No   ←→ Select   Enter Confirm\n Esc Cancel"
    } else if state.downloading.is_some() {
        " ↑↓ Move   Tab/1–5 Browse sections while downloading\n Ctrl+C Quit"
    } else {
        " ↑↓ Move   ←→ Change   Enter Select   Tab/1–5 Section\n p Preview   r Restart   i Install   q Quit"
    };
    frame.render_widget(Paragraph::new(text).bold(), area);
}

fn draw_download_prompt(frame: &mut Frame, screen: Rect, prompt: &DownloadPrompt) {
    let width = screen.width.min(58);
    let height = 9.min(screen.height);
    let area = Rect {
        x: screen.x + (screen.width - width) / 2,
        y: screen.y + (screen.height - height) / 2,
        width,
        height,
    };
    let button = |label: &'static str, on: bool| {
        if on {
            label.black().bg(MINT).bold()
        } else {
            label.fg(SLATE)
        }
    };
    let block = Block::bordered()
        .border_style(MINT)
        .title(format!(" Download {}? ", prompt.engine.label()).bold());
    let inner = block.inner(area);
    let [_, detail, repo, note, _, buttons] = Layout::vertical([Length(1); 6]).areas(inner);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    frame.render_widget(Line::from(format!(" {}", prompt.detail)).bold(), detail);
    frame.render_widget(
        Line::from(format!(" {}", prompt.engine.model().repo)).fg(SLATE),
        repo,
    );
    frame.render_widget(
        Line::from(" Downloads from Hugging Face · restart after ready").yellow(),
        note,
    );
    frame.render_widget(
        Line::from(vec![
            button("  Yes (y)  ", prompt.confirm_yes),
            "   ".into(),
            button("  No (n)  ", !prompt.confirm_yes),
        ])
        .centered(),
        buttons,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use vox_core::{VoxConfiguration, VoxPaths};

    fn state_at(home: &Path, item: Item) -> QuickSettings {
        let mut state = QuickSettings::load(home);
        state.tab = Tab::ALL
            .iter()
            .position(|t| t.items().contains(&item))
            .unwrap();
        state.selected = Tab::ALL[state.tab]
            .items()
            .iter()
            .position(|i| *i == item)
            .unwrap();
        state
    }

    fn saved(home: &Path) -> VoxConfiguration {
        VoxConfiguration::load(&VoxPaths::for_home(home).config_url)
    }

    fn set(home: &Path, setting: BriefingSetting) {
        ConfigurationCommands::apply_briefing(setting, home).unwrap();
    }

    fn write_broken(home: &Path) {
        let url = VoxPaths::for_home(home).config_url;
        std::fs::create_dir_all(url.parent().unwrap()).unwrap();
        std::fs::write(&url, "{").unwrap();
    }

    fn render_at(state: &QuickSettings, width: u16, height: u16) -> ratatui::buffer::Buffer {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
        let rows = vec![
            ("Daemon", "Running · Socket OK".to_string()),
            ("Model", "VoxCPM2 · Ready · 3.23 GB".to_string()),
            ("First audio", "p50 0.8s · p95 1.4s (n=4)".to_string()),
        ];
        terminal
            .draw(|f| draw(f, state, ServiceState::On, &rows))
            .unwrap();
        terminal.backend().buffer().clone()
    }

    fn render(state: &QuickSettings) -> ratatui::buffer::Buffer {
        render_at(state, 84, 20)
    }

    fn row_text(buffer: &ratatui::buffer::Buffer, y: u16) -> String {
        let mut text = String::new();
        let mut x = 0;
        while x < buffer.area.width {
            let symbol = buffer[(x, y)].symbol();
            text.push_str(symbol);
            x += Line::from(symbol).width().max(1) as u16;
        }
        text
    }

    fn all_text(buffer: &ratatui::buffer::Buffer) -> String {
        (0..buffer.area.height)
            .map(|y| row_text(buffer, y))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn render_tab(tab: usize) -> ratatui::buffer::Buffer {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.apply(Action::GoTab(tab));
        render(&state)
    }

    #[test]
    fn renders_xpub_style_header_two_pane_layout_and_palette() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.apply(Action::GoTab(3)); // Voice tab
        let buffer = render_at(&state, 120, 36);
        let text = all_text(&buffer);
        let area = centered_area(Rect::new(0, 0, 120, 36), false);
        assert_eq!(area, Rect::new(18, 10, 84, 16));
        // 위·아래 여백이 비어 있고 UI가 가운데에 모인다.
        assert!(row_text(&buffer, 0).trim().is_empty());
        assert!(row_text(&buffer, area.y - 1).trim().is_empty());
        assert!(row_text(&buffer, area.y + area.height).trim().is_empty());
        assert!(row_text(&buffer, 35).trim().is_empty());
        // xpub 브랜드 배지(검정 글자 + MINT 배경)가 가운데 프레임 좌상단에 위치한다.
        assert_eq!(buffer[(area.x + 1, area.y)].symbol(), "v");
        assert_eq!(buffer[(area.x + 1, area.y)].bg, MINT);
        assert_eq!(buffer[(area.x + 1, area.y)].fg, Color::Black);
        // 하단 키 안내도 바닥(35)이 아니라 가운데 프레임 마지막 줄에 붙는다.
        assert!(row_text(&buffer, area.y + area.height - 1).contains("q Quit"));
        for needle in [
            "vox",
            "● On",
            "Running · Socket OK",
            "VoxCPM2 · Ready · 3.23 GB",
            "Sections · 5",
            "Voice · 6",
            "▌ ",
            "p Preview",
            "r Restart",
            "i Install",
            "q Quit",
        ] {
            assert!(text.contains(needle), "{needle} missing:\n{text}");
        }
    }

    #[test]
    fn daemon_commands_require_activation_and_use_existing_handlers() {
        let commands = Commands {
            start: |_| 1,
            restart: |_| 2,
            stop: |_| 3,
            install: |_| 4,
        };
        assert_eq!(Tab::ALL[0], Tab::Daemon);
        let enter = action_for(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
        assert_eq!(
            Tab::Daemon.items(),
            &[Item::Power, Item::Restart, Item::Install]
        );
        for (item, expected) in [(Item::Power, 1), (Item::Restart, 2), (Item::Install, 4)] {
            let (prompt, command) = commands.resolve(enter, item, ServiceState::Off).unwrap();
            assert!(prompt.contains("[y/N]"));
            assert_eq!(command(Path::new(".")), expected);
            assert!(commands
                .resolve(Action::Next, item, ServiceState::Off)
                .is_none());
            assert!(commands
                .resolve(Action::Prev, item, ServiceState::Off)
                .is_none());
        }
        assert!(commands
            .resolve(enter, Item::Mute, ServiceState::Off)
            .is_none());

        let home = tempfile::tempdir().unwrap();
        let state = QuickSettings::load(home.path());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
        for (service, shown, hidden, expected) in [
            (ServiceState::Off, "Start", "Stop", 1),
            (ServiceState::On, "Stop", "Start", 3),
            (ServiceState::Warning { running: true }, "Stop", "Start", 3),
            (ServiceState::Warning { running: false }, "Start", "Stop", 1),
        ] {
            terminal.draw(|f| draw(f, &state, service, &[])).unwrap();
            let screen = all_text(terminal.backend().buffer());
            assert!(screen.contains(&format!("▌ {shown} daemon")), "{screen}");
            assert!(!screen.contains(&format!("{hidden} daemon")), "{screen}");
            let (prompt, command) = commands.resolve(enter, state.item(), service).unwrap();
            assert!(prompt.starts_with(shown) && prompt.contains("[y/N]"));
            assert_eq!(command(home.path()), expected);
        }
    }

    #[test]
    fn compact_layout_tracks_tab_and_small_terminal_shows_resize_hint() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Model);
        assert!(!state.preview_english());
        state.config.english = false;
        state.apply(Action::GoTab(4));
        assert!(state.preview_english());
        let compact = all_text(&render_at(&state, 44, 20));
        for value in ["5 English", "Announcer", "0.90×"] {
            assert!(compact.contains(value), "{compact}");
        }
        let tiny = all_text(&render_at(&state, 30, 8));
        assert!(tiny.contains("36×10"), "{tiny}");
    }

    #[test]
    fn voice_tab_exposes_model_voice_emotion_speed_and_quality() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Model);
        assert_eq!(state.current_tab(), Tab::Voice);
        assert_eq!(
            Tab::Voice.items(),
            &[
                Item::Model,
                Item::Download,
                Item::Voice,
                Item::EmotionMode,
                Item::SpeechSpeed,
                Item::Quality,
            ]
        );
        state.apply(action_for(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE)).unwrap());
        assert_eq!(state.current_tab(), Tab::English);
        assert!(Tab::English.items().contains(&Item::EnglishVoice));
        assert_eq!(state.preview_voice(), state.config.english_voice);
    }

    #[test]
    fn voice_tab_includes_custom_reference_clips_from_voices_dir() {
        let home = tempfile::tempdir().unwrap();
        let voices_dir = VoxPaths::for_home(home.path()).voices_directory;
        std::fs::create_dir_all(&voices_dir).unwrap();
        std::fs::write(voices_dir.join("studio_ko.wav"), b"RIFF").unwrap();

        let mut state = state_at(home.path(), Item::Voice);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).companion_voice, None);
        state.apply(Action::Prev);
        assert_eq!(
            saved(home.path()).companion_voice.as_deref(),
            Some("custom:studio_ko")
        );
        assert_eq!(state.value_text(Item::Voice), "Custom: studio_ko");
    }

    #[test]
    fn emotion_mode_speech_speed_quality_and_night_whisper_cycle_and_save() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::EmotionMode);
        assert_eq!(state.value_text(Item::EmotionMode), "Dynamic");
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).emotion_mode, EmotionMode::Expressive);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).emotion_mode, EmotionMode::Calm);

        let mut state = state_at(home.path(), Item::SpeechSpeed);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).speech_speed, 1.05);
        assert_eq!(state.value_text(Item::SpeechSpeed), "1.05×");

        let mut state = state_at(home.path(), Item::Quality);
        assert_eq!(state.value_text(Item::Quality), "Balanced (10)");
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).synthesis_steps, 15);
        assert_eq!(state.value_text(Item::Quality), "High (15)");
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).synthesis_steps, 6);
        assert_eq!(state.value_text(Item::Quality), "Fast (6)");

        let mut state = state_at(home.path(), Item::NightWhisper);
        state.apply(Action::Next);
        assert!(saved(home.path()).night_whisper);
    }

    #[test]
    fn status_symbols_remain_distinct_with_xpub_colors() {
        for (state, text, color) in [
            (ServiceState::On, "● On", MINT),
            (ServiceState::Off, "○ Off", SLATE),
            (
                ServiceState::Warning { running: true },
                "▲ Check",
                Color::Yellow,
            ),
        ] {
            let span = indicator(state);
            assert_eq!(span.content, text);
            assert_eq!(span.style.fg, Some(color));
        }
        let basic = all_text(&render_tab(1));
        assert!(basic.contains("○ Off") && basic.contains("● On"));
    }

    #[test]
    fn download_modal_and_gauge_match_xpub_interaction() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Download);
        assert_eq!(state.request_download(), Some(TtsEngine::VoxCpm2));
        assert!(state.confirm_download.is_some());
        let modal_text = all_text(&render(&state));
        for part in ["Download VoxCPM2?", "Yes (y)", "No (n)", "VoxCPM2-8bit"] {
            assert!(modal_text.contains(part), "{part}:\n{modal_text}");
        }
        // 기본 선택은 No(안전): 바로 Enter는 시작하지 않는다.
        assert_eq!(
            state.handle_download_prompt(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            None
        );
        assert!(state.confirm_download.is_none());

        // 다시 열어 Right → Enter로 시작한다.
        state.request_download();
        state.handle_download_prompt(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(
            state.handle_download_prompt(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Some(TtsEngine::VoxCpm2)
        );

        let target = TtsEngine::VoxCpm2;
        state.downloading = Some((target, std::time::Instant::now()));
        let dir = target.model_directory(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::File::create(dir.join("model.safetensors"))
            .unwrap()
            .set_len(target.model().snapshot_bytes.div_ceil(2))
            .unwrap();
        let gauge_text = all_text(&render(&state));
        assert!(gauge_text.contains("50.0%"), "{gauge_text}");
        assert!(gauge_text.contains("VoxCPM2"), "{gauge_text}");
    }

    #[test]
    fn short_terminal_keeps_selected_row_in_view() {
        let home = tempfile::tempdir().unwrap();
        let state = state_at(home.path(), Item::Shadowing);
        let text = all_text(&render_at(&state, 60, 14));
        for expected in ["Sentence pause", "q Quit"] {
            assert!(text.contains(expected), "{text}");
        }
    }

    #[test]
    fn navigation_wrapping_and_tab_switches_work() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.selected = 2;
        state.apply(Action::Down);
        assert_eq!(state.selected, 0);
        state.apply(Action::Up);
        assert_eq!(state.selected, 2);

        state.apply(Action::NextTab);
        assert_eq!((state.tab, state.selected), (1, 0));
        state.apply(Action::PrevTab);
        state.apply(Action::PrevTab);
        assert_eq!(state.tab, 4);
        state.apply(Action::GoTab(2));
        assert_eq!(state.tab, 2);

        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(action_for(key(KeyCode::Char('3'))), Some(Action::GoTab(2)));
        assert_eq!(action_for(key(KeyCode::Tab)), Some(Action::NextTab));
        assert_eq!(action_for(key(KeyCode::BackTab)), Some(Action::PrevTab));
        assert_eq!(action_for(key(KeyCode::Char('r'))), Some(Action::Run(Item::Restart)));
        assert_eq!(action_for(key(KeyCode::Char('i'))), Some(Action::Run(Item::Install)));
        assert!(!state.apply(Action::Quit));
    }

    #[test]
    fn settings_changes_persist_across_all_controls() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Mute);
        state.apply(Action::Next);
        assert!(saved(home.path()).muted);

        let mut state = state_at(home.path(), Item::Mode);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).mode.as_str(), "focus");
        state.apply(Action::Prev);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).mode.as_str(), "night");

        let mut state = state_at(home.path(), Item::Voice);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).companion_voice, None);
        state.apply(Action::Next);
        assert_eq!(
            saved(home.path()).companion_voice.as_deref(),
            Some(TtsEngine::VoxCpm2.voices()[0])
        );

        let mut state = state_at(home.path(), Item::BriefingStyle);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).briefing_style, "learn");

        let mut state = state_at(home.path(), Item::BriefingStart);
        assert_eq!(state.value_text(Item::BriefingStart), "Complex tasks");
        state.apply(Action::Next);
        assert!(!saved(home.path()).briefing_start);
        state.apply(Action::Next);
        let config = saved(home.path());
        assert!(config.briefing_start && config.briefing_start_always);

        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).progress_interval_seconds, 100);
        set(home.path(), BriefingSetting::Progress(0));
        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).progress_interval_seconds, 0);

        let mut state = state_at(home.path(), Item::EnglishSpeed);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_speed, 0.95);

        let mut state = state_at(home.path(), Item::Shadowing);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).shadowing_ms, 1900);

        let mut state = state_at(home.path(), Item::EnglishLevel);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_level, "B2");

        set(home.path(), BriefingSetting::EnglishVoice("rotate".into()));
        let mut state = state_at(home.path(), Item::EnglishVoice);
        state.apply(Action::Next);
        assert_eq!(
            saved(home.path()).english_voice,
            TtsEngine::VoxCpm2.voices()[0]
        );

        let mut state = state_at(home.path(), Item::Language);
        state.apply(Action::Activate);
        assert!(!saved(home.path()).english);
    }

    #[test]
    fn broken_config_blocks_every_tab_and_surfaces_red_message() {
        let home = tempfile::tempdir().unwrap();
        write_broken(home.path());
        let url = VoxPaths::for_home(home.path()).config_url;
        let mut state = QuickSettings::load(home.path());
        assert!(state.message.as_deref().unwrap().contains("Invalid JSON"));
        assert!(state.message_is_error);
        for tab in 1..Tab::ALL.len() {
            state.apply(Action::GoTab(tab));
            if state.current_tab() == Tab::Voice {
                state.apply(Action::Down);
                state.apply(Action::Down);
            }
            state.message = None;
            state.apply(Action::Next);
            assert_eq!(std::fs::read_to_string(&url).unwrap(), "{");
            assert!(state.message.as_deref().unwrap().contains("Invalid JSON"));
        }
    }

    #[test]
    fn every_tab_shows_its_labels_and_selected_description() {
        for (index, tab) in Tab::ALL.iter().enumerate() {
            let text = all_text(&render_tab(index));
            assert!(!text.chars().any(|c| ('가'..='힣').contains(&c)), "{text}");
            for item in tab.items() {
                assert!(
                    text.contains(item.label(ServiceState::On)),
                    "{} missing:\n{text}",
                    item.label(ServiceState::On)
                );
            }
        }
    }
}
