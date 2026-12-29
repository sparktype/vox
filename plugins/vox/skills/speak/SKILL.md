---
name: vox-speak
description: 'Turn-end spoken briefing via MCP speak (Claude: mcp__vox__speak; Codex: speak on server vox; Grok: vox__speak). Use when a user-visible turn ends.'
---

# vox speak

| Host | Tool |
| --- | --- |
| Claude Code | `mcp__vox__speak` |
| Codex | `speak` on server `vox` |
| Grok | `vox__speak` (`search_tool` / `use_tool`) |

At the end of each user-visible turn, call speak **once**. Two short sentences in the user's language: **what changed**, then the one **next action** or wait. The agent writes the line. **Silence only** if nothing new and no next action. No file lists, checklists, or chat paste. No HTML/JSON speech in the chat body.

**Code ownership:** after writing, changing, or analyzing code, the next action is the one thing the user must verify themselves (a behavior change, a deletion, a security or data path, an assumption you made, how to check or undo). Skip it for trivial changes.

| Field | Required | Notes |
|-------|----------|--------|
| text | yes | ≤ 800 chars. Follow the current hook for explanation style and language. In bilingual mode use one English line followed by its Korean translation on a new line |
| phase | no | Default `final`. Only when the hook requests it, also use `start` for complex goals, `progress` for important changes, or `resume` after compaction. Include `session`, use main priority, omit decision intent |
| voice | no | VoxCPM2 presets (`announcer`, `warm_female`, `bright_female`, `calm_female`, `announcer_male`, `warm_male`, `crisp_male`, `deep_male`), `custom:<name>` from `~/.vox/voices/`, or legacy aliases (`F1`–`M5`, `sohee`, `ryan`, `af_heart`). Omit on `lane=companion` to use `companionVoice` or session rotation |
| speed / volume | no | default 0.93 (0.7–2.0) / 0.85 (0.0–1.0) |
| session | no | Host session id from the hook; keeps the companion voice |
| lane | no | `companion` (default) / `work` (facts only, prefer `neutral`) |
| priority | no | `main` / `subagent` |
| emotion | no | `neutral`, `warm` (long work done), `focused` (mid-task), `concerned` (blocked or failing), `relieved` (a blocker clears), `tired` (rarely), `excited` (big win or breakthrough), `calm` (steady reassurance), `urgent` (needs immediate attention), `curious` (exploring or investigating) |
| tone | no | Optional companion delivery style hint (≤ 200 chars) applied by VoxCPM2, e.g., "warm and upbeat" or "calm podcast tone" |
| intent | no | `decision`: the user must decide or approve before work continues. Plays through quiet/night/companion-off with a chime; mute still silences it. Main only |

Modes: focus = one sentence, quiet = one short sentence or silence, night = only `intent=decision`, muted = do not call speak. Claude/Codex hooks append the current mode; Grok gets it from the speak reply (`mode`, `muted`, `reason`) — follow it next turn.

Subagents **do not brief** the user, but speak once when their work is done: `priority=subagent`, `lane=work`, one fact.

Controls: `vox ui` (settings), `vox skip [--all]`, `vox replay [n]`, `vox doctor`. Binary: `vox`.