// 훅/스킬 마크다운, MCP 등록 메타데이터, LaunchAgent plist — 모두 바이너리 안에 내장된 텍스트
use crate::hook_event::HookEventName;
use crate::hook_event::HostSource;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedHookHandler {
    pub r#type: String,
    pub command: String,
    pub timeout: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddedHookEntry {
    pub hooks: Vec<EmbeddedHookHandler>,
}

pub struct EmbeddedTemplates;

impl EmbeddedTemplates {
    /// 두 호스트가 모두 지원하는 훅. 컨텍스트 주입(시작 계열) + 고정 문구 알림(PermissionRequest·Stop)
    /// + 세션 정리(SessionEnd). 브리핑 발화는 Stop 추출이 아니라 MCP `speak`다.
    const COMMON_HOOK_EVENTS: [HookEventName; 6] = [
        HookEventName::SessionStart,
        HookEventName::UserPromptSubmit,
        HookEventName::SubagentStart,
        HookEventName::PermissionRequest,
        HookEventName::Stop,
        HookEventName::SessionEnd,
    ];
    /// Claude Code에만 있는 이벤트 — 에이전트가 말할 수 없는 순간의 고정 문구 알림과 자동 압축 알림.
    const CLAUDE_ONLY_HOOK_EVENTS: [HookEventName; 8] = [
        HookEventName::StopFailure,
        HookEventName::Notification,
        HookEventName::Elicitation,
        HookEventName::PermissionDenied,
        HookEventName::TeammateIdle,
        HookEventName::TaskCompleted,
        HookEventName::PreCompact,
        HookEventName::PostCompact,
    ];

    /// Codex에만 있는 이벤트(Claude 쪽 압축은 위 목록에 있다). Interrupt는 그 세션 브리핑을 끊는다.
    const CODEX_ONLY_HOOK_EVENTS: [HookEventName; 3] = [
        HookEventName::PreCompact,
        HookEventName::PostCompact,
        HookEventName::Interrupt,
    ];

    /// Grok은 허용하는 UserPromptSubmit의 stdout을 버린다. 브리핑 계약은 스킬과 MCP에 두고,
    /// 훅은 모델이 읽지 않아도 되는 부작용만 한다.
    const GROK_HOOK_EVENTS: [HookEventName; 10] = [
        HookEventName::SessionStart,
        HookEventName::UserPromptSubmit,
        HookEventName::Stop,
        HookEventName::StopFailure,
        HookEventName::Notification,
        HookEventName::PermissionDenied,
        HookEventName::PreCompact,
        HookEventName::PostCompact,
        HookEventName::StopCancelled,
        HookEventName::SessionEnd,
    ];

    /// Gemini CLI가 지원하는 순간(서브에이전트 시작·압축 끝은 없다). 키는 설치기가 `native_name`으로 바꾼다.
    const GEMINI_HOOK_EVENTS: [HookEventName; 6] = [
        HookEventName::SessionStart,
        HookEventName::UserPromptSubmit,
        HookEventName::PermissionRequest,
        HookEventName::Stop,
        HookEventName::SessionEnd,
        HookEventName::PreCompact,
    ];

    pub fn hook_events(host: HostSource) -> Vec<HookEventName> {
        match host {
            HostSource::Gemini => Self::GEMINI_HOOK_EVENTS.to_vec(),
            HostSource::Grok => Self::GROK_HOOK_EVENTS.to_vec(),
            HostSource::Claude => {
                let mut events = Self::COMMON_HOOK_EVENTS.to_vec();
                events.extend(Self::CLAUDE_ONLY_HOOK_EVENTS);
                events
            }
            HostSource::Codex => {
                let mut events = Self::COMMON_HOOK_EVENTS.to_vec();
                events.extend(Self::CODEX_ONLY_HOOK_EVENTS);
                events
            }
        }
    }
    /// install = MCP/셸 설치 동작, speak = MCP speak 계약.
    pub const SKILL_NAMES: [&'static str; 2] = ["install", "speak"];
    /// 예전에 설치했던 스킬. 설치 기록에 있고 내용이 그대로면 설치·복구가 지운다.
    pub const RETIRED_SKILL_NAMES: [&'static str; 1] = ["setup"];

    pub fn hook_entry(executable: &Path, source: HostSource) -> EmbeddedHookEntry {
        EmbeddedHookEntry {
            hooks: vec![EmbeddedHookHandler {
                r#type: "command".to_string(),
                command: format!(
                    "{} hook --source {}",
                    Self::shell_quote(&executable.to_string_lossy()),
                    source.as_str()
                ),
                // 최초 실행 시 콜드 스타트가 2초를 넘을 수 있다. Gemini는 밀리초 단위다.
                timeout: if source == HostSource::Gemini {
                    5000
                } else {
                    5
                },
            }],
        }
    }

    pub fn mcp_registration(executable: &Path) -> (String, Vec<String>) {
        (
            executable.to_string_lossy().to_string(),
            vec!["mcp".to_string()],
        )
    }

    /// Codex(`~/.codex/config.toml`)와 Grok(`~/.grok/config.toml`)이 공유하는 TOML MCP 조각.
    pub fn mcp_toml_fragment(executable: &Path) -> String {
        format!(
            "[mcp_servers.vox]\ncommand = \"{}\"\nargs = [\"mcp\"]\nenabled = true\nstartup_timeout_sec = 15\ntool_timeout_sec = 120",
            Self::toml_string(&executable.to_string_lossy())
        )
    }

    /// Grok 스킬은 `~/.grok/skills`에 있다. 훅은 부작용만 하고 턴 브리핑 문단은 넣지 않는다.
    pub fn grok_skills(executable: &Path) -> Vec<(&'static str, String)> {
        let command = Self::shell_quote(&executable.to_string_lossy());
        vec![
            (
                "install",
                Self::skill(
                    "vox-install",
                    "Install or repair the vox daemon (VoxCPM2 48kHz streaming) and Grok MCP registration. Prefer MCP tool vox__install (search_tool/use_tool); else shell install --grok --repair.",
                    &format!(
                        "## Preferred — MCP (when vox is already registered)\n\n\
1. `search_tool` query: `vox install` (or `vox speak`)\n\
2. `use_tool` tool_name: `vox__install` with:\n\n\
```json\n{{ \"hosts\": [\"grok\"], \"repair\": true }}\n```\n\n\
- `hosts`: required array of the hosts to repair\n\
- `repair`: default true\n\n\
3. Run **`/mcps`** so Grok reloads tools.\n\n\
## Shell — first install or MCP timeout\n\n\
```bash\nvox install --grok --repair\n```\n\n\
Or the installed executable:\n\n\
```bash\n{command} install --grok --repair\n```\n\n\
## After success\n\n\
- **Run `vox init` right after install** (needs `uv`; builds the voice runtime and downloads the model, several GB). Until it finishes the daemon stays parked and nothing is spoken. The install result says \"다음으로 `vox init`을 실행해 주세요.\" (MCP: `nextStep`) when the runtime is not ready\n\
- LaunchAgent running `vox daemon`\n\
- `~/.grok/config.toml` has `# BEGIN vox-mcp` … `[mcp_servers.vox]`\n\
- Skills: vox-install, vox-speak (`~/.grok/skills/`)\n\
- Tools: `vox__speak`, `vox__install`\n\n\
## Grok notes\n\n\
Grok gets **no** SessionStart speech context: the vox-speak skill and the MCP tools are the contract. Side-effect hooks in `~/.grok/hooks/vox.json` only skip a stale briefing, speak fixed notices, and show a daemon-down `systemMessage` on SessionStart. Outside your home directory, run `/hooks-trust` or those hooks stay off. `vox status --line` is one line for a Grok Build status line."
                    ),
                ),
            ),
            ("speak", Self::grok_speak_skill_markdown(executable)),
        ]
    }

    pub fn grok_speak_skill_markdown(executable: &Path) -> String {
        Self::companion_speak_skill_markdown(
            "vox speak (Grok)",
            "Grok has **no SessionStart speech context** — this skill is the durable contract. Hook stdout is not the briefing.\n\n\
1. `search_tool` query `vox speak` if needed\n\
2. `use_tool` **`vox__speak`** with JSON below",
            executable,
        )
    }

    /// Claude Code / Codex 스킬 디렉터리를 위한 영속 speak 계약.
    pub fn claude_codex_speak_skill_markdown(executable: &Path) -> String {
        Self::companion_speak_skill_markdown(
            "vox speak",
            "| Host | Tool |\n| --- | --- |\n\
| Claude Code | `mcp__vox__speak` |\n\
| Codex | `speak` on server `vox` |\n\
| Grok | `vox__speak` (`search_tool` / `use_tool`) |",
            executable,
        )
    }

    fn companion_speak_skill_markdown(title: &str, tool_intro: &str, executable: &Path) -> String {
        format!(
            "---\n\
name: vox-speak\n\
description: 'Turn-end spoken briefing via MCP speak (Claude: mcp__vox__speak; Codex: speak on server vox; Grok: vox__speak). Use when a user-visible turn ends.'\n\
---\n\n\
# {title}\n\n\
{tool_intro}\n\n\
At the end of each user-visible turn, call speak **once**. Two short sentences in the user's language: **what changed**, then the one **next action** or wait. The agent writes the line. **Silence only** if nothing new and no next action. No file lists, checklists, or chat paste. No HTML/JSON speech in the chat body.\n\n\
**Code ownership:** after writing, changing, or analyzing code, the next action is the one thing the user must verify themselves (a behavior change, a deletion, a security or data path, an assumption you made, how to check or undo). Skip it for trivial changes.\n\n\
| Field | Required | Notes |\n\
|-------|----------|--------|\n\
| text | yes | ≤ 800 chars. Follow the current hook for explanation style and language. In bilingual mode use one English line followed by its Korean translation on a new line |\n\
| phase | no | Default `final`. Only when the hook requests it, also use `start` for complex goals, `progress` for important changes, or `resume` after compaction. Include `session`, use main priority, omit decision intent |\n\
| voice | no | VoxCPM2 presets (`announcer`, `warm_female`, `bright_female`, `calm_female`, `announcer_male`, `warm_male`, `crisp_male`, `deep_male`), `custom:<name>` from `~/.vox/voices/`, or legacy aliases (`F1`–`M5`, `sohee`, `ryan`, `af_heart`). Omit on `lane=companion` to use `companionVoice` or session rotation |\n\
| speed / volume | no | default 0.93 (0.7–2.0) / 0.85 (0.0–1.0) |\n\
| session | no | Host session id from the hook; keeps the companion voice |\n\
| lane | no | `companion` (default) / `work` (facts only, prefer `neutral`) |\n\
| priority | no | `main` / `subagent` |\n\
| emotion | no | `neutral`, `warm` (long work done), `focused` (mid-task), `concerned` (blocked or failing), `relieved` (a blocker clears), `tired` (rarely), `excited` (big win or breakthrough), `calm` (steady reassurance), `urgent` (needs immediate attention), `curious` (exploring or investigating) |\n\
| tone | no | Optional companion delivery style hint (≤ 200 chars) applied by VoxCPM2, e.g., \"warm and upbeat\" or \"calm podcast tone\" |\n\
| intent | no | `decision`: the user must decide or approve before work continues. Plays through quiet/night/companion-off with a chime; mute still silences it. Main only |\n\n\
Modes: focus = one sentence, quiet = one short sentence or silence, night = only `intent=decision`, muted = do not call speak. Claude/Codex hooks append the current mode; Grok gets it from the speak reply (`mode`, `muted`, `reason`) — follow it next turn.\n\n\
Subagents **do not brief** the user, but speak once when their work is done: `priority=subagent`, `lane=work`, one fact.\n\n\
Controls: `vox ui` (settings), `vox skip [--all]`, `vox replay [n]`, `vox doctor`. Binary: `{executable}`.",
            title = title,
            tool_intro = tool_intro,
            executable = executable.to_string_lossy(),
        )
    }

    pub fn skills(executable: &Path) -> Vec<(&'static str, String)> {
        let command = Self::shell_quote(&executable.to_string_lossy());
        let install_skill = Self::skill(
            "vox-install",
            "Install or repair the vox daemon (VoxCPM2 48kHz streaming), MCP tools (speak/install), and Claude/Codex/Grok host wiring. Prefer MCP install tool when available.",
            &format!(
                "## Preferred (when MCP already works)\n\n\
Call MCP tool `install` on server `vox`:\n\n\
- Claude: `mcp__vox__install`\n\
- Grok: `vox__install` (`search_tool` / `use_tool`)\n\
- Codex: tool `install` on server `vox`\n\n\
Arguments:\n\n\
- `hosts`: required array of the hosts to repair — `\"claude\"`, `\"codex\"`, `\"grok\"`, `\"gemini\"`\n\
- `repair`: boolean, default **true**\n\n\
Examples:\n\
- Codex only: `{{ \"hosts\": [\"codex\"], \"repair\": true }}`\n\
- Claude only: `{{ \"hosts\": [\"claude\"], \"repair\": true }}`\n\
- Grok only: `{{ \"hosts\": [\"grok\"], \"repair\": true }}`\n\n\
Use `status` to diagnose Vox. Select the hosts the user wants to repair and follow the returned `hostActions` and `nextStep`.\n\n\
Then refresh the host (Codex/Claude: restart; Grok: `/mcps`). In Codex, review vox in `/hooks` (App: Review hooks); never write trust hashes on the user's behalf.\n\n\
## Shell (first install or MCP timeout)\n\n\
```bash\nvox install --codex --repair\n# other hosts: --claude | --grok; omit flags only for all hosts\n```\n\n\
Or use the installed binary: `{command} install --codex --repair`. Keep the same `CODEX_HOME` for install, doctor and uninstall; default is `~/.codex`. Shared skills remain in `~/.agents/skills`.\n\n\
## After install\n\n\
1. **Run `vox init` right after install** (needs `uv`; builds the voice runtime and downloads the model, several GB). Until it finishes the daemon stays parked and nothing is spoken. The install result says \"다음으로 `vox init`을 실행해 주세요.\" (MCP: `nextStep`) when the runtime is not ready\n\
2. LaunchAgent running `vox daemon`; host MCP registration for `vox`\n\
3. Skills: vox-install, vox-speak\n\
4. Tools: speak + install (Grok: `vox__speak` / `vox__install`)\n\
5. Check with `vox doctor`"
            ),
        );
        vec![
            ("install", install_skill),
            ("speak", Self::claude_codex_speak_skill_markdown(executable)),
        ]
    }

    pub fn launch_agent(executable: &Path) -> String {
        let path = Self::xml_escape(&executable.to_string_lossy());
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
\t<key>Label</key>\n\
\t<string>com.vox.tts</string>\n\
\t<key>ProgramArguments</key>\n\
\t<array>\n\
\t\t<string>{path}</string>\n\
\t\t<string>daemon</string>\n\
\t</array>\n\
\t<key>RunAtLoad</key>\n\
\t<true/>\n\
\t<key>KeepAlive</key>\n\
\t<true/>\n\
</dict>\n\
</plist>\n"
        )
    }

    fn skill(name: &str, description: &str, body: &str) -> String {
        // YAML 단일 인용으로 감싸 설명 속 ": " 가 매핑으로 읽히지 않게 한다.
        let description = description.replace('\'', "''");
        format!("---\nname: {name}\ndescription: '{description}'\n---\n\n# {name}\n\n{body}")
    }

    fn shell_quote(value: &str) -> String {
        format!("'{}'", value.replace('\'', "'\\''"))
    }

    fn toml_string(value: &str) -> String {
        value.replace('\\', "\\\\").replace('"', "\\\"")
    }

    fn xml_escape(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_install_start_hooks_only_and_mcp_meta() {
        let executable = Path::new("/Applications/vox.app/Contents/MacOS/vox");

        let names = |host| -> std::collections::HashSet<&'static str> {
            EmbeddedTemplates::hook_events(host)
                .iter()
                .map(|e| e.as_str())
                .collect()
        };
        let common = [
            "SessionStart",
            "UserPromptSubmit",
            "SubagentStart",
            "PermissionRequest",
            "Stop",
            "SessionEnd",
        ];
        let codex_only = ["PreCompact", "PostCompact", "Interrupt"];
        assert_eq!(
            names(HostSource::Codex),
            common.into_iter().chain(codex_only).collect()
        );
        let claude_only = [
            "StopFailure",
            "Notification",
            "Elicitation",
            "PermissionDenied",
            "TeammateIdle",
            "TaskCompleted",
            "PreCompact",
            "PostCompact",
        ];
        assert_eq!(
            names(HostSource::Claude),
            common.into_iter().chain(claude_only).collect()
        );
        let grok = [
            "SessionStart",
            "UserPromptSubmit",
            "Stop",
            "StopFailure",
            "Notification",
            "PermissionDenied",
            "PreCompact",
            "PostCompact",
            "StopCancelled",
            "SessionEnd",
        ];
        assert_eq!(names(HostSource::Grok), grok.into_iter().collect());
        let skill_keys: std::collections::HashSet<_> = EmbeddedTemplates::skills(executable)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(skill_keys, ["install", "speak"].into_iter().collect());
        assert_eq!(EmbeddedTemplates::SKILL_NAMES, ["install", "speak"]);

        let (command, args) = EmbeddedTemplates::mcp_registration(executable);
        assert_eq!(command, executable.to_string_lossy());
        assert_eq!(args, vec!["mcp".to_string()]);

        let toml = EmbeddedTemplates::mcp_toml_fragment(executable);
        assert!(toml.contains("[mcp_servers.vox]"));
        assert!(toml.contains(&executable.to_string_lossy().to_string()));
        assert!(toml.contains("mcp"));
        assert!(toml.contains("tool_timeout_sec = 120"));

        let skill = EmbeddedTemplates::grok_speak_skill_markdown(executable);
        assert!(skill.contains("vox__speak"));
        assert!(skill.contains("search_tool") || skill.contains("use_tool"));
        assert!(skill.contains("priority") || skill.contains("lane") || skill.contains("emotion"));
        assert!(skill.contains("companion") || skill.contains("F1"));
        assert!(!skill.contains("chorus:speak"));
        assert!(
            skill.contains("intent"),
            "speak 스킬에 intent 안내가 있어야 한다"
        );
        assert!(skill.contains("vox replay"));

        let grok_skills: std::collections::HashMap<_, _> =
            EmbeddedTemplates::grok_skills(executable)
                .into_iter()
                .collect();
        let grok_keys: std::collections::HashSet<_> = grok_skills.keys().copied().collect();
        assert_eq!(grok_keys, ["install", "speak"].into_iter().collect());
        assert!(grok_skills["install"].contains("vox__install"));
        assert!(
            grok_skills["install"].contains("/mcps")
                && grok_skills["install"].contains("/hooks-trust"),
            "Grok 고유 안내는 install 스킬로 옮긴다"
        );
        assert!(
            grok_skills["speak"].contains("use_tool")
                || grok_skills["speak"].contains("vox__speak")
        );
        assert!(
            grok_skills["speak"].contains("companion") || grok_skills["speak"].contains("emotion")
        );

        for source in [HostSource::Codex, HostSource::Claude, HostSource::Grok] {
            let entry = EmbeddedTemplates::hook_entry(executable, source);
            assert_eq!(entry.hooks.len(), 1);
            assert_eq!(entry.hooks[0].r#type, "command");
            assert_eq!(
                entry.hooks[0].command,
                format!(
                    "'/Applications/vox.app/Contents/MacOS/vox' hook --source {}",
                    source.as_str()
                )
            );
            assert_eq!(entry.hooks[0].timeout, 5);
        }

        let combined = EmbeddedTemplates::skills(executable)
            .into_iter()
            .map(|(_, v)| v)
            .chain(
                EmbeddedTemplates::grok_skills(executable)
                    .into_iter()
                    .map(|(_, v)| v),
            )
            .collect::<Vec<_>>()
            .join("\n");
        assert!(combined.contains("vox ui"));
        for gone in ["vox mute", "vox mode", "vox companion"] {
            assert!(!combined.contains(gone), "{gone}");
        }
        assert!(combined.contains("vox doctor"));
        assert!(!combined.to_lowercase().contains("menu bar"));
        assert!(!combined.contains("menubar"));
        assert!(
            combined.to_lowercase().contains("mcp") || combined.to_lowercase().contains("grok")
        );
        assert!(combined.contains("mcp__vox__speak") || combined.contains("speak"));
        assert!(
            combined.contains("companion")
                || combined.contains("emotion")
                || combined.contains("lane")
        );
        assert!(combined.to_lowercase().contains("claude"));
        assert!(!combined.to_lowercase().contains("listen mode"));
        assert!(!combined.to_lowercase().contains("digest"));
        assert!(!combined.to_lowercase().contains("python"));
        assert!(!combined.to_lowercase().contains("node_repl"));
    }

    #[test]
    fn speak_skills_brief_what_changed_then_next_action() {
        let executable = Path::new("/Applications/vox.app/Contents/MacOS/vox");
        for skill in [
            EmbeddedTemplates::grok_speak_skill_markdown(executable),
            EmbeddedTemplates::claude_codex_speak_skill_markdown(executable),
        ] {
            assert!(skill.contains("what changed"));
            assert!(skill.contains("next action"));
            assert!(skill.contains("Silence only"));
            assert!(skill.contains("do not brief"));
            assert!(skill.contains("when their work is done"));
            assert!(skill.contains("ownership"));
            assert!(
                skill.contains("companionVoice"),
                "고정 목소리 설정을 알려야 한다"
            );
            assert!(!skill.to_lowercase().contains("vox summarizes"));
        }
    }

    #[test]
    fn gemini_hooks_cover_its_native_events_with_millisecond_timeout() {
        assert_eq!(
            EmbeddedTemplates::hook_events(HostSource::Gemini),
            vec![
                HookEventName::SessionStart,
                HookEventName::UserPromptSubmit,
                HookEventName::PermissionRequest,
                HookEventName::Stop,
                HookEventName::SessionEnd,
                HookEventName::PreCompact,
            ]
        );
        let entry = EmbeddedTemplates::hook_entry(Path::new("/bin/vox"), HostSource::Gemini);
        assert_eq!(entry.hooks[0].timeout, 5000);
        assert!(entry.hooks[0].command.ends_with("hook --source gemini"));
        assert_eq!(
            EmbeddedTemplates::hook_entry(Path::new("/bin/vox"), HostSource::Claude).hooks[0]
                .timeout,
            5
        );
    }

    #[test]
    fn launch_agent_runs_daemon_without_an_app_bundle() {
        let executable = Path::new("/Users/example/.local/bin/vox");
        let plist = EmbeddedTemplates::launch_agent(executable);

        assert!(plist.contains("<key>Label</key>"));
        assert!(plist.contains("<string>com.vox.tts</string>"));
        assert!(plist.contains("<string>/Users/example/.local/bin/vox</string>"));
        assert!(plist.contains("<string>daemon</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(plist.contains("<key>KeepAlive</key>\n\t<true/>"));
        assert!(!plist.contains("AssociatedBundleIdentifiers"));
        assert!(!plist.contains("/bin/sh"));
        assert!(!plist.contains("menubar"));
    }

    #[test]
    fn speak_and_install_skills_document_engines_emotions_and_tone() {
        let executable = Path::new("/Users/example/.local/bin/vox");
        for skill in [
            EmbeddedTemplates::grok_speak_skill_markdown(executable),
            EmbeddedTemplates::claude_codex_speak_skill_markdown(executable),
        ] {
            for speaker in [
                "announcer",
                "warm_female",
                "bright_female",
                "calm_female",
                "announcer_male",
                "warm_male",
                "crisp_male",
                "deep_male",
                "custom:<name>",
            ] {
                assert!(skill.contains(speaker), "missing speaker {speaker}");
            }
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
                assert!(skill.contains(emotion), "missing emotion {emotion}");
            }
            assert!(skill.contains("| tone |"), "missing tone field");
            assert!(skill.contains("≤ 200 chars"));
            assert!(skill.contains("VoxCPM2"));
            assert!(!skill.contains("Supertonic") && !skill.contains("Kokoro"));
        }
        for (_, install_skill) in EmbeddedTemplates::skills(executable)
            .into_iter()
            .chain(EmbeddedTemplates::grok_skills(executable))
            .filter(|(name, _)| *name == "install")
        {
            assert!(install_skill.contains("VoxCPM2"));
            assert!(!install_skill.contains("Supertonic") && !install_skill.contains("Kokoro"));
        }
    }

    #[test]
    fn install_skills_tell_the_agent_to_run_init_right_after_install() {
        let executable = Path::new("/Applications/vox.app/Contents/MacOS/vox");
        for (_, skill) in EmbeddedTemplates::skills(executable)
            .into_iter()
            .chain(EmbeddedTemplates::grok_skills(executable))
            .filter(|(name, _)| *name == "install")
        {
            assert!(
                skill.contains("Run `vox init` right after install"),
                "{skill}"
            );
            assert!(
                skill.contains("다음으로 `vox init`을 실행해 주세요."),
                "{skill}"
            );
            assert!(!skill.contains("(not by `vox install`)"));
        }
    }

    #[test]
    fn skill_descriptions_are_yaml_quoted() {
        let executable = Path::new("/Applications/vox.app/Contents/MacOS/vox");
        let all = EmbeddedTemplates::skills(executable)
            .into_iter()
            .chain(EmbeddedTemplates::grok_skills(executable));
        for (name, markdown) in all {
            let line = markdown
                .lines()
                .find(|l| l.starts_with("description: "))
                .unwrap();
            assert!(
                line.starts_with("description: '") && line.ends_with('\''),
                "{name}: {line}"
            );
        }
    }
}
