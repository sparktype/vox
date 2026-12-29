# vox onboarding

[Start with the user guide](README.md) for a first voice test and a tour of the settings. This reference covers host setup, configuration files, and the agent speech tools.

vox runs a background service on Apple Silicon Macs. It uses **VoxCPM2** (48 kHz streaming via MLX) for Korean, English, and mixed speech. The agent writes the text and calls the MCP `speak` tool.

## First installation

Install the executable with Homebrew, prepare the voice runtime, then wire the hosts. Homebrew installs `uv` as a dependency. The first `vox init` takes several minutes and needs about 5 GB of free disk space. It downloads packages from PyPI and the model from Hugging Face. Set `HF_ENDPOINT` to use a Hugging Face mirror.

```sh
brew install sparktype/tap/vox
vox init            # runtime and models
vox install
# vox install --codex --repair
# vox install --claude
# vox install --grok --repair
# vox install --gemini
```

To install from this checkout, use the Rust toolchain (`rustup`):

```sh
cargo build --release --locked
./target/release/vox init
./target/release/vox install
```

A Homebrew install uses `/opt/homebrew/bin/vox` for LaunchAgent, MCP, and hooks. After `brew upgrade sparktype/tap/vox`, run `vox restart` (and `vox install --repair` when the CHANGELOG says so; if `vox doctor` flags `runtime.lock` or `runtime.worker`, run `vox init --repair`). A source build copies the executable to `~/.local/bin/vox`. Add `~/.local/bin` to `PATH` to run the CLI commands below.

If you already run debrief, follow the [migration steps](README.md#migrate-from-debrief) before registering vox with your hosts.

After `vox install`:

1. `vox init` prepares the voice runtime under `~/.vox/runtime/` and downloads the pinned VoxCPM2-8bit model under `~/.vox/models/voxcpm2-8bit/`. If `vox doctor` reports `runtime.*` problems, run `vox init --repair`.
2. LaunchAgent (`com.vox.tts`) starts `vox daemon` (or run `vox start`).
3. Confirm MCP server `vox` is registered for your host(s).
4. **Claude Code:** restart the app so `mcp__vox__speak` and `mcp__vox__install` appear. Skills: `~/.claude/skills/vox-{install,speak}`.
5. **Grok:** run **`/mcps`** so `vox__speak` and `vox__install` appear. Skills: `~/.grok/skills/vox-{install,speak}`. Use `search_tool` / `use_tool` when the host requires it. Side-effect hooks live in `~/.grok/hooks/vox.json` (skip a stale briefing, fixed notices, a SessionStart `vox restart` line when the daemon is down). They do not inject the turn-briefing paragraph — Grok discards an allowing hook’s stdout, so the contract stays on the skill and MCP. Outside your home directory, run `/hooks-trust` or those hooks stay off.
6. **Codex:** use `vox install --codex --repair` for Codex only. MCP and hooks live in `$CODEX_HOME/config.toml` and `$CODEX_HOME/hooks.json` (default `~/.codex`); pass the same `CODEX_HOME` to install, doctor, and uninstall. Shared skills remain in `~/.agents/skills` (`vox-install`, `vox-speak`). If install or `vox doctor` says the hook hash is missing, review vox in `/hooks` (App: Review hooks). A matching hash prints no review line. One Codex profile per user is managed; uninstall using the previous profile before switching. The optional plugin (`plugins/vox`) contains skills only; update or disable older plugin copies to avoid duplicate hooks.
7. Claude and Codex can also announce a complex goal, a milestone or a continuation after automatic compaction. In `vox ui` (Briefing tab) pick `learn` for concept explanations or `review` for risk checks. At the end of a user-visible turn the agent speaks once via MCP `speak`: what changed, then one next action. Silence only when the turn adds nothing new.

Repair without wiping unrelated host settings:

```sh
vox install --repair
# or, when MCP already works:
#   Claude: mcp__vox__install  { "hosts": ["claude"], "repair": true }
#   Grok:   vox__install       { "hosts": ["grok"], "repair": true }
```

## Daily use

```sh
vox status [--line]
vox ui                          # all settings: General, Voice, English, Briefing, System (/ search, f fix, m mute, s skip, ? keys, q close)
vox session off|on|list|clear   # mute only the chat that sends the next prompt within 5 minutes
vox skip [--all]
vox replay [n]
vox allow [id]
vox deny [id]
vox doctor
vox start
vox stop
vox restart
```

- **Mode** — `normal` (default); `focus` / `quiet` / `night` suppress `priority=subagent`; quiet/night also lower volume ceilings; `verbose` includes subagent speech
- **Mute** — pause or restore speech (`vox ui`, General, or press `m`). Turning it on also stops current and queued speech
- **Companion voice** — turns companion-lane speech on or off in `vox ui` (work lane still plays when mute is off). The old setting commands (`vox mute`, `vox mode`, `vox companion`, `vox dnd`, `vox mic`, `vox voice`, `vox briefing`, `vox english`) now print “이 설정은 vox ui에서 바꿔 주세요.” and exit 64
- **skip / replay** — `skip` stops the current utterance (`--all` also clears the queue); submitting a new prompt in Claude, Codex, or Grok automatically drops that session’s earlier companion briefing (decision waits, notices, and other sessions stay); a Grok `StopCancelled` with `user_interrupt` does the same; `replay [n]` replays the last n played utterances (1–10, oldest first; memory only)
- **Earcons** — short tones before decision, attention, failure, and done notices. Turn them off with **Sound cues** in `vox ui`; mute silences them too
- **doctor** — diagnostics, including MCP wiring and socket reachability. The first matching recovery is `vox init` (voice runtime not ready), `vox install --repair`, `vox restart`, or `vox start`
- **start / stop / restart** — bootstrap an existing LaunchAgent, disable and bootout it (keeping the binary and plist), or restart the daemon

Agents call MCP `speak`. Hosts spawn `/opt/homebrew/bin/vox mcp` (source build: `~/.local/bin/vox mcp`) after install. `vox speak` is not a command.

## Configuration

Settings live in `~/.vox/config.json`, and downloaded models live in `~/.vox/models/`. The daemon reloads `config.json` on every utterance. Change it with `vox ui`. An invalid value is rejected before the file changes. A file that cannot be decoded falls back to defaults for that utterance: mode `normal`, mute off, companion on.

| Key | Where |
| --- | --- |
| `english`, `muted`, `mode`, `companionEnabled`, `earcons`, `nightWhisper`, `dndSync`, `micSync` | `vox ui` General |
| `briefingStyle`, `briefingStart`, `briefingResume`, `progressIntervalSeconds`, `briefingReminder`, `longTurnSeconds`, `sessionLabel`, `teamNotices` | `vox ui` Briefing |
| `permissionRelay` | `vox ui` System |
| `companionVoice`, `emotionMode`, `speechSpeed`, `synthesisSteps` | `vox ui` Voice |
| `englishVoice`, `englishSpeed`, `englishLevel`, `englishTerms`, `englishRepeat`, `englishBilingual`, `shadowingMs` | `vox ui` English |

Drop custom reference clips (`.wav`, `.flac`, `.mp3`, `.m4a`) into `~/.vox/voices/` to select `custom:<name>` in `vox ui` or set `"referenceAudio"` in `config.json` for Controllable Cloning. If a clip cannot be read, vox speaks with a generated voice instead of going silent and writes the reason to `~/Library/Caches/vox/worker.log`.

`volumeCeilings`, `categoryVoices`, `voiceSpeeds`, `companionVoice`, `referenceAudio`, `emotionMode`, `speechSpeed`, `synthesisSteps`, `nightWhisper`, `earcons`, `briefingReminder`, `permissionRelay`, and `pronunciations` (defaults cover `vox`, `Codex`, `Grok`, `MCP`, `API`, `SQL`, `CLI`, `URL`, etc.) are stored in the same file. Playback uses the voice on each `speak` call. Companion playback follows `companionVoice` if set, otherwise the per-session rotation in `~/Library/Application Support/vox/session-voices.json`. Work-lane roles use the [voice catalog](crates/vox-core/src/voice_catalog.rs).

Host wiring is separate. `vox install` writes absolute paths. `vox install` (the `--repair` flag is accepted for compatibility; every install is an idempotent repair) rewrites owned files and leaves a file alone when its digest no longer matches the install manifest.

| Host | Where | After install |
| --- | --- | --- |
| Claude Code | `~/.claude.json` | `mcpServers.vox`. Restart Claude. |
| Claude Code | `~/.claude/settings.json` | start-family hooks |
| Claude Code | `~/.claude/skills/vox-*` | `vox-install`, `vox-speak` |
| Codex | `~/.codex/config.toml` and `~/.codex/hooks.json` | MCP (`[mcp_servers.vox]`) plus hooks. Trust them in `/hooks` only when the current hash is missing. |
| Codex | `~/.agents/skills/` | `vox-install`, `vox-speak` |
| Grok | `~/.grok/config.toml` | `[mcp_servers.vox]`. Run `/mcps`. |
| Grok | `~/.grok/hooks/vox.json` | Side-effect hooks only. No turn-briefing paragraph. `/hooks-trust` outside home. |
| Grok | `~/.grok/skills/` | `vox-install`, `vox-speak` |
| Gemini CLI (opt-in `--gemini`) | `~/.gemini/settings.json` | `mcpServers.vox` (`mcp_vox_speak` / `mcp_vox_install`) plus hooks; shares `~/.agents/skills/` |

After a Homebrew upgrade, `vox doctor` tells you to run `vox init --repair` when the embedded runtime lock changed. Without a runtime the daemon waits and hooks ask you to run `vox init` first.

Limit a repair to one host with `--claude`, `--codex`, `--grok`, or `--gemini`. When MCP already works, call `install` with `{ "hosts": ["claude"], "repair": true }`.

## Permission relay

Claude Code can forward tool approval requests to vox. This optional feature is off by default. To enable it, set `"permissionRelay": true` in `~/.vox/config.json` and start Claude Code with `claude --dangerously-load-development-channels server:vox`. Use this only if you trust the installed vox server to receive tool details and relay your decisions.

Run `vox allow` or `vox deny` to see the pending request. Check the tool and input before confirming. If multiple requests are pending, select one with `vox allow <id>` or `vox deny <id>`. The original Claude Code dialog stays open and the first response wins.

## Agent tools

- `status` returns the effective mode, mute state, service connection, runtime readiness, and a suggested recovery step. An optional `session` includes per-chat mute information.
- `replay` requires `session`. Set `count` from 1 to 10 (default 1) to queue previously played companion briefings from that conversation.
- `install` requires a nonempty `hosts` array. Check `hostActions` for each agent and `nextStep` for runtime setup.
- `speak` returns JSON and structured content. `queued` confirms queue admission, `submitted` indicates an older daemon acknowledged the request, and `skipped` includes a `reasonCode`. Playback happens after admission.

The stdio server supports MCP 2026-07-28 discovery and legacy initialization. Reconnect clients after updating. Claude permission relay uses legacy initialization.

## Agent rules (all hosts)

- Spoken text is the agent’s job. At the end of each user-visible turn, speak once: **what changed**, then the one **next action** or wait.
- After writing, changing, or analyzing code, the next action names what you must verify yourself (behavior change, deletion, security or data path, an assumption, how to check or undo), so you keep code ownership and cognitive debt stays low. Trivial changes and subagents skip this.
- **Silence only** if nothing new and no next action. No file lists or checklists.
- Only `text` is required (≤ 800 chars). Optional:
  - `voice`: VoxCPM2 presets (`announcer`, `warm_female`, `bright_female`, `calm_female`, `announcer_male`, `warm_male`, `crisp_male`, `deep_male`), `custom:<name>` from `~/.vox/voices/`, or legacy aliases (`sohee`–`uncle_fu`, `F1`–`M5`, `af_heart`); on `lane=companion` the server uses `companionVoice` if set, else one rotating voice per `session`, so omit it; work lane uses the voice you pass
  - `emotion`: 10 values (`neutral`, `warm`, `focused`, `concerned`, `relieved`, `tired`, `excited`, `calm`, `urgent`, `curious`) — applied directly in the VoxCPM2 control prompt along with inter-sentence pauses and volume shaping
  - `tone`: companion lane only, up to 200 characters of natural-language delivery guidance such as `"calm and reassuring"`, applied directly by VoxCPM2 together with `emotion`, `emotionMode`, `speed`, and `nightWhisper`
  - `speed`: 0.7–2.0 (default `0.93`) — mapped to 5-tier pacing cues in the VoxCPM2 control prompt
  - `volume`: 0.0–1.0 (default `0.85`)
  - `priority`: `main` (default) or `subagent`
  - `lane`: `companion` (default) or `work`
  - `session`: host session id; keeps the companion voice
  - `intent`: `decision` only (`main` only): the user must decide or approve; plays through quiet/night/companion-off, not mute
- Follow the mode guidance Claude and Codex hooks append (focus: one sentence; quiet: short or silent, tagged `(mic)`, `(dnd)`, or `(dnd, mic)` when a restriction raised quiet; night: decisions only; muted: do not call speak). Grok hooks do not deliver that paragraph. Grok reads `mode`, `muted`, and `reason` (only when the microphone or Do Not Disturb raised the mode) from the speak reply.
- Pass `session` with the host session id so that chat keeps its companion voice. Speed ~0.93, volume ~0.85. Work lane keeps the voice you pass. Subagents do not brief the user, but speak once when their work is done: `priority=subagent`, `lane=work`, one fact.
- Do not put speech JSON or HTML comments in the chat body.
- Settings, session mute, replay, and diagnostics: `vox ui`, `vox session off`, `vox skip`, `vox replay`, `vox doctor`.
