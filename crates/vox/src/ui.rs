// vox ui: 모든 설정·서비스 제어·문제 해결을 한 화면에서 하는 TUI(xpub 스타일 2패널, 선택 창, 검색, 확인 모달)

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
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
    discover_custom_voices, format_bytes, resolve_reference_audio, TtsEngine, CUSTOM_VOICE_PREFIX,
    VOXCPM2_PRESETS,
};
use vox_core::{
    ConfigurationCommandError, ConfigurationCommands, Control, UnixSocketClient, VoxConfiguration,
    VoxMode, VoxPaths, VoxVersion,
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
const LONG_TURN_STEP: u64 = 10;
const LONG_TURN_MAX: u64 = 600;
const SHADOWING_STEP: u64 = 100;
const SHADOWING_MAX: u64 = 5000;
/// 속도는 0.01 단위 정수로 다뤄 부동소수 오차 없이 0.05씩 움직인다.
const SPEED_STEP: i64 = 5;
const SPEED_RANGE: (i64, i64) = (70, 200);
const WIDE_BREAKPOINT: u16 = 76;
const MAX_FRAME_WIDTH: u16 = 84;
const FRAME_HEIGHT: u16 = 16;
const FRAME_HEIGHT_DOWNLOADING: u16 = 19;

/// 자주 바꾸는 순서대로 둔다. 문제가 있으면 `run`이 해당 항목에서 연다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    General,
    Voice,
    English,
    Briefing,
    System,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::General,
        Tab::Voice,
        Tab::English,
        Tab::Briefing,
        Tab::System,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Voice => "Voice",
            Tab::English => "English",
            Tab::Briefing => "Briefing",
            Tab::System => "System",
        }
    }

    pub fn items(self) -> &'static [Item] {
        match self {
            Tab::General => &[
                Item::Mute,
                Item::Language,
                Item::Mode,
                Item::Companion,
                Item::Earcons,
                Item::NightWhisper,
                Item::Dnd,
                Item::Mic,
            ],
            Tab::Voice => &[
                Item::Voice,
                Item::SpeechSpeed,
                Item::EmotionMode,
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
            Tab::Briefing => &[
                Item::BriefingStyle,
                Item::BriefingStart,
                Item::BriefingResume,
                Item::Progress,
                Item::Reminder,
                Item::LongTurn,
                Item::SessionLabel,
                Item::TeamNotices,
            ],
            Tab::System => &[
                Item::Download,
                Item::Power,
                Item::Restart,
                Item::Install,
                Item::PermissionRelay,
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
    Earcons,
    Reminder,
    LongTurn,
    SessionLabel,
    TeamNotices,
    PermissionRelay,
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
            Item::BriefingStyle => "Briefing style",
            Item::BriefingStart => "Startup briefing",
            Item::BriefingResume => "After compaction",
            Item::Progress => "Progress interval",
            Item::Language => "Language",
            Item::Download => "Voice model",
            Item::Voice => "Speaker voice",
            Item::EmotionMode => "Emotion style",
            Item::SpeechSpeed => "Speech speed",
            Item::Quality => "Diffusion quality",
            Item::EnglishVoice => "English voice",
            Item::EnglishSpeed => "English speed",
            Item::EnglishLevel => "English level",
            Item::Terms => "Explain terms",
            Item::Repeat => "Repeat sentences",
            Item::Bilingual => "Korean translation",
            Item::Shadowing => "Sentence pause",
            Item::Earcons => "Sound cues",
            Item::Reminder => "Briefing reminder",
            Item::LongTurn => "Long-task alert",
            Item::SessionLabel => "Project names",
            Item::TeamNotices => "Team notices",
            Item::PermissionRelay => "Permission relay",
        }
    }

    fn description(self, service: ServiceState) -> &'static str {
        match self {
            Item::Power if service.is_running() => "End playback and clear replay history",
            Item::Power => "Start the background speech service",
            Item::Restart => "Reload the model and clear replay history",
            Item::Install => "Wire MCP tools, hooks, and skills for agents",
            Item::Language => "Choose the spoken language (English or Korean)",
            Item::Mute => "Silence all speech, including what is playing now",
            Item::Mode => "Set speech detail and volume ceiling",
            Item::Companion => "Enable assistant turn-end briefings",
            Item::NightWhisper => "Use a soft whisper voice in night mode",
            Item::Dnd => "Automatically quiet speech in Do Not Disturb",
            Item::Mic => "Automatically quiet speech while a mic is active",
            Item::BriefingStyle => "Choose how the agent explains completed work",
            Item::BriefingStart => "Choose when to announce a new task",
            Item::BriefingResume => "Recap progress after context compaction",
            Item::Progress => "Minimum interval between progress updates",
            Item::Download => "VoxCPM2, 48kHz Korean and English. Enter sets it up",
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
            Item::Earcons => "Short chimes before decisions, alerts, and completions",
            Item::Reminder => "Ask the agent to speak up after a long silent turn",
            Item::LongTurn => "Announce when a silent turn took longer than this",
            Item::SessionLabel => "Say the project name when several sessions are active",
            Item::TeamNotices => "Announce idle teammates and finished team tasks",
            Item::PermissionRelay => {
                "Answer Claude requests with 'vox allow' or 'vox deny'. Reconnect Claude after changing"
            }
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
                | Item::LongTurn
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
    Search,
    Help,
    Fix,
    ToggleMute,
    Skip,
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
        KeyCode::Char('/') => Action::Search,
        KeyCode::Char('?') => Action::Help,
        KeyCode::Char('f') => Action::Fix,
        KeyCode::Char('m') => Action::ToggleMute,
        KeyCode::Char('s') => Action::Skip,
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

/// 중앙 확인 모달(xpub 스타일). `yes`는 "Yes (y)" 버튼 강조 여부.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub item: Item,
    title: String,
    lines: [String; 3],
    pub yes: bool,
}

/// 여러 값 중 하나를 고르는 항목의 선택지. ←→는 이 목록을 돌고 Enter는 목록 창을 연다.
struct Choice {
    label: String,
    note: String,
    set: Set,
}

enum Set {
    Mode(VoxMode),
    Briefing(BriefingSetting),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    pub item: Item,
    pub at: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    pub query: String,
    pub at: usize,
}

/// 백그라운드에서 도는 명령. 화면은 그대로 두고 진행만 보여 준다.
#[derive(Clone, Copy)]
struct Busy {
    item: Item,
    label: &'static str,
    since: std::time::Instant,
}

/// 소리가 안 나는 이유와, 그것을 고치는 항목.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Issue {
    pub text: &'static str,
    pub item: Item,
}

/// 키 하나를 처리한 뒤 화면 밖에서 해야 할 일.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Quit,
    Preview { voice: String, english: bool },
    Run(Item),
    Skip,
}

pub struct QuickSettings {
    pub tab: usize,
    pub selected: usize,
    pub config: VoxConfiguration,
    pub message: Option<String>,
    pub message_is_error: bool,
    pub confirm: Option<Confirm>,
    pub picker: Option<Picker>,
    pub search: Option<Search>,
    pub help: bool,
    pub issue: Option<Issue>,
    home: PathBuf,
    busy: Option<Busy>,
}

impl QuickSettings {
    pub fn load(home: &Path) -> Self {
        let mut state = Self {
            tab: 0,
            selected: 0,
            message: None,
            message_is_error: false,
            confirm: None,
            picker: None,
            search: None,
            help: false,
            issue: None,
            config: VoxConfiguration::default(),
            home: home.to_path_buf(),
            busy: None,
        };
        state.reload();
        state
    }

    /// 화면 밖에서 바뀐 설정을 따라간다. 깨진 파일은 기본값으로 조용히 보여 주지 않고 알린다.
    fn reload(&mut self) {
        match VoxConfiguration::load_strict(&VoxPaths::for_home(&self.home).config_url) {
            Ok(config) => {
                self.config = config;
                if self.message.as_deref() == Some(CORRUPT) {
                    self.clear_notice();
                }
            }
            Err(_) => self.set_notice(CORRUPT.to_string(), true),
        }
    }

    /// 소리가 나려면 먼저 풀어야 하는 문제 하나. 앞 단계가 막히면 뒤는 의미가 없다.
    pub fn find_issue(&self, service: ServiceState) -> Option<Issue> {
        let issue = |text, item| Some(Issue { text, item });
        if !self.runtime_ready() {
            issue("Voice model isn't set up yet", Item::Download)
        } else if !launch_agent_installed(&self.home) {
            issue("Agents aren't connected yet", Item::Install)
        } else if !service.is_running() {
            issue("The daemon is stopped", Item::Power)
        } else if service != ServiceState::On {
            issue("The daemon isn't responding", Item::Restart)
        } else {
            None
        }
    }

    pub fn go_to(&mut self, item: Item) {
        for (tab, section) in Tab::ALL.iter().enumerate() {
            if let Some(row) = section.items().iter().position(|i| *i == item) {
                (self.tab, self.selected) = (tab, row);
            }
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
            Item::Earcons => on_off(c.earcons),
            Item::Reminder => on_off(c.briefing_reminder),
            Item::LongTurn => match c.long_turn_seconds {
                0 => "Off".to_string(),
                seconds => format!("{seconds}s"),
            },
            Item::SessionLabel => on_off(c.session_label),
            Item::TeamNotices => on_off(c.team_notices),
            Item::PermissionRelay => on_off(c.permission_relay),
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
            Item::Download => {
                let engine = TtsEngine::VoxCpm2;
                let status = if self.downloading() {
                    "Downloading"
                } else if self.ready(engine) {
                    "Ready"
                } else if engine.model_ready(&self.home) {
                    "Setup needed"
                } else {
                    "Not installed"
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

    fn downloading(&self) -> bool {
        self.busy.is_some_and(|busy| busy.item == Item::Download)
    }

    fn runtime_ready(&self) -> bool {
        RuntimeState::inspect(&RuntimePaths::for_home(&self.home)).healthy()
    }

    fn ready(&self, engine: TtsEngine) -> bool {
        engine.model_ready(&self.home) && self.runtime_ready()
    }

    fn request_download(&mut self) {
        let engine = TtsEngine::VoxCpm2;
        let name = engine.label();
        if self.ready(engine) {
            self.set_notice(format!("{name} is already installed."), false);
            return;
        }
        self.confirm = Some(Confirm {
            item: Item::Download,
            title: format!("Set up {name}?"),
            lines: [
                format!("Voice runtime + {name} ({})", engine.download_size()),
                engine.model().repo.to_string(),
                "Downloads from Hugging Face, then starts it".into(),
            ],
            // 수 GB를 받으므로 Enter를 두 번 눌러 실수로 시작하지 않게 한다.
            yes: false,
        });
    }

    /// Enter와 단축키가 함께 쓰는 실행. 되돌릴 수 있는 시작은 묻지 않는다.
    fn activate(&mut self, item: Item, service: ServiceState) -> Effect {
        let confirm = |title: &str, first: &str, second: &str| Confirm {
            item,
            title: title.into(),
            lines: [first.into(), second.into(), String::new()],
            yes: true,
        };
        match item {
            Item::Download => self.request_download(),
            Item::Power if !service.is_running() => return Effect::Run(item),
            Item::Power => {
                self.confirm = Some(confirm(
                    "Stop the daemon?",
                    "Agents stay silent until you start it again.",
                    "Ends playback and clears replay history.",
                ))
            }
            Item::Restart => {
                self.confirm = Some(confirm(
                    "Restart the daemon?",
                    "Reloads the voice model.",
                    "Ends playback and clears replay history.",
                ))
            }
            Item::Install => {
                self.confirm = Some(confirm(
                    "Install hooks & MCP?",
                    "Connects Claude, Codex, and Grok to vox.",
                    "Files you edited are kept as they are.",
                ))
            }
            _ => {
                let (choices, at) = self.choices(item);
                if choices.is_empty() {
                    self.change(true);
                } else {
                    self.picker = Some(Picker { item, at });
                }
            }
        }
        Effect::None
    }

    /// 키 하나를 처리한다. 위에 뜬 창이 먼저 받는다.
    pub fn handle_key(&mut self, key: KeyEvent, service: ServiceState) -> Effect {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return if key.code == KeyCode::Char('c') {
                Effect::Quit
            } else {
                Effect::None
            };
        }
        if self.help {
            self.help = false;
            return Effect::None;
        }
        if self.confirm.is_some() {
            return self.handle_confirm(key);
        }
        if self.picker.is_some() {
            return self.handle_picker(key);
        }
        if self.search.is_some() {
            self.handle_search(key, service);
            return Effect::None;
        }
        let Some(action) = action_for(key) else {
            return Effect::None;
        };
        let browsing = matches!(
            action,
            Action::Up
                | Action::Down
                | Action::NextTab
                | Action::PrevTab
                | Action::GoTab(_)
                | Action::Search
                | Action::Help
        );
        if self.busy.is_some() && !browsing {
            return Effect::None;
        }
        self.clear_notice();
        match action {
            Action::Activate => return self.activate(self.item(), service),
            Action::Run(item) => return self.activate(item, service),
            Action::Fix => match self.issue {
                Some(issue) => {
                    self.go_to(issue.item);
                    return self.activate(issue.item, service);
                }
                None => self.set_notice("Everything is working.".into(), false),
            },
            Action::Preview => {
                return Effect::Preview {
                    voice: self.preview_voice(),
                    english: self.preview_english(),
                }
            }
            Action::Skip => return Effect::Skip,
            Action::Search => self.search = Some(Search::default()),
            Action::Help => self.help = true,
            Action::ToggleMute => {
                self.save(Item::Mute, true);
                if !self.message_is_error {
                    let text = if self.config.muted {
                        "Muted."
                    } else {
                        "Unmuted."
                    };
                    self.set_notice(text.into(), false);
                }
            }
            _ => {
                if !self.apply(action) {
                    return Effect::Quit;
                }
            }
        }
        Effect::None
    }

    fn handle_confirm(&mut self, key: KeyEvent) -> Effect {
        let Some(confirm) = self.confirm.as_mut() else {
            return Effect::None;
        };
        let accepted = match key.code {
            KeyCode::Char('y' | 'Y') => true,
            KeyCode::Enter => confirm.yes,
            KeyCode::Char('n' | 'N' | 'q') | KeyCode::Esc => false,
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Char('h' | 'l') => {
                confirm.yes = !confirm.yes;
                return Effect::None;
            }
            _ => return Effect::None,
        };
        let item = confirm.item;
        self.confirm = None;
        if accepted {
            Effect::Run(item)
        } else {
            Effect::None
        }
    }

    fn handle_picker(&mut self, key: KeyEvent) -> Effect {
        let Some(Picker { item, at }) = self.picker.clone() else {
            return Effect::None;
        };
        let (mut choices, _) = self.choices(item);
        let move_to = |forward| {
            Some(Picker {
                item,
                at: step(at, choices.len(), forward),
            })
        };
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.picker = move_to(false),
            KeyCode::Down | KeyCode::Char('j') => self.picker = move_to(true),
            KeyCode::Enter | KeyCode::Char(' ') => {
                self.picker = None;
                // 창이 떠 있는 동안 참조 음성 파일이 지워지면 목록이 짧아질 수 있다.
                if at < choices.len() {
                    let result = self.write(choices.swap_remove(at).set);
                    self.finish(result);
                }
            }
            KeyCode::Char('p') => {
                let voice = match choices.get(at).map(|choice| &choice.set) {
                    Some(Set::Briefing(BriefingSetting::CompanionVoice(voice))) => voice.clone(),
                    Some(Set::Briefing(BriefingSetting::EnglishVoice(voice))) => {
                        Some(voice.clone()).filter(|voice| voice != "rotate")
                    }
                    _ => return Effect::None,
                };
                return Effect::Preview {
                    voice: voice.unwrap_or_else(|| TtsEngine::VoxCpm2.voices()[0].to_string()),
                    english: item == Item::EnglishVoice,
                };
            }
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Left | KeyCode::Char('h') => {
                self.picker = None
            }
            _ => {}
        }
        Effect::None
    }

    fn handle_search(&mut self, key: KeyEvent, service: ServiceState) {
        let Some(mut search) = self.search.take() else {
            return;
        };
        let found = search_items(&search.query, service);
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter => {
                if let Some((_, item)) = found.get(search.at) {
                    self.go_to(*item);
                    return;
                }
            }
            KeyCode::Up if !found.is_empty() => search.at = step(search.at, found.len(), false),
            KeyCode::Down if !found.is_empty() => search.at = step(search.at, found.len(), true),
            KeyCode::Backspace => {
                search.query.pop();
                search.at = 0;
            }
            KeyCode::Char(c) => {
                search.query.push(c);
                search.at = 0;
            }
            _ => {}
        }
        self.search = Some(search);
    }

    fn clear_notice(&mut self) {
        self.message = None;
        self.message_is_error = false;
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
        let configured = self.config.reference_audio.as_deref();
        let missing = |voice: &str| {
            voice.starts_with(CUSTOM_VOICE_PREFIX)
                && resolve_reference_audio(&self.home, voice, None).is_none()
        };
        match item {
            Item::Voice | Item::EnglishVoice
                if resolve_reference_audio(&self.home, "", configured).is_some() =>
            {
                "Overridden by referenceAudio in ~/.vox/config.json"
            }
            Item::Voice if self.config.companion_voice.as_deref().is_some_and(missing) => {
                "Clip missing from ~/.vox/voices. Using Announcer"
            }
            Item::EnglishVoice if missing(&self.config.english_voice) => {
                "Clip missing from ~/.vox/voices. Using Announcer"
            }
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
            Action::Next => self.change(true),
            Action::Prev => self.change(false),
            Action::NextTab => self.go_tab((self.tab + 1) % tabs),
            Action::PrevTab => self.go_tab((self.tab + tabs - 1) % tabs),
            Action::GoTab(tab) if tab < tabs => self.go_tab(tab),
            _ => {}
        }
        true
    }

    fn go_tab(&mut self, tab: usize) {
        self.tab = tab;
        self.selected = 0;
    }

    fn change(&mut self, forward: bool) {
        self.save(self.item(), forward);
    }

    /// 선택지 목록과 지금 값의 위치. 목록에서 고르는 항목이 아니면 비어 있다.
    fn choices(&self, item: Item) -> (Vec<Choice>, usize) {
        let c = &self.config;
        let brief = |label: &str, note: &str, setting| Choice {
            label: label.into(),
            note: note.into(),
            set: Set::Briefing(setting),
        };
        let voices = |rotate: Choice, pick: fn(String) -> BriefingSetting| {
            let mut list = vec![rotate];
            list.extend(self.available_voices().into_iter().map(|voice| {
                let note = if voice.starts_with(CUSTOM_VOICE_PREFIX) {
                    "Your clip in ~/.vox/voices"
                } else {
                    TtsEngine::preset(&voice).description
                };
                brief(&display_voice_name(&voice), note, pick(voice.clone()))
            }));
            list
        };
        let find = |list: &[Choice], current: BriefingSetting| {
            list.iter()
                .position(|choice| matches!(&choice.set, Set::Briefing(s) if *s == current))
        };
        let (list, at) = match item {
            Item::Mode => (
                MODES
                    .iter()
                    .map(|mode| Choice {
                        label: mode.as_str().into(),
                        note: match mode {
                            VoxMode::Normal => "Speak every turn",
                            VoxMode::Focus => "One sentence, no subagents",
                            VoxMode::Quiet => "Short and low volume",
                            VoxMode::Verbose => "Everything, at full volume",
                            VoxMode::Night => "Only decisions that need you",
                        }
                        .into(),
                        set: Set::Mode(*mode),
                    })
                    .collect(),
                MODES.iter().position(|mode| *mode == c.mode),
            ),
            Item::BriefingStyle => (
                STYLES
                    .iter()
                    .zip([
                        "What changed and what to do next",
                        "Plus why it works and how to check",
                        "Plus one concept to learn",
                        "Plus the main risk and how to test it",
                    ])
                    .map(|(style, note)| {
                        brief(style, note, BriefingSetting::Style((*style).into()))
                    })
                    .collect(),
                STYLES.iter().position(|style| *style == c.briefing_style),
            ),
            Item::BriefingStart => (
                vec![
                    brief(
                        "Always",
                        "Before every prompt",
                        BriefingSetting::StartAlways,
                    ),
                    brief(
                        "Complex tasks",
                        "Goal and limits first",
                        BriefingSetting::Start(true),
                    ),
                    brief(
                        "Off",
                        "Only when work is done",
                        BriefingSetting::Start(false),
                    ),
                ],
                Some(match (c.briefing_start, c.briefing_start_always) {
                    (true, true) => 0,
                    (true, false) => 1,
                    (false, _) => 2,
                }),
            ),
            Item::EmotionMode => (
                EmotionMode::ALL
                    .iter()
                    .zip([
                        "Follows the agent's emotion",
                        "Richer contrast and intonation",
                        "Steady announcer for long listening",
                    ])
                    .map(|(mode, note)| {
                        brief(mode.label(), note, BriefingSetting::EmotionMode(*mode))
                    })
                    .collect(),
                EmotionMode::ALL
                    .iter()
                    .position(|mode| *mode == c.emotion_mode),
            ),
            Item::Quality => (
                QUALITY_STEPS
                    .iter()
                    .zip(["Starts soonest", "Recommended", "Clearest, starts later"])
                    .map(|(steps, note)| {
                        let label = quality_label(*steps as usize);
                        brief(&label, note, BriefingSetting::SynthesisSteps(*steps))
                    })
                    .collect(),
                QUALITY_STEPS
                    .iter()
                    .position(|steps| *steps == c.valid_synthesis_steps() as i64)
                    .or(Some(1)),
            ),
            Item::EnglishLevel => (
                LEVELS
                    .iter()
                    .zip(["Simple words", "Everyday words", "Natural and professional"])
                    .map(|(level, note)| {
                        brief(level, note, BriefingSetting::Level((*level).into()))
                    })
                    .collect(),
                LEVELS.iter().position(|level| *level == c.english_level),
            ),
            Item::Voice => {
                let rotate = BriefingSetting::CompanionVoice(None);
                let list = voices(
                    brief("Rotate", "A new voice per session", rotate),
                    |voice| BriefingSetting::CompanionVoice(Some(voice)),
                );
                let at = find(
                    &list,
                    BriefingSetting::CompanionVoice(c.companion_voice.clone()),
                );
                (list, at)
            }
            Item::EnglishVoice => {
                let rotate = BriefingSetting::EnglishVoice("rotate".into());
                let list = voices(
                    brief("Rotate", "A new voice per session", rotate),
                    BriefingSetting::EnglishVoice,
                );
                let at = find(
                    &list,
                    BriefingSetting::EnglishVoice(c.english_voice.clone()),
                );
                (list, at)
            }
            _ => (Vec::new(), None),
        };
        (list, at.unwrap_or(0))
    }

    fn write(&self, set: Set) -> Result<VoxConfiguration, ConfigurationCommandError> {
        match set {
            Set::Mode(mode) => ConfigurationCommands::apply_mode(Some(mode.as_str()), &self.home),
            Set::Briefing(setting) => ConfigurationCommands::apply_briefing(setting, &self.home),
        }
    }

    fn save(&mut self, item: Item, forward: bool) {
        let home = self.home.as_path();
        let toggle = Some("toggle");
        let c = &self.config;
        let briefing = |setting| ConfigurationCommands::apply_briefing(setting, home);
        let nudge = |value: u64, by: u64, max: u64| {
            if forward {
                (value + by).min(max)
            } else {
                value.saturating_sub(by)
            }
        };
        let nudge_speed = |speed: f64| {
            let delta = if forward { SPEED_STEP } else { -SPEED_STEP };
            let next = ((speed * 100.0).round() as i64 + delta).clamp(SPEED_RANGE.0, SPEED_RANGE.1);
            next as f64 / 100.0
        };
        let result = match item {
            Item::Power | Item::Restart | Item::Install | Item::Download => return,
            Item::Mute => ConfigurationCommands::apply_mute(toggle, home).inspect(|config| {
                // 데몬은 음소거를 다음 발화부터 본다. 지금 나오는 소리와 대기열도 바로 끊는다.
                if config.muted {
                    let _ = send_control(home, &Control::SkipAll);
                }
            }),
            Item::Companion => ConfigurationCommands::apply_companion(toggle, home),
            Item::Language => ConfigurationCommands::apply_english(toggle, home),
            Item::Dnd => ConfigurationCommands::apply_dnd(toggle, home),
            Item::Mic => ConfigurationCommands::apply_mic(toggle, home),
            Item::NightWhisper => briefing(BriefingSetting::NightWhisper(!c.night_whisper)),
            Item::BriefingResume => briefing(BriefingSetting::Resume(!c.briefing_resume)),
            Item::Terms => briefing(BriefingSetting::Terms(!c.english_terms)),
            Item::Repeat => briefing(BriefingSetting::Repeat(!c.english_repeat)),
            Item::Bilingual => briefing(BriefingSetting::Bilingual(!c.english_bilingual)),
            Item::Earcons => briefing(BriefingSetting::Earcons(!c.earcons)),
            Item::Reminder => briefing(BriefingSetting::Reminder(!c.briefing_reminder)),
            Item::SessionLabel => briefing(BriefingSetting::SessionLabel(!c.session_label)),
            Item::TeamNotices => briefing(BriefingSetting::TeamNotices(!c.team_notices)),
            Item::PermissionRelay => {
                briefing(BriefingSetting::PermissionRelay(!c.permission_relay))
            }
            Item::Progress => briefing(BriefingSetting::Progress(nudge(
                c.progress_interval_seconds,
                PROGRESS_STEP,
                PROGRESS_MAX,
            ))),
            Item::LongTurn => briefing(BriefingSetting::LongTurn(nudge(
                c.long_turn_seconds,
                LONG_TURN_STEP,
                LONG_TURN_MAX,
            ))),
            Item::Shadowing => briefing(BriefingSetting::Shadowing(nudge(
                c.shadowing_ms,
                SHADOWING_STEP,
                SHADOWING_MAX,
            ))),
            Item::SpeechSpeed => briefing(BriefingSetting::SpeechSpeed(nudge_speed(
                c.valid_speech_speed(),
            ))),
            Item::EnglishSpeed => ConfigurationCommands::apply_english_speed(
                &format!("{:.2}", nudge_speed(c.english_speed)),
                home,
            ),
            Item::Mode
            | Item::BriefingStyle
            | Item::BriefingStart
            | Item::Voice
            | Item::EmotionMode
            | Item::Quality
            | Item::EnglishVoice
            | Item::EnglishLevel => {
                let (mut choices, at) = self.choices(item);
                let next = step(at, choices.len(), forward);
                self.write(choices.swap_remove(next).set)
            }
        };
        self.finish(result);
    }

    fn finish(&mut self, result: Result<VoxConfiguration, ConfigurationCommandError>) {
        match result {
            Ok(config) => {
                self.config = config;
                self.clear_notice();
            }
            Err(ConfigurationCommandError::CorruptConfig(_)) => {
                self.set_notice(CORRUPT.to_string(), true)
            }
            Err(_) => self.set_notice(SAVE_FAILED.to_string(), true),
        }
    }
}

fn launch_agent_installed(home: &Path) -> bool {
    VoxPaths::for_home(home).launch_agent_url.exists()
}

fn send_control(home: &Path, control: &Control) -> Result<(), vox_core::UnixSocketError> {
    UnixSocketClient::new(VoxPaths::for_home(home).socket_url).send_control(control)
}

/// 이름·설명·섹션 어디에든 모든 단어가 들어 있는 항목.
fn search_items(query: &str, service: ServiceState) -> Vec<(Tab, Item)> {
    let query = query.to_lowercase();
    Tab::ALL
        .iter()
        .flat_map(|tab| tab.items().iter().map(move |item| (*tab, *item)))
        .filter(|(tab, item)| {
            let text = format!(
                "{} {} {}",
                tab.title(),
                item.label(service),
                item.description(service)
            )
            .to_lowercase();
            query.split_whitespace().all(|word| text.contains(word))
        })
        .collect()
}

fn step(at: usize, len: usize, forward: bool) -> usize {
    if forward {
        (at + 1) % len
    } else {
        (at + len - 1) % len
    }
}

pub type Preview = fn(&Path, String, bool) -> Result<(), &'static str>;
/// 화면에 그대로 보여 줄 성공·실패 문장을 돌려주는 명령. 터미널에 직접 출력하면 안 된다.
pub type Command = fn(&Path) -> Result<String, String>;

#[derive(Clone, Copy)]
pub struct Commands {
    pub start: Command,
    pub restart: Command,
    pub stop: Command,
    pub install: Command,
}

/// 백그라운드 스레드에서 항목 하나를 실행한다.
fn run_item(
    home: &Path,
    item: Item,
    service: ServiceState,
    commands: Commands,
) -> Result<String, String> {
    match item {
        Item::Download => {
            prepare_model(home)?;
            // 받은 모델은 데몬이 다시 떠야 쓰인다. 서비스가 아직 없으면 다음 문제로 안내한다.
            if launch_agent_installed(home) {
                (commands.restart)(home)?;
            }
            Ok("Voice model is ready.".into())
        }
        Item::Power if service.is_running() => (commands.stop)(home),
        Item::Power => (commands.start)(home),
        Item::Restart => (commands.restart)(home),
        Item::Install => (commands.install)(home),
        _ => Ok(String::new()),
    }
}

fn busy_label(item: Item, service: ServiceState) -> &'static str {
    match item {
        Item::Download => "Setting up the voice model",
        Item::Power if service.is_running() => "Stopping the daemon",
        Item::Power => "Starting the daemon",
        Item::Restart => "Restarting the daemon",
        _ => "Connecting agents",
    }
}

fn prepare_model(home: &Path) -> Result<(), String> {
    let engine = TtsEngine::VoxCpm2;
    download_ui_model(home, engine, &vox_core::LiveRuntimeCommands, &|_| {}).map_err(|error| {
        let (component, code) = error.record_parts();
        let _ = vox_core::Diagnostics::new(home).record_error(component, code, &error.detail());
        match error {
            RuntimeInitError::UvMissing => "Missing uv. Run 'brew install uv' and retry.".into(),
            RuntimeInitError::DiskSpace { needed, .. } => format!(
                "Not enough space. Need {:.1} GiB.",
                needed as f64 / 1073741824.0
            ),
            _ => format!("Failed: {}. Run 'vox doctor'.", error.code()),
        }
    })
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
    let mut job: Option<std::thread::JoinHandle<Result<String, String>>> = None;
    let mut opened = false;
    let result = loop {
        if let Some(handle) = job.take_if(|handle| handle.is_finished()) {
            state.busy = None;
            match handle.join() {
                Ok(Ok(text)) => state.set_notice(text, false),
                Ok(Err(text)) => state.set_notice(text, true),
                Err(_) => state.set_notice("Failed. Run 'vox doctor'.".into(), true),
            }
        }
        state.reload();
        let (service, rows) = status(state.downloading().then_some(TtsEngine::VoxCpm2));
        state.issue = state.find_issue(service).filter(|_| state.busy.is_none());
        if !std::mem::replace(&mut opened, true) {
            if let Some(issue) = state.issue {
                state.go_to(issue.item);
            }
        }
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
        match state.handle_key(key, service) {
            Effect::None => {}
            Effect::Quit => break Ok(()),
            Effect::Skip => match send_control(home, &Control::Skip) {
                Ok(()) => state.set_notice("Skipped.".into(), false),
                Err(_) => state.set_notice("The daemon isn't responding.".into(), true),
            },
            Effect::Preview { voice, english } => {
                let name = display_voice_name(&voice);
                match preview(home, voice, english) {
                    Ok(()) => {
                        let language = if english { "English" } else { "Korean" };
                        state.set_notice(format!("Previewing {name} ({language})..."), false)
                    }
                    Err(error) => state.set_notice(error.to_string(), true),
                }
            }
            Effect::Run(item) => {
                state.busy = Some(Busy {
                    item,
                    label: busy_label(item, service),
                    since: std::time::Instant::now(),
                });
                let home = home.to_owned();
                job = Some(std::thread::spawn(move || {
                    run_item(&home, item, service, commands)
                }));
            }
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

    let downloading = state.downloading();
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

    draw_header(frame, header, subheader, state, service, status);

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

    if let Some(busy) = state.busy.filter(|_| downloading) {
        draw_progress_gauge(frame, progress, state, TtsEngine::VoxCpm2, busy.since);
    }

    draw_details(frame, details, state, service);
    draw_hints(frame, hints, state);

    if let Some(search) = &state.search {
        draw_search(frame, screen, state, search, service);
    }
    if let Some(picker) = &state.picker {
        draw_picker(frame, screen, state, picker);
    }
    if let Some(confirm) = &state.confirm {
        draw_confirm(frame, screen, confirm);
    }
    if state.help {
        draw_help(frame, screen);
    }
}

fn draw_header(
    frame: &mut Frame,
    header: Rect,
    subheader: Rect,
    state: &QuickSettings,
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
    if state.config.muted {
        head_spans.push(" · Muted".yellow().bold());
    }
    frame.render_widget(Line::from(head_spans), header);

    // 문제가 있으면 모델·지연 대신 무엇이 막혔고 어떻게 푸는지를 보여 준다.
    if let Some(issue) = state.issue {
        frame.render_widget(
            Line::from(vec![
                format!(" ▲ {}. ", issue.text).yellow().bold(),
                "Press f to fix".yellow(),
            ]),
            subheader,
        );
        return;
    }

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
    // 영어 설정은 영어로 말할 때만 쓰인다. 바꿔도 달라지지 않는 이유를 제목에서 알린다.
    let note = if tab == Tab::English && !state.config.english {
        "· Language is Korean "
    } else {
        ""
    };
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
                .title(format!(" {} · {} {note}", tab.title(), items.len()).bold()),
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
    } else if let Some(busy) = state.busy {
        let seconds = busy.since.elapsed().as_secs();
        Line::from(format!(" {}... {seconds}s", busy.label).yellow())
    } else {
        Line::from(format!(" {}", state.hint(state.item(), service)).fg(MINT))
    };
    frame.render_widget(
        Paragraph::new(line).wrap(Wrap { trim: true }),
        wrap_area(area),
    );
}

fn draw_hints(frame: &mut Frame, area: Rect, state: &QuickSettings) {
    let text = if state.busy.is_some() {
        " ↑↓ Move   Tab/1–5 Section   / Search\n Ctrl+C Quit"
    } else if area.width < 60 {
        " ↑↓ Move   ←→ Change   Enter Open\n / Search   ? Help   q Quit"
    } else {
        " ↑↓ Move   ←→ Change   Enter Open   Tab/1–5 Section   / Search\n p Preview   m Mute   s Skip speech   ? Help   q Quit"
    };
    frame.render_widget(Paragraph::new(text).bold(), area);
}

fn popup_area(screen: Rect, width: u16, height: u16) -> Rect {
    let (width, height) = (screen.width.min(width), screen.height.min(height));
    Rect {
        x: screen.x + (screen.width - width) / 2,
        y: screen.y + (screen.height - height) / 2,
        width,
        height,
    }
}

/// 화면 가운데에 뜨는 목록 창. 행은 (이름, 설명)이고 아래 테두리에 키를 적는다.
fn draw_popup(
    frame: &mut Frame,
    screen: Rect,
    title: String,
    rows: Vec<(String, String)>,
    selected: Option<usize>,
    keys: &'static str,
) {
    let area = popup_area(screen, 64, rows.len().max(1) as u16 + 2);
    let column = rows
        .iter()
        .map(|(label, _)| Line::from(label.as_str()).width())
        .max()
        .unwrap_or(0);
    let items: Vec<ListItem> = rows
        .into_iter()
        .map(|(label, note)| {
            let gap = " ".repeat(column - Line::from(label.as_str()).width() + 2);
            ListItem::new(Line::from(vec![label.into(), gap.into(), note.fg(SLATE)]))
        })
        .collect();
    let list = List::new(items)
        .block(
            Block::bordered()
                .border_style(MINT)
                .title(title.bold())
                .title_bottom(keys.fg(SLATE)),
        )
        .highlight_style(Style::default().bg(SELECTED).bold())
        .highlight_symbol("▌ ");
    frame.render_widget(Clear, area);
    let mut list_state = ListState::default().with_selected(selected);
    frame.render_stateful_widget(list, area, &mut list_state);
}

fn draw_picker(frame: &mut Frame, screen: Rect, state: &QuickSettings, picker: &Picker) {
    let (choices, current) = state.choices(picker.item);
    let rows = choices
        .into_iter()
        .enumerate()
        .map(|(index, choice)| {
            let mark = if index == current { "●" } else { " " };
            (format!("{mark} {}", choice.label), choice.note)
        })
        .collect();
    let keys = if matches!(picker.item, Item::Voice | Item::EnglishVoice) {
        " Enter Choose   p Preview   Esc Cancel "
    } else {
        " Enter Choose   Esc Cancel "
    };
    let title = format!(" {} ", picker.item.label(ServiceState::On));
    draw_popup(frame, screen, title, rows, Some(picker.at), keys);
}

fn draw_search(
    frame: &mut Frame,
    screen: Rect,
    state: &QuickSettings,
    search: &Search,
    service: ServiceState,
) {
    let rows: Vec<_> = search_items(&search.query, service)
        .into_iter()
        .map(|(tab, item)| {
            let value = match item {
                Item::Power | Item::Restart | Item::Install => String::new(),
                _ => format!(" · {}", state.value_text(item)),
            };
            (
                item.label(service).to_string(),
                format!("{}{value}", tab.title()),
            )
        })
        .collect();
    let (rows, selected) = if rows.is_empty() {
        (
            vec![("No matching settings".to_string(), String::new())],
            None,
        )
    } else {
        (rows, Some(search.at))
    };
    let title = format!(" Search: {}▏ ", search.query);
    let keys = " Type to filter   ↑↓ Move   Enter Go   Esc Close ";
    draw_popup(frame, screen, title, rows, selected, keys);
}

fn draw_help(frame: &mut Frame, screen: Rect) {
    let rows = [
        ("↑ ↓", "Move between settings"),
        ("← →", "Change the value"),
        ("Enter", "Open the list of choices, or run the action"),
        ("Tab, 1–5", "Switch sections"),
        ("/", "Search every setting"),
        ("p", "Preview the voice"),
        ("m", "Mute or unmute everything"),
        ("s", "Skip what is playing now"),
        ("f", "Fix the problem shown at the top"),
        ("r", "Restart the daemon"),
        ("i", "Install hooks and MCP"),
        ("q", "Quit. Changes are already saved"),
    ]
    .map(|(key, text)| (key.to_string(), text.to_string()));
    draw_popup(
        frame,
        screen,
        " Keys ".into(),
        rows.into(),
        None,
        " Any key closes ",
    );
}

fn draw_confirm(frame: &mut Frame, screen: Rect, confirm: &Confirm) {
    let area = popup_area(screen, 58, 9);
    let button = |label: &'static str, on: bool| {
        if on {
            label.black().bg(MINT).bold()
        } else {
            label.fg(SLATE)
        }
    };
    let block = Block::bordered()
        .border_style(MINT)
        .title(format!(" {} ", confirm.title).bold())
        .title_bottom(" ←→ Select   Enter Confirm   Esc Cancel ".fg(SLATE));
    let inner = block.inner(area);
    let [_, first, second, third, _, buttons] = Layout::vertical([Length(1); 6]).areas(inner);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    let [a, b, c] = &confirm.lines;
    frame.render_widget(Line::from(format!(" {a}")).bold(), first);
    frame.render_widget(Line::from(format!(" {b}")).fg(SLATE), second);
    frame.render_widget(Line::from(format!(" {c}")).yellow(), third);
    frame.render_widget(
        Line::from(vec![
            button("  Yes (y)  ", confirm.yes),
            "   ".into(),
            button("  No (n)  ", !confirm.yes),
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
        state.go_to(Item::Voice);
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
            "Voice · 4",
            "▌ ",
            "p Preview",
            "/ Search",
            "? Help",
            "q Quit",
        ] {
            assert!(text.contains(needle), "{needle} missing:\n{text}");
        }
    }

    fn press(state: &mut QuickSettings, code: KeyCode, service: ServiceState) -> Effect {
        state.handle_key(KeyEvent::new(code, KeyModifiers::NONE), service)
    }

    fn type_text(state: &mut QuickSettings, text: &str) {
        for c in text.chars() {
            assert_eq!(
                press(state, KeyCode::Char(c), ServiceState::On),
                Effect::None
            );
        }
    }

    #[test]
    fn service_actions_confirm_in_place_and_run_the_matching_command() {
        let commands = Commands {
            start: |_| Ok("start".into()),
            restart: |_| Ok("restart".into()),
            stop: |_| Ok("stop".into()),
            install: |_| Ok("install".into()),
        };
        let home = tempfile::tempdir().unwrap();
        let on = ServiceState::On;
        for (item, title, expected) in [
            (Item::Power, "Stop the daemon?", "stop"),
            (Item::Restart, "Restart the daemon?", "restart"),
            (Item::Install, "Install hooks & MCP?", "install"),
        ] {
            let mut state = state_at(home.path(), item);
            // 화살표는 실행하지 않는다.
            press(&mut state, KeyCode::Right, on);
            assert!(state.confirm.is_none());
            assert_eq!(press(&mut state, KeyCode::Enter, on), Effect::None);
            assert!(all_text(&render(&state)).contains(title));
            assert_eq!(press(&mut state, KeyCode::Enter, on), Effect::Run(item));
            assert_eq!(
                run_item(home.path(), item, on, commands).as_deref(),
                Ok(expected)
            );
            // Esc는 취소다.
            press(&mut state, KeyCode::Enter, on);
            assert_eq!(press(&mut state, KeyCode::Esc, on), Effect::None);
            assert!(state.confirm.is_none());
        }
        // 꺼져 있으면 묻지 않고 바로 시작한다.
        for off in [ServiceState::Off, ServiceState::Warning { running: false }] {
            let mut state = state_at(home.path(), Item::Power);
            assert_eq!(
                press(&mut state, KeyCode::Enter, off),
                Effect::Run(Item::Power)
            );
            assert_eq!(
                run_item(home.path(), Item::Power, off, commands).as_deref(),
                Ok("start")
            );
        }
    }

    #[test]
    fn issue_names_the_first_blocker_and_f_jumps_to_its_fix() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.issue = state.find_issue(ServiceState::Off);
        assert_eq!(state.issue.unwrap().item, Item::Download);
        let text = all_text(&render(&state));
        assert!(text.contains("Voice model isn't set up yet"), "{text}");
        assert!(text.contains("Press f to fix"), "{text}");

        press(&mut state, KeyCode::Char('f'), ServiceState::Off);
        assert_eq!(state.item(), Item::Download);
        assert_eq!(state.confirm.as_ref().unwrap().item, Item::Download);

        state.confirm = None;
        state.issue = None;
        press(&mut state, KeyCode::Char('f'), ServiceState::On);
        assert_eq!(state.message.as_deref(), Some("Everything is working."));
    }

    #[test]
    fn picker_lists_choices_and_saves_only_on_enter() {
        let home = tempfile::tempdir().unwrap();
        let on = ServiceState::On;
        let mut state = state_at(home.path(), Item::Voice);
        press(&mut state, KeyCode::Enter, on);
        let text = all_text(&render(&state));
        for part in ["● Announcer", "Rotate", "Deep Male", "Deep calm narrator"] {
            assert!(text.contains(part), "{part}:\n{text}");
        }
        press(&mut state, KeyCode::Down, on);
        assert_eq!(
            press(&mut state, KeyCode::Char('p'), on),
            Effect::Preview {
                voice: "warm_female".into(),
                english: false
            }
        );
        press(&mut state, KeyCode::Esc, on);
        assert_eq!(state.config.companion_voice.as_deref(), Some("announcer"));

        press(&mut state, KeyCode::Enter, on);
        press(&mut state, KeyCode::Down, on);
        press(&mut state, KeyCode::Enter, on);
        assert!(state.picker.is_none());
        assert_eq!(
            saved(home.path()).companion_voice.as_deref(),
            Some("warm_female")
        );

        // 고르는 항목은 모두 창이 열리고, 지금 값이 표시된다.
        for item in Tab::ALL.iter().flat_map(|tab| tab.items()) {
            let (choices, at) = state.choices(*item);
            assert!(choices.is_empty() || at < choices.len(), "{item:?}");
        }
    }

    #[test]
    fn search_finds_settings_in_any_section_and_jumps_there() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        press(&mut state, KeyCode::Char('/'), ServiceState::On);
        // 단축키 글자도 검색어로 들어간다.
        type_text(&mut state, "chimes");
        let text = all_text(&render(&state));
        assert!(
            text.contains("Sound cues") && text.contains("General"),
            "{text}"
        );
        for _ in 0.."chimes".len() {
            press(&mut state, KeyCode::Backspace, ServiceState::On);
        }
        type_text(&mut state, "project");
        press(&mut state, KeyCode::Enter, ServiceState::On);
        assert!(state.search.is_none());
        assert_eq!(state.item(), Item::SessionLabel);

        press(&mut state, KeyCode::Char('/'), ServiceState::On);
        type_text(&mut state, "zzz");
        assert!(all_text(&render(&state)).contains("No matching settings"));
        press(&mut state, KeyCode::Down, ServiceState::On);
        press(&mut state, KeyCode::Enter, ServiceState::On);
        assert!(state.search.is_some());
        press(&mut state, KeyCode::Esc, ServiceState::On);
        assert!(state.search.is_none());
    }

    #[test]
    fn settings_that_needed_json_edits_are_now_on_screen() {
        let home = tempfile::tempdir().unwrap();
        for item in [
            Item::Earcons,
            Item::Reminder,
            Item::SessionLabel,
            Item::TeamNotices,
            Item::PermissionRelay,
            Item::LongTurn,
        ] {
            state_at(home.path(), item).apply(Action::Next);
        }
        let config = saved(home.path());
        assert!(!config.earcons && !config.session_label);
        assert!(config.briefing_reminder && config.team_notices && config.permission_relay);
        assert_eq!(config.long_turn_seconds, 70);
    }

    #[test]
    fn muting_also_stops_current_and_queued_speech() {
        // 유닉스 소켓 경로 길이 제한 때문에 짧은 임시 경로를 쓴다.
        let home = tempfile::Builder::new()
            .prefix("vx")
            .tempdir_in("/tmp")
            .unwrap();
        let server =
            vox_core::UnixSocketServer::new(VoxPaths::for_home(home.path()).socket_url).unwrap();
        let received = std::thread::spawn(move || server.accept().unwrap());
        let mut state = QuickSettings::load(home.path());
        press(&mut state, KeyCode::Char('m'), ServiceState::On);
        assert!(saved(home.path()).muted);
        assert_eq!(
            received.join().unwrap(),
            vox_core::Inbound::Control(Control::SkipAll)
        );
        assert!(all_text(&render(&state)).contains("· Muted"));
    }

    #[test]
    fn external_edits_show_up_without_reopening() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        set(home.path(), BriefingSetting::Progress(200));
        state.reload();
        assert_eq!(state.value_text(Item::Progress), "200s");
        write_broken(home.path());
        state.reload();
        assert_eq!(state.message.as_deref(), Some(CORRUPT));
        std::fs::remove_file(VoxPaths::for_home(home.path()).config_url).unwrap();
        state.reload();
        assert_eq!(state.message, None);
    }

    #[test]
    fn running_job_allows_browsing_but_not_changes() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        state.busy = Some(Busy {
            item: Item::Restart,
            label: "Restarting the daemon",
            since: std::time::Instant::now(),
        });
        press(&mut state, KeyCode::Enter, ServiceState::On);
        assert!(!saved(home.path()).muted);
        assert_eq!(
            press(&mut state, KeyCode::Char('q'), ServiceState::On),
            Effect::None
        );
        press(&mut state, KeyCode::Tab, ServiceState::On);
        assert_eq!(state.current_tab(), Tab::Voice);
        assert!(all_text(&render(&state)).contains("Restarting the daemon..."));
    }

    #[test]
    fn help_lists_keys_and_any_key_closes_it() {
        let home = tempfile::tempdir().unwrap();
        let mut state = QuickSettings::load(home.path());
        press(&mut state, KeyCode::Char('?'), ServiceState::On);
        assert!(all_text(&render(&state)).contains("Search every setting"));
        assert_eq!(
            press(&mut state, KeyCode::Char('q'), ServiceState::On),
            Effect::None
        );
        assert!(!state.help);
    }

    #[test]
    fn popups_fit_the_smallest_supported_terminal() {
        let home = tempfile::tempdir().unwrap();
        let on = ServiceState::On;
        for key in ['/', '?'] {
            let mut state = QuickSettings::load(home.path());
            press(&mut state, KeyCode::Char(key), on);
            render_at(&state, 36, 10);
        }
        for item in [Item::Voice, Item::Restart, Item::Download] {
            let mut state = state_at(home.path(), item);
            press(&mut state, KeyCode::Enter, on);
            render_at(&state, 36, 10);
        }
    }

    #[test]
    fn compact_layout_tracks_tab_and_small_terminal_shows_resize_hint() {
        let home = tempfile::tempdir().unwrap();
        let mut state = state_at(home.path(), Item::Voice);
        assert!(!state.preview_english());
        state.config.english = false;
        state.go_to(Item::EnglishVoice);
        assert!(state.preview_english());
        let compact = all_text(&render_at(&state, 44, 20));
        for value in ["3 English", "Announcer", "0.90×", "Language is Korean"] {
            assert!(compact.contains(value), "{compact}");
        }
        let tiny = all_text(&render_at(&state, 30, 8));
        assert!(tiny.contains("36×10"), "{tiny}");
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
        let basic = all_text(&render_tab(0));
        assert!(basic.contains("○ Off") && basic.contains("● On"));
    }

    #[test]
    fn download_modal_and_gauge_match_xpub_interaction() {
        let home = tempfile::tempdir().unwrap();
        let on = ServiceState::On;
        let mut state = state_at(home.path(), Item::Download);
        press(&mut state, KeyCode::Enter, on);
        let modal_text = all_text(&render(&state));
        for part in ["Set up VoxCPM2?", "Yes (y)", "No (n)", "VoxCPM2-8bit"] {
            assert!(modal_text.contains(part), "{part}:\n{modal_text}");
        }
        // 기본 선택은 No(안전): 바로 Enter는 시작하지 않는다.
        assert_eq!(press(&mut state, KeyCode::Enter, on), Effect::None);
        assert!(state.confirm.is_none());

        // 다시 열어 Right → Enter로 시작한다.
        press(&mut state, KeyCode::Enter, on);
        press(&mut state, KeyCode::Right, on);
        assert_eq!(
            press(&mut state, KeyCode::Enter, on),
            Effect::Run(Item::Download)
        );

        let target = TtsEngine::VoxCpm2;
        state.busy = Some(Busy {
            item: Item::Download,
            label: "Setting up the voice model",
            since: std::time::Instant::now(),
        });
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
        let last = Tab::General.items().len() - 1;
        state.apply(Action::Up);
        assert_eq!(state.selected, last);
        state.apply(Action::Down);
        assert_eq!(state.selected, 0);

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
        assert_eq!(
            action_for(key(KeyCode::Char('r'))),
            Some(Action::Run(Item::Restart))
        );
        assert_eq!(
            action_for(key(KeyCode::Char('i'))),
            Some(Action::Run(Item::Install))
        );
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
        press(&mut state, KeyCode::Enter, ServiceState::On);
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
        for item in Tab::ALL.iter().flat_map(|tab| tab.items()) {
            if matches!(
                item,
                Item::Download | Item::Power | Item::Restart | Item::Install
            ) {
                continue;
            }
            state.go_to(*item);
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
