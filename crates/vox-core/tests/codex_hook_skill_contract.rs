use serde_json::{json, Value};
use std::fs;
use vox_core::{
    Control, HookAdapter, HookCommandRunner, HookEngine, HostInstaller, HostSource,
    SessionStateStore, VoxConfiguration, VoxMode, VoxPaths,
};

const SESSION: &str = "01a212c5-5499-7910-82aa-c33c7a9f55de";

fn input(event: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"eventName": event, "conversationId": SESSION})).unwrap()
}

fn context(output: &[u8], event: &str) -> String {
    let value: Value = serde_json::from_slice(output).unwrap();
    assert_eq!(value["hookSpecificOutput"]["hookEventName"], event);
    value["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn codex_native_hooks_keep_the_fixed_voice_and_session_in_compact_prompt_output() {
    let home = tempfile::tempdir().unwrap();
    let paths = VoxPaths::for_home(home.path());
    VoxConfiguration {
        english: false,
        companion_voice: Some("M3".into()),
        ..Default::default()
    }
    .save(&paths.config_url)
    .unwrap();

    let start = context(
        &HookCommandRunner::run(&input("SessionStart"), HostSource::Codex, home.path()),
        "SessionStart",
    );
    let prompt = context(
        &HookCommandRunner::run(&input("UserPromptSubmit"), HostSource::Codex, home.path()),
        "UserPromptSubmit",
    );
    // 고정 목소리는 SessionStart에만 적는다. 프롬프트마다의 줄은 서버가 목소리를 채우므로 생략한다.
    assert!(start.contains("voice crisp_male"), "{start}");
    assert!(!prompt.contains("voice"), "{prompt}");
    for text in [&start, &prompt] {
        assert!(text.contains(SESSION), "{text}");
        assert!(text.contains("speak") && text.contains("vox"), "{text}");
        assert!(
            text.contains("what changed") && text.contains("next action"),
            "{text}"
        );
        assert!(text.contains("ownership"), "{text}");
    }
    // Includes a real UUID and Korean mode guidance, not just a short test id.
    assert!(
        prompt.chars().count() < 400,
        "{}: {prompt}",
        prompt.chars().count()
    );
    assert!(prompt.len() < start.len());
    assert!(
        !paths.session_voices_url.exists(),
        "a fixed voice must not consume a rotation slot"
    );
}

#[test]
fn codex_prompt_modes_keep_guidance_and_session_cancellation() {
    for (mode, muted, english, guidance) in [
        (VoxMode::Normal, false, false, "intent=decision"),
        (VoxMode::Focus, false, false, "Mode focus: one sentence."),
        (VoxMode::Quiet, false, false, "Mode quiet"),
        (
            VoxMode::Night,
            false,
            false,
            "speak only with intent=decision",
        ),
        (
            VoxMode::Normal,
            true,
            false,
            "vox muted: do not call speak.",
        ),
        (VoxMode::Normal, false, true, "English listening mode"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let state = SessionStateStore::new(directory.path().join("state.json"));
        let configuration = VoxConfiguration {
            mode,
            muted,
            english,
            ..Default::default()
        };
        let event = HookAdapter::decode(&input("UserPromptSubmit"), HostSource::Codex).unwrap();
        let result = HookEngine::new(None)
            .with_state(&state, configuration)
            .handle_at(&event, HostSource::Codex, 10);
        let text = context(&result.stdout, "UserPromptSubmit");
        assert!(
            text.contains(guidance),
            "{mode:?}, muted={muted}, english={english}: {text}"
        );
        assert_eq!(
            result.control,
            Some(Control::SkipSession(SESSION.to_owned()))
        );
        assert!(result.notice.is_none());
    }
}

#[test]
fn codex_subagent_keeps_its_role_voice_and_work_lane() {
    let payload = serde_json::to_vec(&json!({
        "eventName": "SubagentStart", "conversationId": SESSION, "agentType": "planner"
    }))
    .unwrap();
    let event = HookAdapter::decode(&payload, HostSource::Codex).unwrap();
    let result = HookEngine::new(None).handle_at(&event, HostSource::Codex, 10);
    let text = context(&result.stdout, "SubagentStart");
    for required in [
        "do not brief",
        "priority=subagent",
        "lane=work",
        "voice announcer_male",
    ] {
        assert!(text.contains(required), "missing {required}: {text}");
    }
    assert!(!text.contains("lane=companion"));
    assert!(result.control.is_none());
}

#[test]
fn codex_installed_speak_skill_is_discoverable_for_codex_and_keeps_output_boundaries() {
    let home = tempfile::tempdir().unwrap();
    let executable = VoxPaths::for_home(home.path()).executable_url;
    HostInstaller::new(home.path().to_owned(), executable, None)
        .install(&[HostSource::Codex].into_iter().collect())
        .unwrap();
    let skill = fs::read_to_string(home.path().join(".agents/skills/vox-speak/SKILL.md")).unwrap();
    let description = skill
        .lines()
        .find(|line| line.starts_with("description:"))
        .unwrap();
    assert!(
        description.contains("Codex"),
        "Codex must be discoverable in the skill catalog: {description}"
    );
    assert!(
        skill.contains("No HTML/JSON"),
        "speech metadata must stay out of the chat body"
    );
    assert!(skill.contains("intent") && skill.contains("muted") && skill.contains("ownership"));
    assert!(skill.contains("tone") && skill.contains("VoxCPM2") && skill.contains("announcer"));
}

#[test]
fn both_hosts_restore_once_after_automatic_compaction_and_ignore_interrupted_stops() {
    for host in [HostSource::Claude, HostSource::Codex] {
        let home = tempfile::tempdir().unwrap();
        let store = SessionStateStore::new(home.path().join("state.json"));
        let engine = HookEngine::new(None).with_state(
            &store,
            VoxConfiguration {
                briefing_reminder: true,
                briefing_start_always: true,
                ..Default::default()
            },
        );
        let run = |name: &str, trigger: &str, now| {
            let input = serde_json::to_vec(&json!({
                "hook_event_name":name, "session_id":SESSION, "trigger":trigger
            }))
            .unwrap();
            engine.handle_at(&HookAdapter::decode(&input, host).unwrap(), host, now)
        };
        let prompt = |now| context(&run("UserPromptSubmit", "", now).stdout, "UserPromptSubmit");
        let first = prompt(1);
        assert!(first.contains("phase=start") && first.contains("before other tools"));
        run("PostCompact", "manual", 2);
        assert!(!prompt(3).contains("phase=resume"));
        run("PostCompact", "auto", 4);
        let restored = prompt(5);
        assert!(restored.contains("phase=resume") && !restored.contains("phase=start"));
        assert!(restored.contains("phase=progress") && restored.contains("phase=final"));
        assert!(prompt(6).contains("phase=start"));
        if host == HostSource::Codex {
            run("Interrupt", "", 90);
            let stop = run("Stop", "", 91);
            assert!(stop.notice.is_none());
            assert_eq!(stop.stdout, b"{}");
        }
    }
}

#[test]
fn both_hosts_follow_style_language_and_silence_settings() {
    for host in [HostSource::Claude, HostSource::Codex] {
        let home = tempfile::tempdir().unwrap();
        let store = SessionStateStore::new(home.path().join("state.json"));
        let guidance = |name: &str, config| {
            let input =
                serde_json::to_vec(&json!({"hook_event_name":name,"session_id":SESSION})).unwrap();
            let event = HookAdapter::decode(&input, host).unwrap();
            context(
                &HookEngine::new(None)
                    .with_state(&store, config)
                    .handle_at(&event, host, 1)
                    .stdout,
                name,
            )
        };
        let expressive = VoxConfiguration {
            english: true,
            ..Default::default()
        };
        let text = guidance("UserPromptSubmit", expressive.clone());
        for part in [
            "Complex tasks",
            "Match emotion",
            "energetic",
            "serious news",
        ] {
            assert!(text.contains(part), "{text}");
        }
        let quiet = guidance(
            "UserPromptSubmit",
            VoxConfiguration {
                mode: VoxMode::Quiet,
                briefing_start_always: true,
                ..expressive
            },
        );
        assert!(!quiet.contains("phase=start") && !quiet.contains("energetic"));
        for (style, expected) in [("learn", "concept"), ("explain", "why"), ("review", "risk")] {
            let text = guidance(
                "UserPromptSubmit",
                VoxConfiguration {
                    briefing_style: style.into(),
                    briefing_start: false,
                    briefing_start_always: true,
                    progress_interval_seconds: 0,
                    english: true,
                    english_level: "A2".into(),
                    english_terms: true,
                    english_bilingual: true,
                    ..Default::default()
                },
            );
            for part in [expected, "A2", "technical term", "Korean translation"] {
                assert!(text.contains(part), "{text}");
            }
            assert!(!text.contains("phase=start") && !text.contains("phase=progress"));
        }
        for name in ["SessionStart", "UserPromptSubmit", "SubagentStart"] {
            let text = guidance(
                name,
                VoxConfiguration {
                    muted_sessions: vec![SESSION.into()],
                    ..Default::default()
                },
            );
            assert_eq!(text, "vox muted: do not call speak.");
        }
        assert!(guidance("SubagentStart", VoxConfiguration::default()).contains(SESSION));
    }
}
