// `vox hook --source <host>`가 쓰는 훅 실행기 — stdin 페이로드를 받아 stdout(JSON)을 돌려준다
use crate::configuration::VoxConfiguration;
use crate::hook_adapter::HookAdapter;
use crate::hook_engine::HookEngine;
use crate::hook_event::{HookEventName, HostSource};
use crate::paths::VoxPaths;
use crate::session_mute::SessionMuteStore;
use crate::session_state::SessionStateStore;
use crate::session_voice_rotation::SessionVoiceStore;
use crate::unix_socket::UnixSocketClient;

pub struct HookCommandRunner;

impl HookCommandRunner {
    const UNREACHABLE_COOLDOWN_SECONDS: u64 = 600;
    const UNREACHABLE_MESSAGE: &'static str =
        "vox 데몬에 연결할 수 없어 음성 브리핑이 나오지 않습니다. `vox restart`로 다시 띄우세요.";

    /// 소켓이 응답하지 않을 때만 런타임을 검사한다(해시 계산이 있어 매 훅마다 하지 않는다).
    /// 런타임이 없으면 데몬은 파킹만 하므로 `vox restart`가 아니라 `vox init`을 안내한다.
    fn unreachable_notice(
        reachable: bool,
        runtime_healthy: impl FnOnce() -> bool,
    ) -> (&'static str, &'static str) {
        if reachable || runtime_healthy() {
            ("daemon_unreachable", Self::UNREACHABLE_MESSAGE)
        } else {
            (
                "runtime_not_initialized",
                crate::runtime_init::NOT_INITIALIZED_MESSAGE,
            )
        }
    }

    /// Ghostty·Warp는 OSC 777, 그 밖(iTerm2·WezTerm 등)은 OSC 9. 본문의 제어 문자와 `;`는 걸러 시퀀스를 깨지 않는다.
    pub fn terminal_notification(text: &str, term_program: Option<&str>) -> String {
        let body: String = text
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| if c == ';' { ',' } else { c })
            .collect();
        match term_program {
            Some("ghostty" | "WarpTerminal") => format!("\u{1b}]777;notify;vox;{body}\u{7}"),
            _ => format!("\u{1b}]9;vox: {body}\u{7}"),
        }
    }

    const SESSION_MUTED_MESSAGE: &'static str = "이 세션을 음소거했습니다.";
    const SESSION_UNMUTED_MESSAGE: &'static str = "이 세션의 음소거를 해제했습니다.";

    fn is_control_reachable(sent: &Result<(), crate::unix_socket::UnixSocketError>) -> bool {
        sent.is_ok() || matches!(sent, Err(crate::unix_socket::UnixSocketError::Rejected))
    }

    pub fn run(input: &[u8], source: HostSource, home: &std::path::Path) -> Vec<u8> {
        Self::run_with(input, source, home, false)
    }

    /// `running_inside_grok`는 프로세스가 `GROK_HOOK_EVENT`를 봤을 때다. 테스트가 환경을 건드리지 않게 인자로 받는다.
    /// Grok은 `~/.claude/settings.json` 훅도 실행하므로, Claude 출처가 그 안에서 돌면 알림이 두 번 나가지 않게 비운다.
    pub fn run_with(
        input: &[u8],
        source: HostSource,
        home: &std::path::Path,
        running_inside_grok: bool,
    ) -> Vec<u8> {
        if running_inside_grok && source == HostSource::Claude {
            return b"{}".to_vec();
        }
        let Ok(event) = HookAdapter::decode(input, source) else {
            return b"{}".to_vec();
        };
        let paths = VoxPaths::for_home(home);
        // 새 프롬프트가 `vox session on|off`의 대기 요청을 이 세션에 적용한다. 설정을 읽기 전에 해야 바로 반영된다.
        let now = crate::session_state::now_seconds();
        let session_mute_change = (event.name == HookEventName::UserPromptSubmit)
            .then(|| {
                SessionMuteStore::new(paths.session_mute_url.clone())
                    .update(|mutes| mutes.consume(&event.session_id, now))
                    .ok()
                    .flatten()
            })
            .flatten();
        if event.name == HookEventName::SessionEnd {
            let _ = SessionMuteStore::new(paths.session_mute_url.clone())
                .update(|mutes| mutes.remove(&event.session_id));
        }
        let session_voices = SessionVoiceStore::new(paths.session_voices_url.clone());
        let (configuration, restriction) =
            VoxConfiguration::load_effective_detail(&paths.config_url, home);
        let session_state = SessionStateStore::new(paths.session_state_url.clone());
        let mut configuration = configuration;
        // 이 세션이 음소거면 훅 쪽에서는 전역 음소거와 같게 다룬다(브리핑 금지 지침, 데몬 다운 안내·알림 생략).
        configuration.muted |= configuration.muted_sessions.contains(&event.session_id);
        let muted = configuration.muted;
        let engine = HookEngine::new(Some(&session_voices))
            .with_state(&session_state, configuration)
            .with_restriction(restriction);
        let mut result = engine.handle(&event, source);
        let mut daemon_reachable = None;
        if let Some(control) = result.control.take() {
            // 데몬이 꺼져 있으면 끊을 것도 없다 — 알림 실패 기록을 덮지 않게 결과를 무시한다.
            let sent = UnixSocketClient::new(paths.socket_url.clone()).send_control(&control);
            daemon_reachable = Some(Self::is_control_reachable(&sent));
        }
        let mut system_messages: Vec<&'static str> = Vec::new();
        // Grok UserPromptSubmit의 stdout은 버려지므로 데몬 다운 안내는 SessionStart의 systemMessage만 쓴다.
        let warn_daemon_down = !muted
            && match source {
                HostSource::Claude | HostSource::Codex => {
                    matches!(
                        event.name,
                        HookEventName::SessionStart | HookEventName::UserPromptSubmit
                    )
                }
                HostSource::Grok => event.name == HookEventName::SessionStart,
                HostSource::Gemini => false,
            };
        if warn_daemon_down {
            let reachable = daemon_reachable
                .unwrap_or_else(|| UnixSocketClient::new(paths.socket_url.clone()).is_reachable());
            let now = crate::session_state::now_seconds();
            let (notice_key, message) = Self::unreachable_notice(reachable, || {
                crate::runtime_init::RuntimeState::inspect(
                    &crate::runtime_init::RuntimePaths::for_home(home),
                )
                .healthy()
            });
            let warn = !reachable
                && session_state
                    .update(now, |states| {
                        states.allow_notice(
                            &event.session_id,
                            notice_key,
                            now,
                            Self::UNREACHABLE_COOLDOWN_SECONDS,
                        )
                    })
                    .unwrap_or(false);
            if warn {
                system_messages.push(message);
            }
        }
        if let Some(notice) = result.notice.take() {
            if !muted {
                match UnixSocketClient::new(paths.socket_url.clone()).submit(&notice) {
                    Ok(()) => result.submitted = true,
                    Err(error) => result.delivery_error = Some(format!("{error:?}")),
                }
            }
            // 소리로 못 전하는 알림은 Claude Code가 대신 쓰는 터미널 데스크톱 알림으로 남긴다.
            let silent = muted || result.delivery_error.is_some();
            if silent && source == HostSource::Claude && !notice.envelope.text.is_empty() {
                let sequence = Self::terminal_notification(
                    &notice.envelope.text,
                    std::env::var("TERM_PROGRAM").ok().as_deref(),
                );
                result.stdout =
                    HookAdapter::with_output_field(&result.stdout, "terminalSequence", &sequence);
            }
        }
        // Grok은 UserPromptSubmit stdout을 버리고(`{}` 계약), Gemini는 systemMessage를 쓰지 않으므로 Claude·Codex만 확인 문구를 받는다.
        if let (Some(mute), true) = (
            session_mute_change,
            matches!(source, HostSource::Claude | HostSource::Codex),
        ) {
            system_messages.push(if mute {
                Self::SESSION_MUTED_MESSAGE
            } else {
                Self::SESSION_UNMUTED_MESSAGE
            });
        }
        if !system_messages.is_empty() {
            let combined = system_messages.join(" ");
            result.stdout =
                HookAdapter::with_output_field(&result.stdout, "systemMessage", &combined);
        }
        let diagnostics = crate::diagnostics::Diagnostics::new(home);
        if result.submitted {
            let _ = diagnostics.clear_current_error();
        } else if let Some(delivery_error) = &result.delivery_error {
            let _ = diagnostics.record_error(
                "hook",
                "delivery_failed",
                &format!(
                    "{} {}: {delivery_error}",
                    source.as_str(),
                    event.name.as_str()
                ),
            );
        }
        result.stdout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// 음성 런타임이 준비된 홈. 데몬만 꺼진 상황을 만든다.
    fn temporary_home() -> PathBuf {
        let home = uninitialized_home();
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        home
    }

    /// `vox init`을 한 적 없는 홈.
    fn uninitialized_home() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let url = PathBuf::from("/tmp").join(format!("ch-{nanos}-{counter}"));
        fs::create_dir_all(&url).unwrap();
        url
    }

    fn fixture(name: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hooks")
            .join(name);
        fs::read(path).unwrap()
    }

    #[test]
    fn stop_with_legacy_envelope_returns_success_without_socket_traffic() {
        let home = temporary_home();
        let input = fixture("codex-stop.json");

        let output = HookCommandRunner::run(&input, HostSource::Codex, &home);

        assert_eq!(String::from_utf8(output).unwrap(), "{}");
        assert!(crate::diagnostics::Diagnostics::new(&home)
            .current_error()
            .is_none());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn unavailable_socket_still_returns_host_success_without_diagnostic() {
        let home = temporary_home();
        let output =
            HookCommandRunner::run(&fixture("claude-stop.json"), HostSource::Claude, &home);

        assert_eq!(String::from_utf8(output).unwrap(), "{}");
        assert!(crate::diagnostics::Diagnostics::new(&home)
            .current_error()
            .is_none());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn legacy_envelope_on_stop_is_ignored_without_diagnostic() {
        let home = temporary_home();
        let payload = br#"{"hook_event_name":"Stop","session_id":"s","last_assistant_message":"x\n<!-- chorus:speak {\"v\":1,\"text\":\"t\",\"voice\":\"M2\",\"speed\":1,\"volume\":0.8} -->"}"#;
        let output = HookCommandRunner::run(payload, HostSource::Claude, &home);
        assert_eq!(String::from_utf8(output).unwrap(), "{}");
        assert!(crate::diagnostics::Diagnostics::new(&home)
            .current_error()
            .is_none());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn session_start_context_mentions_speak_not_html_envelope() {
        let home = temporary_home();
        let payload =
            br#"{"hook_event_name":"SessionStart","session_id":"s","agent_type":"planner"}"#;
        let output = HookCommandRunner::run(payload, HostSource::Claude, &home);
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("speak"));
        assert!(text.contains("announcer_male"));
        assert!(!text.contains("chorus:speak"));
        assert!(!text.contains("<!--"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn permission_request_reaches_the_daemon_socket() {
        let home = temporary_home();
        let socket_url = VoxPaths::for_home(&home).socket_url;
        let server =
            std::sync::Arc::new(crate::unix_socket::UnixSocketServer::new(socket_url).unwrap());
        let accepting = server.clone();
        let received = std::thread::spawn(move || accepting.accept());

        let payload = br#"{"hook_event_name":"PermissionRequest","session_id":"s","cwd":"/w/vox","tool_name":"Bash"}"#;
        let output = HookCommandRunner::run(payload, HostSource::Claude, &home);

        assert_eq!(String::from_utf8(output).unwrap(), "{}");
        let crate::daemon_control::Inbound::Speech(request) = received.join().unwrap().unwrap()
        else {
            panic!("발화가 아님")
        };
        assert_eq!(request.envelope.text, "Waiting for your permission.");
        assert_eq!(request.lane, crate::speech_lane::SpeechLane::Work);
        assert!(crate::diagnostics::Diagnostics::new(&home)
            .current_error()
            .is_none());

        fs::remove_dir_all(&home).ok();
    }

    fn system_message(output: &[u8]) -> Option<String> {
        let value: serde_json::Value = serde_json::from_slice(output).unwrap();
        value["systemMessage"].as_str().map(str::to_string)
    }

    #[test]
    fn unreachable_daemon_is_shown_once_per_cooldown_on_prompt_events() {
        let home = temporary_home();
        let start = br#"{"hook_event_name":"SessionStart","session_id":"s"}"#;
        let prompt = br#"{"hook_event_name":"UserPromptSubmit","session_id":"s"}"#;

        let first = HookCommandRunner::run(start, HostSource::Claude, &home);
        assert!(system_message(&first).unwrap().contains("vox restart"));
        assert!(
            system_message(&HookCommandRunner::run(prompt, HostSource::Claude, &home)).is_none(),
            "쿨다운 안"
        );
        let other = br#"{"hook_event_name":"UserPromptSubmit","session_id":"other"}"#;
        assert!(
            system_message(&HookCommandRunner::run(other, HostSource::Codex, &home)).is_some(),
            "세션마다 따로"
        );
        let gemini = br#"{"hook_event_name":"SessionStart","session_id":"g"}"#;
        assert!(
            system_message(&HookCommandRunner::run(gemini, HostSource::Gemini, &home)).is_none()
        );
        let grok_start = br#"{"hook_event_name":"SessionStart","session_id":"grok"}"#;
        assert!(
            system_message(&HookCommandRunner::run(grok_start, HostSource::Grok, &home))
                .unwrap()
                .contains("vox restart")
        );
        let grok_prompt = br#"{"hook_event_name":"UserPromptSubmit","session_id":"grok-prompt"}"#;
        assert!(
            system_message(&HookCommandRunner::run(
                grok_prompt,
                HostSource::Grok,
                &home
            ))
            .is_none(),
            "Grok 프롬프트 stdout은 안내에 쓰지 않는다"
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn uninitialized_runtime_tells_the_user_to_run_init_instead_of_restart() {
        let home = uninitialized_home();
        let start = br#"{"hook_event_name":"SessionStart","session_id":"s"}"#;
        let prompt = br#"{"hook_event_name":"UserPromptSubmit","session_id":"s"}"#;

        let first = system_message(&HookCommandRunner::run(start, HostSource::Claude, &home));
        assert_eq!(
            first.as_deref(),
            Some(crate::runtime_init::NOT_INITIALIZED_MESSAGE)
        );
        assert!(first.unwrap().contains("vox init"));
        assert!(
            system_message(&HookCommandRunner::run(prompt, HostSource::Claude, &home)).is_none(),
            "쿨다운 안"
        );
        let state = SessionStateStore::new(VoxPaths::for_home(&home).session_state_url)
            .update(crate::session_state::now_seconds(), |states| {
                (
                    states.allow_notice(
                        "s",
                        "runtime_not_initialized",
                        crate::session_state::now_seconds(),
                        600,
                    ),
                    states.allow_notice(
                        "s",
                        "daemon_unreachable",
                        crate::session_state::now_seconds(),
                        600,
                    ),
                )
            })
            .unwrap();
        assert_eq!(state, (false, true), "쿨다운 키는 따로 쓴다");
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn runtime_is_inspected_only_when_the_socket_is_unreachable() {
        let calls = std::cell::Cell::new(0);
        let probe = |healthy: bool| {
            calls.set(calls.get() + 1);
            healthy
        };
        let reachable = HookCommandRunner::unreachable_notice(true, || probe(false));
        assert_eq!(reachable.0, "daemon_unreachable");
        assert_eq!(calls.get(), 0, "소켓이 응답하면 해시를 계산하지 않는다");
        assert_eq!(
            HookCommandRunner::unreachable_notice(false, || probe(true)).0,
            "daemon_unreachable"
        );
        assert_eq!(
            HookCommandRunner::unreachable_notice(false, || probe(false)).0,
            "runtime_not_initialized"
        );
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn claude_hooks_running_inside_grok_do_not_enqueue_a_second_notice() {
        let home = temporary_home();
        let payload =
            br#"{"hook_event_name":"StopFailure","session_id":"s","error_type":"server_error"}"#;
        let skipped = HookCommandRunner::run_with(payload, HostSource::Claude, &home, true);
        assert_eq!(skipped, b"{}");
        assert!(
            crate::diagnostics::Diagnostics::new(&home)
                .current_error()
                .is_none(),
            "빈 성공은 전송을 시도하지 않는다"
        );

        let socket_url = VoxPaths::for_home(&home).socket_url;
        let server =
            std::sync::Arc::new(crate::unix_socket::UnixSocketServer::new(socket_url).unwrap());
        let accepting = server.clone();
        let received = std::thread::spawn(move || accepting.accept());
        let output = HookCommandRunner::run_with(payload, HostSource::Grok, &home, true);
        assert_eq!(String::from_utf8(output).unwrap(), "{}");
        let crate::daemon_control::Inbound::Speech(request) = received.join().unwrap().unwrap()
        else {
            panic!("발화가 아님")
        };
        assert_eq!(request.envelope.text, "Stopped: API error.");
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn reachable_or_muted_daemon_adds_no_system_message() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let start = br#"{"hook_event_name":"SessionStart","session_id":"s"}"#;

        let muted = VoxConfiguration {
            muted: true,
            ..VoxConfiguration::default()
        };
        muted.save(&paths.config_url).unwrap();
        assert!(
            system_message(&HookCommandRunner::run(start, HostSource::Claude, &home)).is_none(),
            "음소거면 침묵이 의도"
        );
        VoxConfiguration::default().save(&paths.config_url).unwrap();

        let server = std::sync::Arc::new(
            crate::unix_socket::UnixSocketServer::new(paths.socket_url).unwrap(),
        );
        let accepting = server.clone();
        let probe = std::thread::spawn(move || accepting.accept());
        let output = HookCommandRunner::run(start, HostSource::Claude, &home);
        assert!(
            system_message(&output).is_none(),
            "{}",
            String::from_utf8_lossy(&output)
        );
        let probed = probe.join().unwrap().unwrap_err();
        assert!(
            crate::unix_socket::is_recoverable_accept_error(&probed),
            "빈 연결은 데몬을 멈추지 않는다: {probed:?}"
        );

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn prompt_hook_consumes_the_pending_session_mute_once() {
        let home = temporary_home();
        let store = SessionMuteStore::new(VoxPaths::for_home(&home).session_mute_url);
        let prompt =
            |id: &str| format!(r#"{{"hook_event_name":"UserPromptSubmit","session_id":"{id}"}}"#);
        let now = crate::session_state::now_seconds();

        store.update(|m| m.request(true, now)).unwrap();
        let output = HookCommandRunner::run(prompt("a").as_bytes(), HostSource::Claude, &home);
        assert_eq!(
            system_message(&output).as_deref(),
            Some("이 세션을 음소거했습니다.")
        );
        assert!(String::from_utf8_lossy(&output).contains("vox muted: do not call speak."));
        assert_eq!(store.load().muted, vec!["a".to_string()]);

        let other = HookCommandRunner::run(prompt("b").as_bytes(), HostSource::Claude, &home);
        assert!(
            !String::from_utf8_lossy(&other).contains("vox muted"),
            "다른 세션은 그대로"
        );
        assert_eq!(store.load().muted, vec!["a".to_string()]);

        store.update(|m| m.request(false, now)).unwrap();
        let output = HookCommandRunner::run(prompt("a").as_bytes(), HostSource::Codex, &home);
        let message = system_message(&output).unwrap();
        assert!(
            message.contains("이 세션의 음소거를 해제했습니다."),
            "{message}"
        );
        assert!(
            message.contains("vox restart"),
            "데몬 다운 안내도 덮이지 않고 함께 전달된다: {message}"
        );
        assert!(store.load().muted.is_empty());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn grok_prompt_hook_consumes_pending_but_keeps_empty_stdout_and_other_events_do_not_consume() {
        let home = temporary_home();
        let store = SessionMuteStore::new(VoxPaths::for_home(&home).session_mute_url);
        let now = crate::session_state::now_seconds();
        store.update(|m| m.request(true, now)).unwrap();

        let start = br#"{"hook_event_name":"SessionStart","session_id":"g"}"#;
        HookCommandRunner::run(start, HostSource::Grok, &home);
        assert!(store.load().muted.is_empty(), "UserPromptSubmit만 소비한다");

        let prompt = br#"{"hook_event_name":"UserPromptSubmit","session_id":"g"}"#;
        let output = HookCommandRunner::run(prompt, HostSource::Grok, &home);
        assert_eq!(String::from_utf8(output).unwrap(), "{}");
        assert_eq!(store.load().muted, vec!["g".to_string()]);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn notices_carry_the_session_id_for_the_daemon_to_filter() {
        let home = temporary_home();
        let socket_url = VoxPaths::for_home(&home).socket_url;
        let server =
            std::sync::Arc::new(crate::unix_socket::UnixSocketServer::new(socket_url).unwrap());
        let accepting = server.clone();
        let received = std::thread::spawn(move || accepting.accept());
        let payload =
            br#"{"hook_event_name":"PermissionRequest","session_id":"sess-1","cwd":"/w/vox"}"#;
        HookCommandRunner::run(payload, HostSource::Claude, &home);
        let crate::daemon_control::Inbound::Speech(request) = received.join().unwrap().unwrap()
        else {
            panic!("발화가 아님")
        };
        assert_eq!(request.session.as_deref(), Some("sess-1"));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn terminal_notification_picks_the_osc_the_terminal_reads_and_strips_control_text() {
        assert_eq!(
            HookCommandRunner::terminal_notification("권한 승인", Some("ghostty")),
            "\u{1b}]777;notify;vox;권한 승인\u{7}"
        );
        assert_eq!(
            HookCommandRunner::terminal_notification("a;b\u{1b}c", Some("WarpTerminal")),
            "\u{1b}]777;notify;vox;a,bc\u{7}"
        );
        assert_eq!(
            HookCommandRunner::terminal_notification("끝", Some("iTerm.app")),
            "\u{1b}]9;vox: 끝\u{7}"
        );
        assert_eq!(
            HookCommandRunner::terminal_notification("끝", None),
            "\u{1b}]9;vox: 끝\u{7}"
        );
    }

    #[test]
    fn muted_or_undelivered_claude_notice_falls_back_to_a_desktop_notification() {
        let terminal_sequence = |output: &[u8]| -> Option<String> {
            let value: serde_json::Value = serde_json::from_slice(output).unwrap();
            value["terminalSequence"].as_str().map(str::to_string)
        };
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let permission = br#"{"hook_event_name":"PermissionRequest","session_id":"s"}"#;

        let undelivered = HookCommandRunner::run(permission, HostSource::Claude, &home);
        assert!(terminal_sequence(&undelivered)
            .unwrap()
            .contains("Waiting for your permission."));
        assert!(
            terminal_sequence(&HookCommandRunner::run(
                permission,
                HostSource::Codex,
                &home
            ))
            .is_none(),
            "Claude 전용 필드"
        );

        VoxConfiguration {
            muted: true,
            ..VoxConfiguration::default()
        }
        .save(&paths.config_url)
        .unwrap();
        let _ = crate::diagnostics::Diagnostics::new(&home).clear_current_error();
        let muted = HookCommandRunner::run(permission, HostSource::Claude, &home);
        assert!(
            terminal_sequence(&muted).is_some(),
            "음소거면 소리 대신 화면 알림"
        );
        assert!(
            crate::diagnostics::Diagnostics::new(&home)
                .current_error()
                .is_none(),
            "음소거 상태에서는 데몬에 제출하지 않아 delivery_failed를 남기지 않는다"
        );

        let start = br#"{"hook_event_name":"SessionStart","session_id":"s"}"#;
        assert!(
            terminal_sequence(&HookCommandRunner::run(start, HostSource::Claude, &home)).is_none(),
            "알림 없는 이벤트"
        );
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn notice_without_daemon_still_succeeds_and_records_the_failure() {
        let home = temporary_home();
        let payload = br#"{"hook_event_name":"StopFailure","session_id":"s"}"#;

        let output = HookCommandRunner::run(payload, HostSource::Codex, &home);

        assert_eq!(String::from_utf8(output).unwrap(), "{}");
        assert!(crate::diagnostics::Diagnostics::new(&home)
            .current_error()
            .is_some());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn session_muted_notice_skips_daemon_and_session_end_clears_session_mute() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let store = SessionMuteStore::new(paths.session_mute_url);
        let now = crate::session_state::now_seconds();
        store
            .update(|m| {
                m.request(true, now);
                m.consume("s-muted", now);
            })
            .unwrap();

        let permission = br#"{"hook_event_name":"PermissionRequest","session_id":"s-muted"}"#;
        let output = HookCommandRunner::run(permission, HostSource::Claude, &home);
        let parsed: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert!(
            parsed["terminalSequence"].as_str().is_some(),
            "세션 음소거도 Claude 데스크톱 알림은 유지"
        );
        assert!(
            crate::diagnostics::Diagnostics::new(&home)
                .current_error()
                .is_none(),
            "세션 음소거 중에는 데몬에 제출하지 않아 delivery_failed가 남지 않는다"
        );

        let end = br#"{"hook_event_name":"SessionEnd","session_id":"s-muted"}"#;
        HookCommandRunner::run(end, HostSource::Claude, &home);
        assert!(
            !store.load().is_muted("s-muted"),
            "SessionEnd는 session-mutes.json에서 세션을 정리한다"
        );
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn control_reachability_only_accepts_ok_and_rejected() {
        use crate::unix_socket::UnixSocketError;
        assert!(HookCommandRunner::is_control_reachable(&Ok(())));
        assert!(HookCommandRunner::is_control_reachable(&Err(
            UnixSocketError::Rejected
        )));
        assert!(!HookCommandRunner::is_control_reachable(&Err(
            UnixSocketError::Disconnected
        )));
        assert!(!HookCommandRunner::is_control_reachable(&Err(
            UnixSocketError::UnsafeExistingPath
        )));
        assert!(!HookCommandRunner::is_control_reachable(&Err(
            UnixSocketError::SystemCall("connect".into(), 2)
        )));
    }
}
