// vox ui: 모든 설정을 탭별 박스 화면에서 키보드로 바꾸는 설정 TUI

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::{execute, terminal};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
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
const MAX_TAB_ITEMS: usize = 7;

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
            Item::Power if service.is_running() => "End playback and clear history",
            Item::Power => "Start the speech service",
            Item::Restart => "Reload model and clear history",
            Item::Install => "Set up agent integrations",
            Item::Language => "Choose the spoken language",
            Item::Mute => "Silence all speech",
            Item::Mode => "Set speech detail and volume",
            Item::Companion => "Enable assistant briefings",
            Item::NightWhisper => "Soft whisper in night mode",
            Item::Dnd => "Quiet speech in Do Not Disturb",
            Item::Mic => "Quiet speech during mic use",
            Item::BriefingStyle => "Choose how to explain work",
            Item::BriefingStart => "When to announce a new task",
            Item::BriefingResume => "Recap after context compression",
            Item::Progress => "Minimum gap between updates",
            Item::Model => "48kHz KO/EN streaming",
            Item::Download => "Install VoxCPM2 model",
            Item::Voice => "Preset or custom clip",
            Item::EmotionMode => "Dynamic/Expressive/Calm",
            Item::SpeechSpeed => "Default speaking pace",
            Item::Quality => "Steps for audio clarity",
            Item::EnglishVoice => "Preset or custom clip",
            Item::EnglishSpeed => "Set English playback speed",
            Item::EnglishLevel => "Set vocabulary difficulty",
            Item::Terms => "Define a technical term",
            Item::Repeat => "Play each sentence twice",
            Item::Bilingual => "Read Korean after English",
            Item::Shadowing => "Pause between sentences",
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

pub struct QuickSettings {
    pub tab: usize,
    pub selected: usize,
    pub config: VoxConfiguration,
    pub message: Option<String>,
    home: PathBuf,
    downloading: Option<(TtsEngine, std::time::Instant)>,
}

impl QuickSettings {
    pub fn load(home: &Path) -> Self {
        // 깨진 파일을 기본값으로 조용히 보여 주지 않도록 엄격하게 읽는다.
        let loaded = VoxConfiguration::load_strict(&VoxPaths::for_home(home).config_url);
        Self {
            tab: 0,
            selected: 0,
            message: loaded.is_err().then(|| CORRUPT.to_string()),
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
                    "Enter for setup"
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

    fn request_download(&mut self) -> Option<TtsEngine> {
        let engine = TtsEngine::VoxCpm2;
        let name = engine.label();
        if self.ready(engine) {
            self.message = Some(format!("{name} is already installed."));
            return None;
        }
        self.message = Some(if self.runtime_ready() {
            format!("Download {name} ({})? [y/N]", engine.download_size())
        } else {
            format!(
                "Set up runtime + {name} ({})? [y/N]",
                engine.download_size()
            )
        });
        Some(engine)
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
                Some(v) if v.starts_with(CUSTOM_VOICE_PREFIX) => "Cloned clip · p to preview",
                Some(v) => TtsEngine::preset(v).description,
                None => "Rotate voice per session",
            },
            Item::EnglishVoice => match self.config.english_voice.as_str() {
                "rotate" => "Rotate voice per session",
                v if v.starts_with(CUSTOM_VOICE_PREFIX) => "Cloned clip · p to preview",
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
            }
            Err(ConfigurationCommandError::CorruptConfig(_)) => {
                self.message = Some(CORRUPT.to_string())
            }
            Err(_) => self.message = Some(SAVE_FAILED.to_string()),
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

fn prepare_model(home: &Path, engine: TtsEngine) -> String {
    match download_ui_model(home, engine, &vox_core::LiveRuntimeCommands, &|_| {}) {
        Ok(()) => format!("{} ready. Press r to restart and load it.", engine.label()),
        Err(error) => {
            let (component, code) = error.record_parts();
            let _ = vox_core::Diagnostics::new(home).record_error(component, code, &error.detail());
            match error {
                RuntimeInitError::UvMissing => {
                    "Missing uv. Run 'brew install uv' and retry.".into()
                }
                RuntimeInitError::DiskSpace { needed, .. } => format!(
                    "Not enough space. Need {:.1} GiB.",
                    needed as f64 / 1073741824.0
                ),
                _ => format!("Failed: {}. Run 'vox doctor'.", error.code()),
            }
        }
    }
}

/// `status`는 그릴 때마다 불러 설정을 바꾼 뒤에도 위 박스가 맞게 한다.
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
    let mut pending: Option<TtsEngine> = None;
    let mut job: Option<std::thread::JoinHandle<String>> = None;
    let result = loop {
        if job.as_ref().is_some_and(|handle| handle.is_finished()) {
            state.downloading = None;
            state.message = Some(
                job.take()
                    .unwrap()
                    .join()
                    .unwrap_or_else(|_| "Download failed.".into()),
            );
        }
        let (service, rows) = status(state.active_model());
        if let Err(error) = terminal.draw(|frame| draw(frame, &state, service, &rows)) {
            break Err(error);
        }
        match event::poll(std::time::Duration::from_secs(2)) {
            Ok(false) => continue,
            Ok(true) => {}
            Err(error) => break Err(error),
        }
        let key = match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => key,
            Ok(_) => continue,
            Err(error) => break Err(error),
        };
        if let Some(engine) = pending.take() {
            if matches!(key.code, KeyCode::Char('y' | 'Y')) {
                let home = home.to_owned();
                state.downloading = Some((engine, std::time::Instant::now()));
                state.message = None;
                job = Some(std::thread::spawn(move || prepare_model(&home, engine)));
            } else {
                state.message = None;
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
            pending = state.request_download();
            continue;
        }
        if state.message.as_deref() != Some(CORRUPT) {
            state.message = None;
        }
        if action == Action::Preview {
            state.message = preview(home, state.preview_voice(), state.preview_english())
                .err()
                .map(str::to_string);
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

/// 60칸에 다 들어가지 않아 두 줄로 나눈다.
const HELP: [&str; 2] = [
    "↑↓ Move · ←→ Change · Enter Select · Tab/1–5 Switch",
    "p Preview · r Restart · i Install · q Quit",
];
const STATUS_LABEL_WIDTH: usize = 15;
const LABEL_WIDTH: usize = 21;

fn indicator(state: ServiceState) -> Span<'static> {
    let (text, color) = match state {
        ServiceState::On => ("● On", Color::Green),
        ServiceState::Off => ("○ Off", Color::DarkGray),
        ServiceState::Warning { .. } => ("▲ Check", Color::Yellow),
    };
    Span::styled(text, Style::new().fg(color).add_modifier(Modifier::BOLD))
}

pub fn draw(
    frame: &mut Frame,
    state: &QuickSettings,
    service: ServiceState,
    status: &[(&str, String)],
) {
    let [status_area, tab_area, settings_area, help_area] = Layout::vertical([
        Constraint::Length(status.len() as u16 + 2),
        Constraint::Length(1),
        // 가장 긴 탭에 맞춰 고정해 탭을 바꿔도 화면이 흔들리지 않게 한다.
        Constraint::Max(MAX_TAB_ITEMS as u16 + 2),
        Constraint::Length(HELP.len() as u16),
    ])
    .areas(frame.area());

    let status_lines: Vec<Line> = status
        .iter()
        .map(|(label, value)| {
            let pad = STATUS_LABEL_WIDTH.saturating_sub(Line::from(*label).width());
            let mut line = Line::from(format!(" {label}{}", " ".repeat(pad)));
            if *label == "Daemon" {
                line.push_span(indicator(service));
                line.push_span(" · ");
            }
            line.push_span(value.as_str());
            line
        })
        .collect();
    let title = format!(" vox {} ", VoxVersion::CURRENT);
    frame.render_widget(
        Paragraph::new(status_lines).block(Block::bordered().title(title)),
        status_area,
    );

    let compact = tab_area.width < 54;
    let tabs: Vec<Span> = Tab::ALL
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            if compact {
                let label = if index == state.tab {
                    format!(" {} {} ", index + 1, tab.title())
                } else {
                    format!(" {} ", index + 1)
                };
                return Span::styled(
                    label,
                    if index == state.tab {
                        Style::new().add_modifier(Modifier::REVERSED)
                    } else {
                        Style::new()
                    },
                );
            }
            if index == state.tab {
                Span::styled(
                    format!("[{}] ", tab.title()),
                    Style::new().add_modifier(Modifier::REVERSED),
                )
            } else {
                Span::raw(format!(" {}  ", tab.title()))
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(Line::from(tabs)), tab_area);

    let mut rows: Vec<Line> = state
        .current_tab()
        .items()
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let selected = index == state.selected;
            let label = item.label(service);
            // 한글은 두 칸이라 글자 수가 아니라 표시 폭으로 맞춘다.
            let pad = LABEL_WIDTH.saturating_sub(Line::from(label).width());
            let value = state.value_text(*item);
            let value = match value.as_str() {
                "On" => indicator(ServiceState::On),
                "Off" => indicator(ServiceState::Off),
                _ if item.cycles() => Span::raw(format!("‹ {value} ›")),
                _ => Span::raw(value),
            };
            let mut line = Line::from(format!(
                "{} {label}{}",
                if selected { "▸" } else { " " },
                " ".repeat(pad)
            ));
            line.push_span(value);
            if selected {
                line.style(Style::new().add_modifier(Modifier::REVERSED))
            } else {
                line
            }
        })
        .collect();
    let items = state.current_tab().items();
    let column = rows.iter().map(Line::width).max().unwrap_or_default() + 2;
    let mut block = Block::bordered().title(format!(" {} ", state.current_tab().title()));
    let fits = items.iter().all(|item| {
        column + Line::from(state.hint(*item, service)).width() + 2
            <= settings_area.width.saturating_sub(2) as usize
    });
    if fits {
        for (row, item) in rows.iter_mut().zip(items) {
            row.push_span(" ".repeat(column - row.width()));
            row.push_span(Span::styled("│ ", Style::new().fg(Color::DarkGray)));
            row.push_span(state.hint(*item, service));
        }
    } else {
        block = block.title_bottom(format!(" {} ", state.hint(state.item(), service)));
    }
    frame.render_widget(
        Paragraph::new(rows)
            .scroll((
                (state.selected as u16 + 1).saturating_sub(settings_area.height.saturating_sub(2)),
                0,
            ))
            .block(block),
        settings_area,
    );

    let help: Vec<Line> = if let Some((_, start)) = state.downloading {
        let engine = state.active_model().unwrap();
        let bytes = engine.downloaded_bytes(&state.home);
        let total = engine.model().snapshot_bytes;
        // The Hub may preallocate files. Reserve completion for the installer's result.
        let percent = (100 * bytes / total).min(99);
        let filled = percent as usize / 5;
        let bar = format!("{}{}", "█".repeat(filled), "░".repeat(20 - filled));
        vec![
            Line::from(format!(
                " {} · {} / {} · {}s elapsed",
                engine.label(),
                format_bytes(bytes),
                engine.download_size(),
                start.elapsed().as_secs()
            )),
            Line::from(format!(" {bar} ~{percent}% · Tab to browse")),
        ]
    } else {
        match &state.message {
            Some(message) => vec![Line::from(format!(" {message}"))],
            None => HELP
                .iter()
                .map(|line| Line::from(format!(" {line}")))
                .collect(),
        }
    };
    frame.render_widget(Paragraph::new(help), help_area);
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
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).unwrap();
        for (service, shown, hidden, expected) in [
            (ServiceState::Off, "Start", "Stop", 1),
            (ServiceState::On, "Stop", "Start", 3),
            (ServiceState::Warning { running: true }, "Stop", "Start", 3),
            (ServiceState::Warning { running: false }, "Start", "Stop", 1),
        ] {
            terminal.draw(|f| draw(f, &state, service, &[])).unwrap();
            let screen = all_text(terminal.backend().buffer());
            assert!(screen.contains(&format!("▸ {shown} daemon")), "{screen}");
            assert!(!screen.contains(&format!("{hidden} daemon")), "{screen}");
            let (prompt, command) = commands.resolve(enter, state.item(), service).unwrap();
            assert!(prompt.starts_with(shown) && prompt.contains("[y/N]"));
            assert_eq!(command(home.path()), expected);
        }
    }

    #[test]
    fn compact_preview_tracks_tab_even_when_listening_language_differs() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Model);
        assert!(!state.preview_english());
        state.config.english = false;
        state.apply(Action::GoTab(4));
        assert!(state.preview_english());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 20)).unwrap();
        terminal
            .draw(|f| draw(f, &state, ServiceState::On, &[]))
            .unwrap();
        let text = all_text(terminal.backend().buffer());
        for value in ["5 English", "Announcer", "0.90×"] {
            assert!(text.contains(value), "{text}");
        }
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
        // announcer -> prev -> None(Rotate) -> prev -> custom:studio_ko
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
    fn status_symbols_remain_distinct_without_color() {
        for (state, text, color) in [
            (ServiceState::On, "● On", Color::Green),
            (ServiceState::Off, "○ Off", Color::DarkGray),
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
    fn short_terminal_keeps_selected_row_in_view() {
        let home = tempfile::tempdir().unwrap();
        let state = state_at(home.path(), Item::Shadowing);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 16)).unwrap();
        let rows = [
            ("Daemon", "Missing".into()),
            ("Model", "VoxCPM2 · Not downloaded · 3.23 GB".into()),
            ("First audio", "-".into()),
        ];
        terminal
            .draw(|f| draw(f, &state, ServiceState::Off, &rows))
            .unwrap();
        let text = all_text(terminal.backend().buffer());
        for expected in ["○ Off", "▸ Sentence pause", "q Quit"] {
            assert!(text.contains(expected), "{text}");
        }
    }

    #[test]
    fn max_tab_items_matches_longest_tab() {
        let longest = Tab::ALL.iter().map(|t| t.items().len()).max().unwrap();
        assert_eq!(MAX_TAB_ITEMS, longest);
    }

    #[test]
    fn down_wraps_after_last_item() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.selected = 2;
        state.apply(Action::Down);
        assert_eq!(state.selected, 0);
        state.apply(Action::Up);
        assert_eq!(state.selected, 2);
    }

    #[test]
    fn tab_switch_resets_selection() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.selected = 2;
        state.apply(Action::NextTab);
        assert_eq!((state.tab, state.selected), (1, 0));
        state.apply(Action::PrevTab);
        state.apply(Action::PrevTab);
        assert_eq!(state.tab, 4);
        state.apply(Action::GoTab(2));
        assert_eq!(state.tab, 2);
    }

    #[test]
    fn digit_and_tab_keys_map_to_tab_actions() {
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(action_for(key(KeyCode::Char('3'))), Some(Action::GoTab(2)));
        assert_eq!(action_for(key(KeyCode::Tab)), Some(Action::NextTab));
        assert_eq!(action_for(key(KeyCode::BackTab)), Some(Action::PrevTab));
    }

    #[test]
    fn next_on_mute_saves_toggle() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Mute);
        state.apply(Action::Next);
        assert!(state.config.muted);
        assert!(saved(home.path()).muted);
    }

    #[test]
    fn mode_cycles_forward_and_back() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Mode);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).mode.as_str(), "focus");
        state.apply(Action::Prev);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).mode.as_str(), "night");
    }

    #[test]
    fn voice_cycles_from_rotation_to_first_speaker() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Voice);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).companion_voice, None);
        state.apply(Action::Next);
        assert_eq!(
            saved(home.path()).companion_voice.as_deref(),
            Some(TtsEngine::VoxCpm2.voices()[0])
        );
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).companion_voice, None);
    }

    #[test]
    fn briefing_style_cycles() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::BriefingStyle);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).briefing_style, "learn");
        state.apply(Action::Prev);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).briefing_style, "summary");
    }

    #[test]
    fn briefing_start_cycles_three_states() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::BriefingStart);
        assert_eq!(state.value_text(Item::BriefingStart), "Complex tasks");
        state.apply(Action::Next);
        assert!(!saved(home.path()).briefing_start);
        state.apply(Action::Next);
        let config = saved(home.path());
        assert!(config.briefing_start && config.briefing_start_always);
        assert_eq!(state.value_text(Item::BriefingStart), "Always");
    }

    #[test]
    fn progress_stops_at_bounds() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).progress_interval_seconds, 100);
        set(home.path(), BriefingSetting::Progress(0));
        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).progress_interval_seconds, 0);
        assert_eq!(state.value_text(Item::Progress), "Off");
        set(home.path(), BriefingSetting::Progress(600));
        let mut state = state_at(home.path(), Item::Progress);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).progress_interval_seconds, 600);
    }

    #[test]
    fn english_speed_steps_and_clamps() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::EnglishSpeed);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_speed, 0.95);
        assert_eq!(state.value_text(Item::EnglishSpeed), "0.95×");
        ConfigurationCommands::apply_english_speed("2.0", home.path()).unwrap();
        let mut state = state_at(home.path(), Item::EnglishSpeed);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_speed, 2.0);
        ConfigurationCommands::apply_english_speed("0.7", home.path()).unwrap();
        let mut state = state_at(home.path(), Item::EnglishSpeed);
        state.apply(Action::Prev);
        assert_eq!(saved(home.path()).english_speed, 0.7);
    }

    #[test]
    fn shadowing_steps_and_clamps() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Shadowing);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).shadowing_ms, 1900);
        set(home.path(), BriefingSetting::Shadowing(5000));
        let mut state = state_at(home.path(), Item::Shadowing);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).shadowing_ms, 5000);
    }

    #[test]
    fn english_level_cycles() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::EnglishLevel);
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_level, "B2");
        state.apply(Action::Next);
        assert_eq!(saved(home.path()).english_level, "A2");
    }

    #[test]
    fn english_voice_cycles_from_rotate_across_presets() {
        let home = tempfile::tempdir().unwrap();
        set(home.path(), BriefingSetting::EnglishVoice("rotate".into()));
        let mut state = state_at(home.path(), Item::EnglishVoice);
        assert_eq!(state.value_text(Item::EnglishVoice), "Rotate");
        state.apply(Action::Next);
        assert_eq!(
            saved(home.path()).english_voice,
            TtsEngine::VoxCpm2.voices()[0]
        );
    }

    #[test]
    fn general_language_saves_the_existing_listening_mode() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Language);
        assert_eq!(state.current_tab(), Tab::Basic);
        assert_eq!(state.value_text(Item::Language), "English");
        state.apply(Action::Activate);
        assert!(!saved(home.path()).english);
        assert_eq!(
            QuickSettings::load(home.path()).value_text(Item::Language),
            "Korean"
        );
        state.apply(Action::Prev);
        assert!(saved(home.path()).english);
    }

    #[test]
    fn download_targets_voxcpm2_and_shows_progress() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Download);
        assert_eq!(state.request_download(), Some(TtsEngine::VoxCpm2));
        assert!(state
            .message
            .as_ref()
            .unwrap()
            .contains("VoxCPM2 (3.23 GB)? [y/N]"));
        let target = TtsEngine::VoxCpm2;
        state.downloading = Some((target, std::time::Instant::now()));
        let dir = target.model_directory(home.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::File::create(dir.join("model.safetensors"))
            .unwrap()
            .set_len(target.model().snapshot_bytes.div_ceil(2))
            .unwrap();
        let text = all_text(&render(&state));
        assert!(
            text.contains(&format!("Downloading · {}", target.download_size())),
            "{text}"
        );
        assert!(text.contains("~50%"), "{text}");
    }

    #[test]
    fn broken_config_shows_message_and_keeps_value() {
        let home = tempfile::tempdir().unwrap();
        write_broken(home.path());
        let mut state = state_at(home.path(), Item::Mute);
        state.apply(Action::Next);
        assert!(!state.config.muted);
        assert!(state.message.is_some());
    }

    #[test]
    fn broken_config_blocks_every_tab() {
        let home = tempfile::tempdir().unwrap();
        write_broken(home.path());
        let url = VoxPaths::for_home(home.path()).config_url;
        let mut state = QuickSettings::load(home.path());
        for tab in 1..Tab::ALL.len() {
            state.apply(Action::GoTab(tab));
            if state.current_tab() == Tab::Voice {
                state.apply(Action::Down);
                state.apply(Action::Down); // Item::Voice
            }
            state.message = None;
            state.apply(Action::Next);
            assert_eq!(std::fs::read_to_string(&url).unwrap(), "{");
            assert!(state.message.as_deref().unwrap().contains("Invalid JSON"));
        }
    }

    #[test]
    fn broken_config_warns_as_soon_as_screen_opens() {
        let home = tempfile::tempdir().unwrap();
        write_broken(home.path());
        let state = QuickSettings::load(home.path());
        assert!(state.message.as_deref().unwrap().contains("Invalid JSON"));
    }

    #[test]
    fn r_and_i_ask_for_restart_and_install() {
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        assert_eq!(action_for(key('r')), Some(Action::Run(Item::Restart)));
        assert_eq!(action_for(key('i')), Some(Action::Run(Item::Install)));
    }

    #[test]
    fn quit_returns_false() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        assert!(!state.apply(Action::Quit));
        assert!(state.apply(Action::Down));
    }

    fn render(state: &QuickSettings) -> ratatui::buffer::Buffer {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).unwrap();
        let rows = vec![
            ("Daemon", "Running · Socket OK".to_string()),
            ("Model", "VoxCPM2 · Ready · 3.23 GB".to_string()),
        ];
        terminal
            .draw(|f| draw(f, state, ServiceState::On, &rows))
            .unwrap();
        terminal.backend().buffer().clone()
    }

    /// 두 칸 글자 뒤의 자리 채움 셀은 건너뛰어 화면에 보이는 문자열을 만든다.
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
    fn renders_boxes_and_status() {
        let home = tempfile::tempdir().unwrap();
        let text = all_text(&render(&QuickSettings::load(home.path())));
        for needle in [
            "Running · Socket OK",
            "VoxCPM2 · Ready · 3.23 GB",
            "Tab/1–5",
            "r Restart",
            "i Install",
            "q Quit",
        ] {
            assert!(text.contains(needle), "{needle} Missing:\n{text}");
        }
    }

    #[test]
    fn tab_bar_marks_current_tab() {
        let text = all_text(&render_tab(2));
        assert!(text.contains("[Briefing]"), "{text}");
        assert!(text.contains(" General "), "{text}");
        assert!(!text.contains("[General]"), "{text}");
    }

    #[test]
    fn every_tab_shows_its_labels() {
        for (index, tab) in Tab::ALL.iter().enumerate() {
            let text = all_text(&render_tab(index));
            assert!(!text.chars().any(|c| ('가'..='힣').contains(&c)), "{text}");
            for item in tab.items() {
                assert!(
                    text.contains(item.label(ServiceState::On)),
                    "{} Missing:\n{text}",
                    item.label(ServiceState::On)
                );
            }
        }
    }

    #[test]
    fn menu_explanations_follow_the_value_or_selection() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Language);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
        terminal
            .draw(|f| draw(f, &state, ServiceState::On, &[]))
            .unwrap();
        let text = all_text(terminal.backend().buffer());
        let row = text.lines().find(|line| line.contains("Language")).unwrap();
        assert!(
            row.ends_with("│")
                && row
                    .split_once("English")
                    .unwrap()
                    .1
                    .contains("Choose the spoken language"),
            "{row}"
        );
        assert!(all_text(&render(&state)).contains("Choose the spoken language"));
        state.apply(Action::Down);
        assert!(all_text(&render(&state)).contains("Silence all speech"));
    }

    #[test]
    fn descriptions_fit_each_row_at_standard_terminal_width() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
        for (index, tab) in Tab::ALL.iter().enumerate() {
            state.apply(Action::GoTab(index));
            for service in [ServiceState::On, ServiceState::Off] {
                terminal.draw(|f| draw(f, &state, service, &[])).unwrap();
                let text = all_text(terminal.backend().buffer());
                for item in tab.items() {
                    assert!(
                        text.lines().any(|row| row.contains(item.label(service))
                            && row.contains(state.hint(*item, service))),
                        "{text}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_tab_keeps_right_border() {
        for tab in 0..Tab::ALL.len() {
            let buffer = render_tab(tab);
            for (top, bottom) in [(0, 3), (5, 13)] {
                assert_eq!(buffer[(59, top)].symbol(), "┐", "tab {tab}");
                for y in top + 1..bottom {
                    let row = row_text(&buffer, y);
                    assert_eq!(buffer[(59, y)].symbol(), "│", "tab {tab} row {y}: {row}");
                }
                assert_eq!(buffer[(59, bottom)].symbol(), "┘", "tab {tab}");
            }
        }
    }

    #[test]
    fn message_replaces_help_line() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.message = Some("Save failed".into());
        let text = all_text(&render(&state));
        assert!(text.contains("Save failed"));
        assert!(!text.contains("q Quit"));
    }
}
