// 설치·데몬·제어 명령 파싱
use crate::mcp_speak_tool::CommandError;
use crate::vox_version::VoxVersion;
use std::collections::HashSet;

/// 프로세스 진입 모드. 에이전트는 `hook`/`mcp`를, 사람은 CLI를 쓴다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoxCommand {
    Install {
        codex: bool,
        claude: bool,
        grok: bool,
        gemini: bool,
        repair: bool,
    },
    Uninstall {
        codex: bool,
        claude: bool,
        grok: bool,
        gemini: bool,
    },
    /// MLX 워커 런타임·모델 준비. `repair`는 어긋난 부분만 다시 만든다.
    Init {
        repair: bool,
    },
    Daemon,
    Start,
    Stop,
    Restart,
    Status {
        line: bool,
    },
    /// `off`·`on`·`list`·`clear` 중 하나.
    Session(String),
    /// 없앤 설정 명령(`mute`·`mode`·`briefing` 등). `vox ui`로 안내한다.
    MovedToUi,
    Skip {
        all: bool,
    },
    Replay(u8),
    Allow(Option<String>),
    Deny(Option<String>),
    Doctor,
    Ui,
    Hook {
        source: String,
    },
    Mcp,
    Help,
    Version,
}

impl VoxCommand {
    pub fn english_voices() -> Vec<&'static str> {
        let mut voices: Vec<_> = crate::VoiceCatalog::allowed_voice_ids()
            .iter()
            .map(String::as_str)
            .filter(|id| id.starts_with(char::is_lowercase))
            .collect();
        voices.sort_unstable();
        voices
    }

    pub fn usage_text() -> String {
        format!(
            "vox {version}\n\n{body}",
            version = VoxVersion::CURRENT,
            body = concat!(
                "로컬 음성 브리핑을 관리합니다.\n\n",
                "사용법\n",
                "  vox <명령> [옵션]\n",
                "  vox help                       이 도움말 보기\n",
                "  vox --version                  버전 확인\n\n",
                "서비스\n",
                "  vox status [--line]            상태 확인 (한 줄: --line)\n",
                "  vox doctor                     설치와 연결 진단\n",
                "  vox start                      서비스 시작\n",
                "  vox stop                       서비스 중지\n",
                "  vox restart                    재시작 (재생 기록 초기화)\n",
                "  vox daemon                     데몬 직접 실행\n\n",
                "설정\n",
                "  vox ui                         설정 화면 (모든 설정은 여기서)\n",
                "  vox session off|on|list|clear  세션별 음소거 관리\n",
                "    off/on은 5분 안에 다음 프롬프트를 보낸 세션에 적용됩니다.\n",
                "    Claude Code에서는 ! vox session off를 사용하세요.\n\n",
                "재생\n",
                "  vox skip [--all]               발화 중지 (--all: 대기열 포함)\n",
                "  vox replay [n]                 최근 발화 재생 (1-10, 기본 1)\n\n",
                "설치\n",
                "  vox install [--codex] [--claude] [--grok] [--gemini] [--repair]\n",
                "  vox init [--repair]            음성 런타임과 모델 준비 (uv 필요)\n",
                "  vox uninstall [--codex] [--claude] [--grok] [--gemini]\n",
                "    Gemini CLI는 --gemini로 선택 설치합니다.\n\n",
                "에이전트 연동\n",
                "  vox allow [id]                 Claude 권한 중계 승인\n",
                "  vox deny [id]                  Claude 권한 중계 거부\n",
                "  vox mcp                        MCP 서버 실행\n",
                "  vox hook --source <codex|claude|grok|gemini>\n",
                "    호스트 훅 실행",
            )
        )
    }

    pub fn parse(arguments: &[String]) -> Result<VoxCommand, CommandError> {
        let Some(name) = arguments.first() else {
            return Ok(VoxCommand::Help);
        };
        let tail = &arguments[1..];

        match name.as_str() {
            "--help" | "-h" | "help" => {
                if !tail.is_empty() {
                    return Err(CommandError::Usage("help accepts no arguments".to_string()));
                }
                Ok(VoxCommand::Help)
            }
            "--version" | "-V" | "version" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Version)
            }
            "install" => {
                Self::require_only(
                    tail,
                    &["--codex", "--claude", "--grok", "--gemini", "--repair"],
                )?;
                Ok(VoxCommand::Install {
                    codex: tail.iter().any(|a| a == "--codex"),
                    claude: tail.iter().any(|a| a == "--claude"),
                    grok: tail.iter().any(|a| a == "--grok"),
                    gemini: tail.iter().any(|a| a == "--gemini"),
                    repair: tail.iter().any(|a| a == "--repair"),
                })
            }
            "uninstall" => {
                Self::require_only(tail, &["--codex", "--claude", "--grok", "--gemini"])?;
                Ok(VoxCommand::Uninstall {
                    codex: tail.iter().any(|a| a == "--codex"),
                    claude: tail.iter().any(|a| a == "--claude"),
                    grok: tail.iter().any(|a| a == "--grok"),
                    gemini: tail.iter().any(|a| a == "--gemini"),
                })
            }
            "init" => {
                Self::require_only(tail, &["--repair"])?;
                Ok(VoxCommand::Init {
                    repair: !tail.is_empty(),
                })
            }
            "daemon" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Daemon)
            }
            "start" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Start)
            }
            "stop" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Stop)
            }
            "restart" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Restart)
            }
            "status" => {
                Self::require_only(tail, &["--line"])?;
                Ok(VoxCommand::Status {
                    line: !tail.is_empty(),
                })
            }
            "doctor" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Doctor)
            }
            "ui" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Ui)
            }
            "session" => match tail {
                [action] if ["off", "on", "list", "clear"].contains(&action.as_str()) => {
                    Ok(VoxCommand::Session(action.clone()))
                }
                _ => Err(CommandError::Usage(
                    "session requires one of off, on, list, clear".to_string(),
                )),
            },
            // 설정은 vox ui로 옮겼다. 옛 명령은 인자와 상관없이 안내만 한다.
            "mute" | "mode" | "companion" | "dnd" | "mic" | "voice" | "briefing" | "english" => {
                Ok(VoxCommand::MovedToUi)
            }
            "skip" => {
                Self::require_only(tail, &["--all"])?;
                if tail.len() > 1 {
                    return Err(CommandError::Usage("skip accepts only --all".to_string()));
                }
                Ok(VoxCommand::Skip {
                    all: !tail.is_empty(),
                })
            }
            "replay" => {
                let count = match tail {
                    [] => 1,
                    [value] => value
                        .parse::<u8>()
                        .ok()
                        .filter(|n| {
                            (1..=crate::daemon_control::Control::MAXIMUM_REPLAY).contains(n)
                        })
                        .ok_or_else(|| {
                            CommandError::Usage("replay count must be 1-10".to_string())
                        })?,
                    _ => return Err(CommandError::Usage("replay accepts one count".to_string())),
                };
                Ok(VoxCommand::Replay(count))
            }
            "allow" | "deny" => {
                let id = match tail {
                    [] => None,
                    [id] if crate::permission_relay::PermissionRelay::is_valid_request_id(id) => {
                        Some(id.clone())
                    }
                    _ => {
                        return Err(CommandError::Usage(format!(
                            "{name} accepts one five-letter request id"
                        )))
                    }
                };
                Ok(if name == "allow" {
                    VoxCommand::Allow(id)
                } else {
                    VoxCommand::Deny(id)
                })
            }
            "mcp" => {
                Self::require_empty(tail, name)?;
                Ok(VoxCommand::Mcp)
            }
            "hook" => {
                let source = Self::required_value("--source", tail)?;
                if !["codex", "claude", "grok", "gemini"].contains(&source.as_str()) {
                    return Err(CommandError::Usage(
                        "--source must be codex, claude, grok, or gemini".to_string(),
                    ));
                }
                Self::require_flag_pairs(tail, &["--source"])?;
                Ok(VoxCommand::Hook { source })
            }
            other => Err(CommandError::Usage(format!("unknown command: {other}"))),
        }
    }

    fn require_empty(arguments: &[String], command: &str) -> Result<(), CommandError> {
        if !arguments.is_empty() {
            return Err(CommandError::Usage(format!(
                "{command} accepts no arguments"
            )));
        }
        Ok(())
    }

    fn require_only(arguments: &[String], flags: &[&str]) -> Result<(), CommandError> {
        if !arguments.iter().all(|a| flags.contains(&a.as_str())) {
            return Err(CommandError::Usage("unsupported option".to_string()));
        }
        Ok(())
    }

    fn required_value(flag: &str, arguments: &[String]) -> Result<String, CommandError> {
        let Some(index) = arguments.iter().position(|a| a == flag) else {
            return Err(CommandError::Usage(format!("missing required {flag}")));
        };
        let Some(value) = arguments.get(index + 1) else {
            return Err(CommandError::Usage(format!("missing required {flag}")));
        };
        if value.starts_with("--") {
            return Err(CommandError::Usage(format!("missing required {flag}")));
        }
        Ok(value.clone())
    }

    fn require_flag_pairs(arguments: &[String], flags: &[&str]) -> Result<(), CommandError> {
        if !arguments.len().is_multiple_of(2) {
            return Err(CommandError::Usage("invalid options".to_string()));
        }
        let mut seen = HashSet::new();
        for pair in arguments.chunks(2) {
            if !flags.contains(&pair[0].as_str()) || pair[1].starts_with("--") {
                return Err(CommandError::Usage("unsupported option".to_string()));
            }
            if !seen.insert(pair[0].as_str()) {
                return Err(CommandError::Usage(format!(
                    "duplicate option: {}",
                    pair[0]
                )));
            }
        }
        Ok(())
    }
}

/// CLI가 출력하는 한국어 문장들.
pub struct CliMessages;

impl CliMessages {
    pub const SESSION_OFF_PENDING: &'static str =
        "다음 프롬프트를 보낸 세션을 음소거합니다. (5분 안에 보내세요)";
    pub const SESSION_ON_PENDING: &'static str =
        "다음 프롬프트를 보낸 세션의 음소거를 해제합니다. (5분 안에 보내세요)";
    pub const SESSION_CLEARED: &'static str = "세션 음소거를 모두 해제했습니다.";
    pub const MOVED_TO_UI: &'static str = "이 설정은 vox ui에서 바꿔 주세요.";
    pub const STARTED: &'static str = "서비스를 시작했습니다.";
    pub const STOPPED: &'static str = "서비스를 중지했습니다.";
    pub const RESTARTED: &'static str = "서비스를 다시 시작했습니다.";
    /// `vox init`은 성공했지만 데몬을 다시 띄우지 못했을 때.
    pub const INIT_RESTART_FAILED: &'static str =
        "음성 런타임은 준비되었지만 데몬을 다시 시작하지 못했습니다. `vox restart`를 실행해 주세요.";
    pub const ALREADY_RUNNING: &'static str = "이미 실행 중입니다.";
    pub const DAEMON_NOT_RUNNING: &'static str =
        "vox 데몬이 실행 중이 아닙니다. `vox start`로 시작하세요.";
    pub const DAEMON_OUTDATED: &'static str =
        "데몬이 이 명령을 지원하지 않습니다. `vox restart`로 재시작하세요.";
    pub const LAUNCH_AGENT_MISSING: &'static str =
        crate::runtime_installer::LAUNCH_AGENT_MISSING_MESSAGE;
    pub const EXECUTABLE_PATH_IS_DIRECTORY: &'static str =
        crate::runtime_installer::EXECUTABLE_PATH_IS_DIRECTORY_MESSAGE;

    pub const NO_PENDING_PERMISSION: &'static str = "대기 중인 승인 요청이 없습니다.";
    pub const PERMISSION_ALLOWED: &'static str = "승인했습니다.";
    pub const PERMISSION_DENIED: &'static str = "거부했습니다.";
    pub const CANCELLED: &'static str = "취소했습니다.";

    pub fn permission_summary(tool_name: &str, description: &str) -> String {
        format!("{tool_name}: {description}")
    }

    pub fn choose_permission(command: &str) -> String {
        format!("대기 중인 요청이 여럿입니다. id를 지정하세요. 예: vox {command} <id>")
    }

    pub fn confirm_permission(allow: bool) -> &'static str {
        if allow {
            "승인할까요? [y/N] "
        } else {
            "거부할까요? [y/N] "
        }
    }

    pub fn start_failed(code: &str) -> String {
        format!("서비스를 시작하지 못했습니다. `vox doctor`로 확인해 주세요. ({code})")
    }

    pub fn stop_failed(code: &str) -> String {
        format!("서비스를 중지하지 못했습니다. `vox doctor`로 확인해 주세요. ({code})")
    }

    pub fn command_failed(code: &str) -> String {
        format!("명령을 끝내지 못했습니다. `vox doctor`로 확인해 주세요. ({code})")
    }

    pub fn daemon_run_failed(code: &str) -> String {
        format!("데몬이 실행 중 멈췄습니다. `vox doctor`로 확인해 주세요. ({code})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::configuration::BriefingSetting;

    fn parse(args: &[&str]) -> Result<VoxCommand, CommandError> {
        VoxCommand::parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn briefing_commands_persist_settings_and_preserve_existing_preferences() {
        use crate::configuration::{ConfigurationCommands, VoxConfiguration};
        let home = tempfile::tempdir().unwrap();
        let path = crate::paths::VoxPaths::for_home(home.path()).config_url;
        let original: VoxConfiguration =
            serde_json::from_str(r#"{"english":true,"englishSpeed":1.2}"#).unwrap();
        assert_eq!(original.briefing_style, "explain");
        assert!(original.briefing_start && original.briefing_resume);
        assert_eq!(original.progress_interval_seconds, 90);
        assert_eq!(original.english_level, "B1");
        assert!(original.english_terms);
        assert_eq!(original.shadowing_ms, 1800);
        assert!(VoxConfiguration::default().english);
        assert_eq!(original.english_voice, "announcer");
        assert!(!original.briefing_start_always);
        original.save(&path).unwrap();
        for setting in [
            BriefingSetting::Style("explain".into()),
            BriefingSetting::Start(false),
            BriefingSetting::Resume(false),
            BriefingSetting::Progress(0),
            BriefingSetting::EnglishEngine(crate::tts_engine::TtsEngine::VoxCpm2),
            BriefingSetting::EnglishVoice("bright_female".into()),
            BriefingSetting::Level("A2".into()),
            BriefingSetting::Terms(true),
            BriefingSetting::Repeat(true),
            BriefingSetting::Bilingual(true),
            BriefingSetting::Shadowing(5000),
        ] {
            ConfigurationCommands::apply_briefing(setting, home.path()).unwrap();
        }
        assert_eq!(
            VoxConfiguration::load_strict(&path).unwrap(),
            VoxConfiguration {
                briefing_style: "explain".into(),
                briefing_start: false,
                briefing_resume: false,
                progress_interval_seconds: 0,
                english_level: "A2".into(),
                english_engine: crate::tts_engine::TtsEngine::VoxCpm2,
                english_voice: "bright_female".into(),
                english_terms: true,
                english_repeat: true,
                english_bilingual: true,
                shadowing_ms: 5000,
                ..original
            }
        );
    }

    #[test]
    fn english_model_and_start_policies_switch_without_resetting_voice() {
        let home = tempfile::tempdir().unwrap();
        let apply = |setting| {
            crate::configuration::ConfigurationCommands::apply_briefing(setting, home.path())
                .unwrap()
        };
        apply(BriefingSetting::EnglishEngine(
            crate::tts_engine::TtsEngine::VoxCpm2,
        ));
        assert_eq!(
            apply(BriefingSetting::EnglishVoice("rotate".into())).english_voice,
            "rotate"
        );
        for on in [true, false] {
            let config = apply(BriefingSetting::StartAlways);
            assert!(config.briefing_start && config.briefing_start_always);
            let config = apply(BriefingSetting::Start(on));
            assert_eq!(config.briefing_start, on);
            assert!(!config.briefing_start_always);
        }
    }

    #[test]
    fn setting_commands_point_to_ui() {
        for name in [
            "mute",
            "mode",
            "companion",
            "dnd",
            "mic",
            "voice",
            "briefing",
            "english",
        ] {
            assert_eq!(parse(&[name]), Ok(VoxCommand::MovedToUi), "{name}");
            assert_eq!(parse(&[name, "on"]), Ok(VoxCommand::MovedToUi), "{name}");
        }
        assert_eq!(
            parse(&["english", "level", "B1"]),
            Ok(VoxCommand::MovedToUi)
        );
        let usage = VoxCommand::usage_text();
        for gone in [
            "vox mute",
            "vox mode",
            "vox briefing",
            "vox english",
            "vox voice",
        ] {
            assert!(!usage.contains(gone), "{gone}");
        }
        assert!(usage.contains("vox ui") && usage.contains("vox session"));
    }

    #[test]
    fn empty_arguments_print_help() {
        assert_eq!(parse(&[]), Ok(VoxCommand::Help));
    }

    #[test]
    fn help_still_available() {
        assert_eq!(parse(&["help"]), Ok(VoxCommand::Help));
        assert_eq!(parse(&["--version"]), Ok(VoxCommand::Version));
        assert_eq!(parse(&["-V"]), Ok(VoxCommand::Version));
        assert_eq!(parse(&["-h"]), Ok(VoxCommand::Help));
    }

    #[test]
    fn parses_daemon_controls() {
        assert_eq!(parse(&["daemon"]), Ok(VoxCommand::Daemon));
        assert_eq!(parse(&["start"]), Ok(VoxCommand::Start));
        assert_eq!(parse(&["stop"]), Ok(VoxCommand::Stop));
        assert_eq!(parse(&["restart"]), Ok(VoxCommand::Restart));
        assert!(parse(&["restart", "now"]).is_err());
        assert_eq!(parse(&["status"]), Ok(VoxCommand::Status { line: false }));
        assert_eq!(
            parse(&["status", "--line"]),
            Ok(VoxCommand::Status { line: true })
        );
        assert!(parse(&["status", "--json"]).is_err());
        assert_eq!(parse(&["doctor"]), Ok(VoxCommand::Doctor));
        assert_eq!(parse(&["ui"]), Ok(VoxCommand::Ui));
        assert!(parse(&["ui", "x"]).is_err());
        assert!(VoxCommand::usage_text().contains("vox ui"));
        assert_eq!(parse(&["allow"]), Ok(VoxCommand::Allow(None)));
        assert_eq!(
            parse(&["deny", "abcde"]),
            Ok(VoxCommand::Deny(Some("abcde".to_string())))
        );
        assert!(parse(&["allow", "abcdl"]).is_err());
        assert!(parse(&["deny", "abcde", "x"]).is_err());
        assert_eq!(
            parse(&["hook", "--source", "claude"]),
            Ok(VoxCommand::Hook {
                source: "claude".to_string()
            })
        );
        assert_eq!(
            parse(&["hook", "--source", "gemini"]),
            Ok(VoxCommand::Hook {
                source: "gemini".to_string()
            })
        );
        assert!(parse(&["hook", "--source", "claude", "--source", "codex"]).is_err());
    }

    #[test]
    fn help_groups_commands_and_keeps_lines_readable_in_a_terminal() {
        let text = VoxCommand::usage_text();
        for heading in ["사용법", "서비스", "설정", "재생", "설치", "에이전트 연동"]
        {
            assert!(text.lines().any(|line| line == heading), "{heading}");
        }
        for command in [
            "vox status [--line]",
            "vox session off|on|list|clear",
            "vox replay [n]",
            "vox hook --source",
        ] {
            assert!(text.contains(command), "{command}");
        }
        assert!(!text.contains('\u{1b}'));
        assert!(text.lines().all(|line| line.chars().count() <= 78));
    }

    #[test]
    fn rejects_menubar_and_speak() {
        for name in ["menubar", "speak"] {
            assert!(parse(&[name]).is_err());
        }
    }

    #[test]
    fn rejects_invalid_control_arguments() {
        assert!(parse(&["daemon", "--extra"]).is_err());
        assert_eq!(
            parse(&["session", "off"]),
            Ok(VoxCommand::Session("off".to_string()))
        );
        assert_eq!(
            parse(&["session", "clear"]),
            Ok(VoxCommand::Session("clear".to_string()))
        );
        assert!(parse(&["session"]).is_err());
        assert!(parse(&["session", "maybe"]).is_err());
        assert!(parse(&["session", "off", "on"]).is_err());
    }

    #[test]
    fn control_messages_match_the_cli_contract() {
        assert_eq!(
            CliMessages::MOVED_TO_UI,
            "이 설정은 vox ui에서 바꿔 주세요."
        );
        assert_eq!(CliMessages::STARTED, "서비스를 시작했습니다.");
        assert_eq!(CliMessages::STOPPED, "서비스를 중지했습니다.");
        assert_eq!(CliMessages::RESTARTED, "서비스를 다시 시작했습니다.");
        assert!(CliMessages::INIT_RESTART_FAILED.contains("`vox restart`"));
        assert_eq!(CliMessages::ALREADY_RUNNING, "이미 실행 중입니다.");
        assert_eq!(
            CliMessages::LAUNCH_AGENT_MISSING,
            "LaunchAgent가 없습니다. vox install을 실행하세요."
        );
        assert_eq!(
            CliMessages::start_failed("daemon/start_failed"),
            "서비스를 시작하지 못했습니다. `vox doctor`로 확인해 주세요. (daemon/start_failed)"
        );
        assert_eq!(
            CliMessages::stop_failed("daemon/stop_failed"),
            "서비스를 중지하지 못했습니다. `vox doctor`로 확인해 주세요. (daemon/stop_failed)"
        );
        assert!(CliMessages::command_failed("app/command_failed").contains("app/command_failed"));
        assert!(!CliMessages::command_failed("app/command_failed").contains("Debug"));
        assert!(CliMessages::DAEMON_OUTDATED.contains("vox restart"));
        assert_eq!(
            CliMessages::EXECUTABLE_PATH_IS_DIRECTORY,
            "실행 파일 경로가 디렉터리입니다. ~/.local/bin/vox 를 비운 뒤 다시 설치하세요."
        );
        assert!(!VoxCommand::usage_text().to_lowercase().contains("menu bar"));
        assert!(!VoxCommand::usage_text().contains("menubar"));
    }

    #[test]
    fn parses_mcp() {
        assert_eq!(parse(&["mcp"]), Ok(VoxCommand::Mcp));
    }

    #[test]
    fn mcp_rejects_extra_arguments() {
        assert!(parse(&["mcp", "--extra"]).is_err());
    }

    #[test]
    fn parses_install_grok_flag() {
        assert_eq!(
            parse(&["install", "--grok"]),
            Ok(VoxCommand::Install {
                codex: false,
                claude: false,
                grok: true,
                gemini: false,
                repair: false
            })
        );
        assert_eq!(
            parse(&["install", "--codex", "--claude", "--grok", "--repair"]),
            Ok(VoxCommand::Install {
                codex: true,
                claude: true,
                grok: true,
                gemini: false,
                repair: true
            })
        );
    }

    #[test]
    fn parses_gemini_flags() {
        assert_eq!(
            parse(&["install", "--gemini", "--repair"]),
            Ok(VoxCommand::Install {
                codex: false,
                claude: false,
                grok: false,
                gemini: true,
                repair: true
            })
        );
        assert_eq!(
            parse(&["uninstall", "--gemini"]),
            Ok(VoxCommand::Uninstall {
                codex: false,
                claude: false,
                grok: false,
                gemini: true
            })
        );
    }

    #[test]
    fn parses_init_with_optional_repair() {
        assert_eq!(parse(&["init"]), Ok(VoxCommand::Init { repair: false }));
        assert_eq!(
            parse(&["init", "--repair"]),
            Ok(VoxCommand::Init { repair: true })
        );
        assert!(parse(&["init", "--grok"]).is_err());
    }

    #[test]
    fn parses_uninstall_grok_flag() {
        assert_eq!(
            parse(&["uninstall", "--grok"]),
            Ok(VoxCommand::Uninstall {
                codex: false,
                claude: false,
                grok: true,
                gemini: false
            })
        );
    }

    #[test]
    fn parses_skip_and_replay() {
        let parse =
            |a: &[&str]| VoxCommand::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["skip"]), Ok(VoxCommand::Skip { all: false }));
        assert_eq!(
            parse(&["skip", "--all"]),
            Ok(VoxCommand::Skip { all: true })
        );
        assert!(parse(&["skip", "--now"]).is_err());
        assert_eq!(parse(&["replay"]), Ok(VoxCommand::Replay(1)));
        assert_eq!(parse(&["replay", "3"]), Ok(VoxCommand::Replay(3)));
        assert_eq!(parse(&["replay", "10"]), Ok(VoxCommand::Replay(10)));
        for bad in [["replay", "0"], ["replay", "11"], ["replay", "x"]] {
            assert!(parse(&bad[..]).is_err(), "{bad:?}");
        }
        assert!(parse(&["replay", "1", "2"]).is_err());
        assert!(VoxCommand::usage_text().contains("vox replay [n]"));
    }
}
