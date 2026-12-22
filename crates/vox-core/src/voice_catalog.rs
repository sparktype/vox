// 에이전트 유형 → 역할 보이스 매핑과 호스트별 MCP speak 계약 텍스트 생성
use crate::hook_event::{HookEvent, HookEventName, HostSource};
use crate::speech_request::SpeechPriority;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceAssignment {
    pub category: String,
    pub voice: String,
    pub name: String,
    pub baseline_speed: f64,
}

impl VoiceAssignment {
    fn new(category: &str, voice: &str, name: &str, baseline_speed: f64) -> Self {
        VoiceAssignment {
            category: category.to_string(),
            voice: voice.to_string(),
            name: name.to_string(),
            baseline_speed,
        }
    }
}

pub struct VoiceCatalog;

static ALLOWED_VOICE_IDS: LazyLock<std::collections::HashSet<String>> = LazyLock::new(|| {
    [
        "sohee", "ryan", "aiden", "serena", "vivian", "uncle_fu", "ono_anna", "eric", "dylan",
        "F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5", "af_heart",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
});

static ASSIGNMENTS: LazyLock<HashMap<&'static str, VoiceAssignment>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    map.insert(
        "reviewer",
        VoiceAssignment::new("reviewer", "M2", "빌", 0.92),
    );
    map.insert(
        "planner",
        VoiceAssignment::new("planner", "M1", "스티브", 1.10),
    );
    map.insert(
        "builder",
        VoiceAssignment::new("builder", "M4", "리누스", 0.95),
    );
    map.insert("tester", VoiceAssignment::new("tester", "F2", "마리", 1.10));
    map.insert(
        "explorer",
        VoiceAssignment::new("explorer", "F3", "제인", 1.00),
    );
    map.insert(
        "optimizer",
        VoiceAssignment::new("optimizer", "M3", "일론", 1.00),
    );
    map.insert(
        "guardian",
        VoiceAssignment::new("guardian", "M5", "팀", 0.88),
    );
    map.insert("ops", VoiceAssignment::new("ops", "F4", "셰릴", 1.05));
    map.insert(
        "specialist",
        VoiceAssignment::new("specialist", "F5", "리사", 0.88),
    );
    map.insert(
        "default",
        VoiceAssignment::new("default", "F1", "연아", 0.93),
    );
    map
});

static AGENT_CATEGORIES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let legacy: &[(&str, &[&str])] = &[
        (
            "reviewer",
            &[
                "feature-reviewer",
                "code-reviewer",
                "python-reviewer",
                "security-reviewer",
                "typescript-reviewer",
                "rust-reviewer",
                "go-reviewer",
                "kotlin-reviewer",
                "swift-reviewer",
                "cpp-reviewer",
                "java-reviewer",
                "csharp-reviewer",
                "flutter-reviewer",
                "fastapi-reviewer",
                "database-reviewer",
                "mle-reviewer",
                "pr-test-analyzer",
                "code-simplifier",
            ],
        ),
        (
            "planner",
            &[
                "feature-architect",
                "planner",
                "architect",
                "code-architect",
                "a11y-architect",
                "plan",
                "feature-dev",
                "gan-planner",
                "Plan",
            ],
        ),
        (
            "builder",
            &[
                "feature-builder",
                "build-error-resolver",
                "dart-build-resolver",
                "rust-build-resolver",
                "go-build-resolver",
                "kotlin-build-resolver",
                "swift-build-resolver",
                "cpp-build-resolver",
                "java-build-resolver",
                "pytorch-build-resolver",
                "gan-generator",
                "multi-execute",
                "doc-updater",
                "refactor-cleaner",
            ],
        ),
        (
            "tester",
            &["feature-tester", "tdd-guide", "e2e-runner", "gan-evaluator"],
        ),
        (
            "explorer",
            &[
                "Explore",
                "code-explorer",
                "general-purpose",
                "claude-code-guide",
                "Task",
            ],
        ),
        (
            "optimizer",
            &[
                "performance-optimizer",
                "harness-optimizer",
                "type-design-analyzer",
            ],
        ),
        (
            "guardian",
            &[
                "silent-failure-hunter",
                "comment-analyzer",
                "conversation-analyzer",
            ],
        ),
        (
            "ops",
            &[
                "loop-operator",
                "network-troubleshooter",
                "network-config-reviewer",
                "opensource-forker",
                "opensource-packager",
                "opensource-sanitizer",
                "hookify",
                "statusline-setup",
            ],
        ),
        (
            "specialist",
            &[
                "healthcare-reviewer",
                "seo-specialist",
                "chief-of-staff",
                "claude",
            ],
        ),
    ];
    let aliases: &[(&str, &[&str])] = &[
        ("reviewer", &["verifier", "critic"]),
        ("builder", &["executor"]),
        ("tester", &["test-engineer"]),
        ("explorer", &["explore", "researcher"]),
        ("guardian", &["debugger"]),
        ("specialist", &["dependency-expert"]),
    ];

    let mut result: HashMap<&'static str, &'static str> = HashMap::new();
    for category in ASSIGNMENTS.keys().filter(|c| **c != "default") {
        result.insert(category, category);
    }
    for source in [legacy, aliases] {
        for (category, agent_types) in source {
            for agent_type in *agent_types {
                result.insert(agent_type, category);
            }
        }
    }
    result
});

impl VoiceCatalog {
    // 기존 세션 순서를 재사용해 같은 세션의 영어 도우미 목소리를 유지한다.
    pub(crate) fn english_companion_voice<'a>(configured: &'a str, session_voice: &str) -> &'a str {
        if configured == "rotate" {
            let index = crate::session_voice_rotation::SessionVoiceRotation::ORDER
                .iter()
                .position(|id| *id == session_voice)
                .unwrap_or(0);
            let voices = ["vivian", "serena", "sohee", "ono_anna"];
            voices[index % voices.len()]
        } else if crate::voice_catalog::VoiceCatalog::allowed_voice_ids().contains(configured) {
            configured
        } else {
            "vivian"
        }
    }

    pub fn allowed_voice_ids() -> &'static std::collections::HashSet<String> {
        &ALLOWED_VOICE_IDS
    }

    pub fn assignment(agent_type: Option<&str>) -> VoiceAssignment {
        let Some(agent_type) = agent_type else {
            return ASSIGNMENTS["default"].clone();
        };
        let lowercase = agent_type.to_lowercase();
        let category = AGENT_CATEGORIES
            .get(agent_type)
            .or_else(|| AGENT_CATEGORIES.get(lowercase.as_str()))
            .copied()
            .unwrap_or("default");
        ASSIGNMENTS
            .get(category)
            .cloned()
            .unwrap_or_else(|| ASSIGNMENTS["default"].clone())
    }

    fn with_category_voice(
        assignment: VoiceAssignment,
        category_voices: &HashMap<String, String>,
    ) -> VoiceAssignment {
        let Some(voice) = category_voices
            .get(&assignment.category)
            .filter(|v| ALLOWED_VOICE_IDS.contains(*v))
        else {
            return assignment;
        };
        VoiceAssignment {
            voice: voice.clone(),
            name: Self::persona_for_voice(voice).name,
            ..assignment
        }
    }

    pub fn persona_for_voice(voice: &str) -> VoiceAssignment {
        if let Some(assignment) = ASSIGNMENTS
            .values()
            .find(|assignment| assignment.voice == voice)
        {
            return assignment.clone();
        }
        let alias = match voice {
            "sohee" => Some("F1"),
            "serena" => Some("F2"),
            "vivian" => Some("F3"),
            "ono_anna" => Some("F4"),
            "ryan" => Some("M1"),
            "aiden" => Some("M2"),
            "eric" => Some("M3"),
            "dylan" => Some("M4"),
            "uncle_fu" => Some("M5"),
            _ => None,
        };
        if let Some(alias) = alias {
            if let Some(assignment) = ASSIGNMENTS
                .values()
                .find(|assignment| assignment.voice == alias)
            {
                return VoiceAssignment {
                    voice: voice.to_string(),
                    ..assignment.clone()
                };
            }
        }
        ASSIGNMENTS["default"].clone()
    }

    pub fn context(event: &HookEvent, source: HostSource, session_voice: Option<&str>) -> String {
        Self::context_with_voices(event, source, session_voice, &HashMap::new())
    }

    /// `context`와 같지만 설정의 `categoryVoices`(역할 이름 → 보이스)로 역할 보이스를 덮어쓴다.
    /// 허용 목록에 없는 보이스나 알 수 없는 역할 키는 무시한다. 도우미(세션) 보이스는 바꾸지 않는다.
    pub fn context_with_voices(
        event: &HookEvent,
        source: HostSource,
        session_voice: Option<&str>,
        category_voices: &HashMap<String, String>,
    ) -> String {
        let assignment = Self::with_category_voice(
            Self::assignment(event.agent_type.as_deref()),
            category_voices,
        );
        let tool = Self::tool_reference(source);
        let priority = Self::recommended_priority(event.name);
        let companion = Self::persona_for_voice(session_voice.unwrap_or("F1"));

        match event.name {
            // 프롬프트마다 들어가므로 짧게 둔다. 전체 계약은 SessionStart 지침과 도구 설명에 있다.
            HookEventName::UserPromptSubmit => format!(
                "vox {} session={}. End once (phase=final): \
what changed + next action (code ownership check). Silence only if nothing new.",
                Self::tool_name(source),
                event.session_id
            ),
            HookEventName::SubagentStart => format!(
                "Subagent: do not brief the user. The main agent speaks what changed and the next action. \
Speak once when your work is done: use {tool} with session={}, priority=subagent, lane=work, voice {} ({}): one fact only. \
focus/quiet/night suppress subagent. No HTML/JSON speech in the body.",
                event.session_id, assignment.voice, assignment.name
            ),
            _ => format!(
                "vox turn briefing via {tool}. At the end of each user-visible turn, speak once: two short sentences \
in the user's language — what changed, then the one next action or wait. The agent writes the line. \
After writing, changing, or analyzing code, keep the user's code ownership and cut cognitive debt: \
the next action names what they must verify themselves (behavior change, deletion, security or data path, \
an assumption you made, how to check or undo). Skip it for trivial changes. \
Silence only if nothing new and no next action. Args: session={}, priority={} \
(lane defaults to companion with the session voice {} ({}); omit voice, speed, volume). \
emotion: concerned when blocked or failing, relieved when a blocker clears, warm after long work, \
excited on big wins, calm when reassuring, urgent when immediate attention is needed, curious when exploring, \
focused mid-task, tired rarely, else neutral. Optional tone: short natural-language delivery hint (e.g. '따뜻하고 경쾌하게'). \
lane=work (voice {} ({})) for pure facts. \
No file lists, checklists, or HTML/JSON speech in the body. User controls: vox ui.",
                event.session_id,
                priority.as_str(),
                companion.voice,
                companion.name,
                assignment.voice,
                assignment.name
            ),
        }
    }

    /// 이벤트 메타데이터 없이 호출하는 과거 호출자를 위한 하위 호환 헬퍼
    pub fn context_for_agent_type(agent_type: Option<&str>) -> String {
        let event = HookEvent {
            name: HookEventName::SessionStart,
            session_id: "compat".to_string(),
            turn_id: None,
            agent_type: agent_type.map(|s| s.to_string()),
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        };
        Self::context(&event, HostSource::Claude, None)
    }

    fn tool_name(source: HostSource) -> &'static str {
        match source {
            HostSource::Claude => "`mcp__vox__speak`",
            HostSource::Codex => "MCP `speak` (server `vox`)",
            HostSource::Grok => "`vox__speak`",
            HostSource::Gemini => "`mcp_vox_speak`",
        }
    }

    fn tool_reference(source: HostSource) -> &'static str {
        match source {
            HostSource::Claude => {
                "MCP tool `speak` on server `vox` (may appear as `mcp__vox__speak`)"
            }
            HostSource::Codex => "MCP tool `speak` on server `vox`",
            HostSource::Grok => "MCP tool `vox__speak` (search_tool / use_tool; server `vox`)",
            HostSource::Gemini => "MCP tool `speak` on server `vox` (appears as `mcp_vox_speak`)",
        }
    }

    fn recommended_priority(event: HookEventName) -> SpeechPriority {
        match event {
            HookEventName::SubagentStart | HookEventName::SubagentStop => SpeechPriority::Subagent,
            _ => SpeechPriority::Main,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_voice_keeps_any_engine_voice() {
        assert_eq!(
            VoiceCatalog::english_companion_voice("af_heart", "ryan"),
            "af_heart"
        );
        assert_eq!(
            VoiceCatalog::english_companion_voice("serena", "ryan"),
            "serena"
        );
        assert_eq!(
            VoiceCatalog::english_companion_voice("nope", "ryan"),
            "vivian"
        );
    }

    #[test]
    fn preserves_voice_routing() {
        let cases = [
            ("code-reviewer", "M2"),
            ("planner", "M1"),
            ("feature-builder", "M4"),
            ("e2e-runner", "F2"),
            ("explore", "F3"),
            ("code-simplifier", "M2"),
            ("security-reviewer", "M2"),
            ("performance-optimizer", "M3"),
            ("dependency-expert", "F5"),
            ("unknown-agent", "F1"),
            ("Plan", "M1"),
            ("Task", "F3"),
        ];
        for (agent_type, voice) in cases {
            assert_eq!(
                VoiceCatalog::assignment(Some(agent_type)).voice,
                voice,
                "{agent_type}"
            );
        }
    }

    #[test]
    fn roles_use_distinct_voices() {
        let roles = [
            "reviewer",
            "planner",
            "builder",
            "tester",
            "explorer",
            "optimizer",
            "guardian",
            "ops",
            "specialist",
            "default",
        ];
        let assignments: Vec<_> = roles
            .iter()
            .map(|r| VoiceCatalog::assignment(Some(r)))
            .collect();
        let voices: std::collections::HashSet<_> =
            assignments.iter().map(|a| a.voice.clone()).collect();
        let names: std::collections::HashSet<_> =
            assignments.iter().map(|a| a.name.clone()).collect();
        assert_eq!(voices.len(), roles.len());
        assert_eq!(names.len(), roles.len());
        let reviewer = VoiceCatalog::assignment(Some("reviewer"));
        assert_eq!(reviewer.voice, "M2");
        assert_eq!(reviewer.name, "빌");
        assert_eq!(reviewer.baseline_speed, 0.92);
        assert_eq!(VoiceCatalog::assignment(Some("optimizer")).voice, "M3");
        assert_eq!(VoiceCatalog::assignment(Some("optimizer")).name, "일론");
    }

    #[test]
    fn preserves_every_legacy_category_entry() {
        let expected: &[(&str, &[&str])] = &[
            (
                "reviewer",
                &[
                    "feature-reviewer",
                    "code-reviewer",
                    "python-reviewer",
                    "security-reviewer",
                    "typescript-reviewer",
                    "rust-reviewer",
                    "go-reviewer",
                    "kotlin-reviewer",
                    "swift-reviewer",
                    "cpp-reviewer",
                    "java-reviewer",
                    "csharp-reviewer",
                    "flutter-reviewer",
                    "fastapi-reviewer",
                    "database-reviewer",
                    "mle-reviewer",
                    "pr-test-analyzer",
                    "code-simplifier",
                ],
            ),
            (
                "planner",
                &[
                    "feature-architect",
                    "planner",
                    "architect",
                    "code-architect",
                    "a11y-architect",
                    "plan",
                    "feature-dev",
                    "gan-planner",
                    "Plan",
                ],
            ),
            (
                "builder",
                &[
                    "feature-builder",
                    "build-error-resolver",
                    "dart-build-resolver",
                    "rust-build-resolver",
                    "go-build-resolver",
                    "kotlin-build-resolver",
                    "swift-build-resolver",
                    "cpp-build-resolver",
                    "java-build-resolver",
                    "pytorch-build-resolver",
                    "gan-generator",
                    "multi-execute",
                    "doc-updater",
                    "refactor-cleaner",
                ],
            ),
            (
                "tester",
                &["feature-tester", "tdd-guide", "e2e-runner", "gan-evaluator"],
            ),
            (
                "explorer",
                &[
                    "Explore",
                    "code-explorer",
                    "general-purpose",
                    "claude-code-guide",
                    "Task",
                ],
            ),
            (
                "optimizer",
                &[
                    "performance-optimizer",
                    "harness-optimizer",
                    "type-design-analyzer",
                ],
            ),
            (
                "guardian",
                &[
                    "silent-failure-hunter",
                    "comment-analyzer",
                    "conversation-analyzer",
                ],
            ),
            (
                "ops",
                &[
                    "loop-operator",
                    "network-troubleshooter",
                    "network-config-reviewer",
                    "opensource-forker",
                    "opensource-packager",
                    "opensource-sanitizer",
                    "hookify",
                    "statusline-setup",
                ],
            ),
            (
                "specialist",
                &[
                    "healthcare-reviewer",
                    "seo-specialist",
                    "chief-of-staff",
                    "claude",
                ],
            ),
        ];

        let total: usize = expected.iter().map(|(_, types)| types.len()).sum();
        assert_eq!(total, 68);
        for (category, agent_types) in expected {
            for agent_type in *agent_types {
                assert_eq!(
                    VoiceCatalog::assignment(Some(agent_type)).category,
                    *category,
                    "{agent_type}"
                );
            }
        }
    }

    #[test]
    fn context_mentions_speak_tool_not_html_envelope() {
        let text = VoiceCatalog::context_for_agent_type(Some("planner"));
        assert!(text.contains("speak") || text.contains("mcp__vox__speak"));
        assert!(text.contains("session="));
        assert!(text.contains("emotion") || text.contains("neutral"));
        assert!(!text.contains("chorus:speak"));
        assert!(!text.contains("<!--"));
        assert!(!text.to_lowercase().contains("vox summarizes"));
    }

    #[test]
    fn claude_context_names_mcp_tool_alias() {
        let event = HookEvent {
            name: HookEventName::SessionStart,
            session_id: "s".to_string(),
            turn_id: None,
            agent_type: None,
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        };
        let text = VoiceCatalog::context(&event, HostSource::Claude, None);
        assert!(text.contains("mcp__vox__speak"));
        assert!(text.contains("F1"));
        assert!(
            text.to_lowercase().contains("silence")
                || text.contains("침묵")
                || text.contains("does not")
        );
    }

    #[test]
    fn subagent_context_requests_subagent_priority() {
        let event = HookEvent {
            name: HookEventName::SubagentStart,
            session_id: "s".to_string(),
            turn_id: Some("t".to_string()),
            agent_type: Some("planner".to_string()),
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        };
        let text = VoiceCatalog::context(&event, HostSource::Claude, None);
        assert!(text.contains("subagent"));
        assert!(text.contains("M1"));
        assert!(text.contains("work") || text.contains("priority"));
        assert!(text.contains("do not brief"));
        assert!(text.contains("when your work is done"));
    }

    #[test]
    fn user_prompt_submit_context_is_compact() {
        let event = HookEvent {
            name: HookEventName::UserPromptSubmit,
            session_id: "s".to_string(),
            turn_id: None,
            agent_type: None,
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        };
        let text = VoiceCatalog::context(&event, HostSource::Claude, None);
        assert!(
            text.chars().count() < 220,
            "프롬프트마다 들어가므로 짧게: {}",
            text.chars().count()
        );
        assert!(text.contains("session="));
        assert!(text.contains("Silence only"));
        assert!(text.contains("what changed"));
        assert!(text.contains("next action"));
        assert!(text.contains("ownership"));
    }

    #[test]
    fn session_start_briefs_what_changed_then_next_action() {
        let event = HookEvent {
            name: HookEventName::SessionStart,
            session_id: "s".to_string(),
            turn_id: None,
            agent_type: None,
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        };
        let text = VoiceCatalog::context(&event, HostSource::Claude, None);
        assert!(text.contains("what changed"));
        assert!(text.contains("next action"));
        assert!(text.contains("agent writes"));
        assert!(text.contains("Silence only"));
        assert!(text.contains("vox ui"));
        for gone in ["vox mute", "vox mode", "vox companion"] {
            assert!(!text.contains(gone), "{gone}");
        }
        assert!(text.contains("ownership"));
        assert!(!text.to_lowercase().contains("menu bar"));
        assert!(!text.contains("menubar"));
        assert!(!text.to_lowercase().contains("vox summarizes"));
    }

    #[test]
    fn session_start_says_when_to_pick_each_emotion() {
        let event = HookEvent {
            name: HookEventName::SessionStart,
            session_id: "s".to_string(),
            turn_id: None,
            agent_type: None,
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        };
        let text = VoiceCatalog::context(&event, HostSource::Claude, None);
        assert!(text.contains("concerned when blocked or failing"));
        assert!(text.contains("relieved when a blocker clears"));
        assert!(text.contains("warm after long work"));
        assert!(!text.contains("prosody only"));
    }

    fn subagent_event(agent_type: &str) -> HookEvent {
        HookEvent {
            name: HookEventName::SubagentStart,
            session_id: "s".to_string(),
            turn_id: None,
            agent_type: Some(agent_type.to_string()),
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        }
    }

    fn voices(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn subagent_context(agent_type: &str, category_voices: &HashMap<String, String>) -> String {
        VoiceCatalog::context_with_voices(
            &subagent_event(agent_type),
            HostSource::Claude,
            None,
            category_voices,
        )
    }

    #[test]
    fn category_voices_override_the_role_voice_and_name() {
        let text = subagent_context("code-reviewer", &voices(&[("reviewer", "F3")]));
        assert!(text.contains("voice F3 (제인)"), "{text}");
        assert!(!text.contains("M2"), "{text}");
    }

    #[test]
    fn category_voices_ignore_unknown_voice_ids_and_other_categories() {
        let invalid = subagent_context("code-reviewer", &voices(&[("reviewer", "X9")]));
        assert!(invalid.contains("voice M2 (빌)"), "{invalid}");
        let other = subagent_context("code-reviewer", &voices(&[("planner", "F3")]));
        assert!(other.contains("voice M2 (빌)"), "{other}");
    }

    #[test]
    fn category_voices_can_override_the_default_category() {
        let text = subagent_context("unknown-agent", &voices(&[("default", "M5")]));
        assert!(text.contains("voice M5 (팀)"), "{text}");
    }

    #[test]
    fn empty_category_voices_match_the_plain_context() {
        let event = subagent_event("code-reviewer");
        let plain = VoiceCatalog::context(&event, HostSource::Claude, None);
        assert_eq!(plain, subagent_context("code-reviewer", &HashMap::new()));
    }

    #[test]
    fn category_voices_do_not_change_the_companion_voice() {
        let event = HookEvent {
            name: HookEventName::SessionStart,
            ..subagent_event("code-reviewer")
        };
        let text = VoiceCatalog::context_with_voices(
            &event,
            HostSource::Claude,
            Some("F4"),
            &voices(&[("reviewer", "F3")]),
        );
        assert!(text.contains("voice F4 (셰릴)"), "{text}");
    }

    #[test]
    fn allowed_voice_ids_includes_legacy_aliases_and_engine_voices() {
        let allowed = VoiceCatalog::allowed_voice_ids();
        assert!(!allowed.contains("US_Emma"));
        for voice in [
            "sohee", "ryan", "aiden", "serena", "vivian", "uncle_fu", "ono_anna", "eric", "dylan",
            "F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5",
        ] {
            assert!(allowed.contains(voice), "missing {voice}");
        }
        assert_eq!(VoiceCatalog::persona_for_voice("ryan").voice, "ryan");
        assert_eq!(VoiceCatalog::persona_for_voice("sohee").voice, "sohee");
    }

    #[test]
    fn session_start_lists_all_ten_emotions_and_optional_tone() {
        let event = HookEvent {
            name: HookEventName::SessionStart,
            session_id: "s".to_string(),
            turn_id: None,
            agent_type: None,
            last_assistant_message: None,
            cwd: None,
            subtype: None,
            stop_hook_active: false,
            permission_mode: None,
        };
        let text = VoiceCatalog::context(&event, HostSource::Claude, None);
        for emotion in [
            "neutral",
            "warm",
            "focused",
            "concerned",
            "relieved",
            "tired",
            "excited",
            "calm",
            "urgent",
            "curious",
        ] {
            assert!(text.contains(emotion), "missing emotion {emotion}: {text}");
        }
        assert!(text.contains("tone"), "{text}");
    }
}
