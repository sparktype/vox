# vox developer guide

## Product boundary

vox is a macOS 14+ Apple Silicon TTS service delivered as one Rust executable plus a single Python inference worker (revised 2026-12-09, see `docs/superpowers/specs/2026-12-09-mlx-worker-design.md`). Python is allowed only for that worker (`worker.py`, mlx-audio on MLX); hooks, MCP, the daemon, the queue, and playback stay Rust. Its responsibilities are deliberately narrow:

1. prepare the voice runtime and model with `vox init` (a uv-managed venv in `~/.vox/runtime/`, VoxCPM2-8bit in `~/.vox/models/voxcpm2-8bit/`); `vox install` no longer downloads the model;
2. install the executable, LaunchAgent (`com.vox.tts`), host MCP registration, skills (`vox-install` / `vox-speak`), and lifecycle hooks;
3. accept agent MCP tools:
   - **`speak`**: `text`; optional `phase` (`start`, `progress`, `resume`, default `final`), `voice` (VoxCPM2 presets `announcer`, `warm_female`, `bright_female`, `calm_female`, `announcer_male`, `warm_male`, `crisp_male`, `deep_male`, `custom:<name>` from `~/.vox/voices/`, or legacy aliases `sohee`–`uncle_fu`, `F1`–`M5`, `af_heart`; `companionVoice`/session voice on `companion`), `emotion` (10 values: `neutral`, `warm`, `focused`, `concerned`, `relieved`, `tired`, `excited`, `calm`, `urgent`, `curious`), `tone` (companion lane, up to 200 characters of natural-language delivery guidance), `speed` (default `0.93`, 0.7–2.0), `volume` (default `0.85`, 0.0–1.0), `priority`, `lane` (`companion`|`work`), `session`, `intent` (`decision`);
   - **`install`**: explicit non-empty `hosts`, optional `repair` (default `true`);
   - **`status`**: optional `session`, read-only diagnostics;
   - **`replay`**: required `session` and optional `count` (1–10), scoped to played companion briefings;
4. synthesize locally through `MlxBackend` over newline-delimited JSON. The worker streams native 48 kHz VoxCPM2 audio chunks for playback with `cpal`, with spoken-script normalization, 120-char chunking, 0.35s default inter-sentence silence, reference-audio Controllable Cloning, and one stored base voice per preset so every utterance keeps the same speaker.
5. expose diagnostics through `vox status` and `vox doctor` (`last-error.json`, `latency.jsonl`).

The coding agent owns summarization and selects spoken text and voice/emotion/tone/speed parameters.

Claude and Codex use the same session state for hooks and MCP. A main `final` request counts toward the Stop reminder once the daemon confirms queue admission for the current turn. Earlier phases require an active turn, a session ID, main priority and no decision intent. Start and resume share one opening per turn. Progress has its own per-turn cooldown. Automatic PostCompact schedules a single resume instruction for the next UserPromptSubmit. In English bilingual mode send both lines in one `text` field, for example `"Tests passed.\n테스트가 통과했습니다."`.

## Source layout

```text
Cargo.toml                      workspace: vox-core, vox-tts, vox
crates/
├── vox/
│   └── src/main.rs             CLI entry point: parses VoxCommand, routes to vox-core
├── vox-core/
│   └── src/
│       ├── resident_service.rs      pid + socket + daemon lifecycle
│       ├── vox_daemon.rs            speech accept loop over Unix socket
│       ├── speech_envelope.rs       internal wire model and validation
│       ├── speech_request.rs        envelope + SpeechPriority + lane + emotion + tone
│       ├── speech_lane.rs           companion | work
│       ├── speech_emotion.rs        10-value emotion enum + EmotionProsody / delivery metadata
│       ├── voice_catalog.rs         VoxCPM2 presets, custom reference voices, and legacy aliases
│       ├── mcp_server.rs            stdio JSON-RPC MCP (tools: speak, install)
│       ├── mcp_speak_tool.rs        speak arg parse + UDS submit
│       ├── mcp_install_tool.rs      install/repair via RuntimeInstaller
│       ├── mcp_toml_config.rs       Codex/Grok TOML MCP ownership markers (# BEGIN vox-mcp)
│       ├── hook_adapter.rs          Codex, Claude, Grok, Gemini event adaptation
│       ├── mode_policy.rs           mute / companion_enabled / subagent suppress / volume ceiling
│       ├── speech_queue.rs          bounded serialized speech queue
│       ├── unix_socket.rs           local resident transport
│       ├── runtime_init.rs          `vox init`: uv venv, hash-locked install, model download, worker handshake
│       ├── runtime_installer.rs     executable and LaunchAgent lifecycle
│       ├── embedded_templates.rs    hooks, skills (Claude/Codex + Grok variants)
│       ├── host_installer.rs        safe hook/skill/MCP merge/uninstall
│       ├── pronunciation.rs         default & custom pronunciation dictionary (vox → 복스, etc.)
│       └── diagnostics.rs           status, doctor findings, last-error, latency log
└── vox-tts/
    ├── runtime/                     worker.py, requirements.in, requirements.lock (embedded into the binary)
    └── src/
        ├── mlx_backend.rs           MlxBackend: worker lifecycle, per-sentence requests, cancel, restart backoff
        └── audio_player.rs          cpal 48 kHz playback driver
docs/archive/                 superseded Python-era designs (not product truth)
.github/workflows/ci.yml      macos-15 cargo test + clippy + release build
.github/workflows/release.yml tag push (v*) runs tests/clippy, builds a release tarball + SHA-256 checksum
```

The pre-rewrite Swift sources (`Sources/`, `SwiftTests/`, `Package.swift`) and earlier TTS backends (Candle, Qwen3-TTS, Ming, Supertonic 3, Kokoro, ONNX Runtime) have been removed. Korean, English, and mixed text run on a single local VoxCPM2 (`mlx-community/VoxCPM2-8bit`) MLX worker.

## Process model

```text
vox install
        │ Homebrew: wires /opt/homebrew/bin/vox (no copy) · source build: copies ~/.local/bin/vox
        ▼
LaunchAgent (com.vox.tts, gui/<uid>, KeepAlive)
        │ ProgramArguments: [<executable>, "daemon"]
        ▼
vox daemon
        └── ResidentService
              ├── pid file (~/Library/Caches/vox/daemon.pid)
              ├── Unix socket server (~/Library/Application Support/vox/vox.sock)
              ├── VoxDaemon + SpeechQueue (sentence-level pipelined synthesis & playback)
              ├── MlxBackend → Python worker (VoxCPM2 48 kHz streaming via mlx-audio)
              └── AudioPlayer (cpal, 48 kHz)

vox init [--repair] (runtime + model, run once before install)
vox ui (all settings) | session | skip | replay | allow | deny | status | doctor | start | stop | restart

Codex / Claude / Grok / Gemini
  │ spawn: <executable> mcp   (stdio MCP)
  ▼
vox mcp
  ├── tools/call speak   → validate → UDS → ResidentService
  └── tools/call install → RuntimeInstaller (same as CLI install)
```

## Host install paths

| Host | Settings / MCP | Skills | Hooks |
| --- | --- | --- | --- |
| Codex | `~/.codex/config.toml` → `[mcp_servers.vox]` | `~/.agents/skills/vox-*` | start-family + lifecycle in `~/.codex/hooks.json` |
| Claude | `~/.claude.json` → `mcpServers["vox"]` | `~/.claude/skills/vox-*` | start-family + lifecycle in `~/.claude/settings.json` |
| Grok | `~/.grok/config.toml` → `[mcp_servers.vox]` | `~/.grok/skills/vox-*` | `~/.grok/hooks/vox.json`, ten side-effect events. UserPromptSubmit stdout, including `additionalContext`, is discarded, so the briefing contract stays in skills and MCP. SessionStart may set `systemMessage` when the daemon is down. |
| Gemini CLI (opt-in `--gemini`) | `~/.gemini/settings.json` → `mcpServers["vox"]` | shared `~/.agents/skills/vox-*` (no separate copy) | `~/.gemini/settings.json` (`SessionStart`, `BeforeAgent`, `AfterAgent`, `Notification` (`ToolPermission`), `SessionEnd`, `PreCompress`; millisecond timeouts) |

Skills installed for every host: **`vox-install`**, **`vox-speak`**. Grok skill bodies use Grok tool names (`vox__speak` / `vox__install`) and `/mcps`.

Claude Code reads user-scope MCP servers from `~/.claude.json` only — `mcpServers` in `~/.claude/settings.json` is ignored. `HostInstaller` writes the registration to `~/.claude.json` and removes legacy entries from `settings.json` on install/repair.

MCP registration points at the executable (`executable_url_for`: `/opt/homebrew/bin/vox` when running from the Homebrew Cellar, else `~/.local/bin/vox`) with `args: ["mcp"]`. When the path changes, a JSON entry whose `command`/`args` still match the recorded registration gets only those two keys rewritten (host-added `type`/`env` stay), and previously owned hook entries that differ from the current entry are removed. TOML hosts use ownership markers `# BEGIN vox-mcp` / `# END vox-mcp`. `tool_timeout_sec = 120` (install may run longer than speak).

## Speech contract (MCP `speak`)

| Field | Constraints |
| --- | --- |
| text | required: non-empty, ≤ 800 chars |
| voice | optional: VoxCPM2 presets (`announcer`, `warm_female`, `bright_female`, `calm_female`, `announcer_male`, `warm_male`, `crisp_male`, `deep_male`), `custom:<name>` from `~/.vox/voices/`, or legacy aliases (`sohee`–`uncle_fu`, `F1`–`M5`, `af_heart`); on `lane=companion`, uses `companionVoice` if set, else the rotating voice for `session` |
| emotion | optional: 10 rich values (`neutral`, `warm`, `focused`, `concerned`, `relieved`, `tired`, `excited`, `calm`, `urgent`, `curious`; default `neutral`); combined into the VoxCPM2 control prompt along with inter-sentence pauses and volume shaping |
| tone | optional for the companion lane, up to 200 characters of natural-language tone/delivery style instruction from the agent (e.g., `"warm and upbeat"`, `"calm podcast tone"`), applied directly by VoxCPM2 together with `emotion`, `emotionMode`, `speed`, and `nightWhisper` |
| speed | optional: 0.7–2.0 finite (default `0.93`); mapped to 5-tier pacing cues in the VoxCPM2 control prompt |
| volume | optional: 0.0–1.0 finite (default `0.85`) |
| priority | optional: `main` (default) or `subagent` |
| lane | optional: `companion` (default) or `work` |
| session | optional: host session id; keeps the companion voice |
| intent | optional: `decision` only (`main` priority only); user must decide or approve before work continues; plays with a chime through `quiet`, `night`, and `companionEnabled=false` (still silenced by `mute`) |

No HTML comments or speech JSON in the chat body. Each user-visible turn is one spoken line: what changed, then one next action. After code work the next action names what the user must verify to keep code ownership (cognitive-debt reduction); wording only, not enforced in code. Silence only if nothing new and no next action. The agent writes the line. The speak reply is `{"ok":true,"mode":...}` plus `muted` when muted and `reason` only when microphone or Do Not Disturb raised the effective mode. Internal `SpeechEnvelope` validation backs UDS frames after MCP parse.

Policy (`ModePolicy::admit`):

- **mute** rejects all speech
- **`companion_enabled == false`** (General in `vox ui`) rejects `lane=companion`; work lane still plays
- **focus / quiet / night** reject `priority=subagent`
- **quiet / night** apply volume ceilings (0.45 / 0.20)
- **work** lane forces neutral emotion for prosody

`SpeechRequest.priority` / `lane` / `emotion` / `tone` are request fields (not host hook event names).

Host tool display names:

| Host | speak | install |
| --- | --- | --- |
| Claude Code | `mcp__vox__speak` | `mcp__vox__install` |
| Grok | `vox__speak` | `vox__install` |
| Codex | `speak` (server `vox`) | `install` (server `vox`) |
| Gemini CLI | `mcp_vox_speak` | `mcp_vox_install` |

## MCP tool `install`

| Field | Constraints |
| --- | --- |
| hosts | required non-empty array of `codex` / `claude` / `grok` / `gemini` |
| repair | optional boolean (default `true`) |

Uses the MCP process executable as the source binary for `RuntimeInstaller` (same path as CLI `vox install`). The model comes from `vox init`, not `install`.

The stdio server supports MCP 2026-07-28 request metadata and legacy initialization. Claude's optional permission relay uses legacy initialization. CLI and hook callers use the one-byte socket acknowledgement. MCP speech requests ask for a queue receipt, and session replay uses a distinct socket command.

## Runtime lifecycle & disk layout

`vox init` (spec 2026-12-09) prepares the runtime and model: check `uv` (`runtime/uv_missing`), check about 5 GB free (`runtime/disk_space`), `uv python install 3.12` and a venv, `uv pip sync --require-hashes` from the hash-locked `requirements.lock` (`runtime/install_failed`), write `worker.py` / lock / `runtime.json`, download the model with resume (`runtime/model_download_failed`), and handshake with `worker.py serve` waiting for `ready` (`runtime/handshake_failed`). It is idempotent: a plain run fixes whatever drifted and always handshakes; `--repair` additionally rebuilds the venv and force-downloads the model (`--force`) when the handshake fails. The model is pinned to revision `41d3337e8b7f2843a75841595fc14e4b9a7a4b96`. On success it restarts the daemon if the LaunchAgent exists and clears parking errors; a daemon that starts normally clears them too. The first run takes minutes and several GB and needs PyPI and Hugging Face access (`HF_ENDPOINT` mirror, or a proxy). `vox doctor` reports `runtime.uv|venv|lock|model|worker`; after an upgrade that changes the embedded lock it points to `vox init --repair`. Without a runtime the daemon parks with `runtime/not_initialized` and hooks tell the user to run `vox init` first.

`vox install` prepares `~/.vox`. A source build copies the executable to `~/.local/bin/vox` (atomic write via `renameatx_np`, mode 0755; a directory at that path is refused). A Homebrew install neither copies nor chmods the brew link; uninstall never removes it, and install removes a previous `~/.local/bin/vox` copy whose digest matches the manifest. The agent restarts when the executable digest differs from the last install record. Install then writes host MCP, skills, Claude/Codex/Grok(/Gemini) hooks, and LaunchAgent `com.vox.tts`. A successful install then asks the daemon to speak one work-lane confirmation. If the daemon or audio is unavailable, install still exits 0 and records `install/chime_unavailable`. If the voice runtime is not ready, install skips the confirmation, records nothing, and prints the next step (`vox init`); MCP `install` returns it as `nextStep`. Install is always an idempotent repair, so `--repair` is accepted for compatibility only, and install never re-bootstraps a daemon parked with `runtime/not_initialized`. Bootstrap is `enable`, `bootout`, `bootstrap`, with one retry. Owned-file digests prevent uninstall from removing a binary whose contents differ from the manifest.

Runtime files:

- `~/.vox/config.json` (a direct CLI invocation with `VOX_HOME` uses `$VOX_HOME/.vox/config.json`)
- `~/.vox/runtime/{venv/,worker.py,requirements.lock,runtime.json}`
- `~/.vox/models/voxcpm2-8bit/` and optional `~/.vox/voices/` (custom reference audio clips)
- `~/Library/Application Support/vox/{vox.sock,install-manifest.json,session-voices.json,session-state.json,session-mutes.json,permissions/}`
- `~/Library/Caches/vox/{daemon.pid,last-error.json,latency.jsonl,worker.log}`
- `~/Library/LaunchAgents/com.vox.tts.plist`

`vox start` bootstraps the existing plist and does not rewrite it. A live pid prints `이미 실행 중입니다.` and does not bootout. `vox stop` disables and bootouts the job, keeps the plist and the binary, and prints `서비스를 중지했습니다.` `vox daemon` parks until SIGTERM or SIGINT. A second live daemon exits 0. A missing runtime or model records `last-error.json`, skips the socket, and stays running so KeepAlive does not spin.

Synthesis/playback failures and queue rejections write `~/Library/Caches/vox/last-error.json`. `vox doctor` prints them.

## Build and verification

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo build --release
```

GitHub Actions runs workspace tests and Clippy with `--locked` on `macos-15`, builds the `vox` executable for `aarch64-apple-darwin`, and verifies its architecture. A tag push matching `v*` also checks that `vox help` reports the tagged version, then publishes `vox-<tag>-arm64.tar.gz` and its SHA-256 checksum to GitHub Releases.

`VoxVersion::CURRENT` reads `0.17.0` from the workspace through `CARGO_PKG_VERSION`. The release tag for this version is `v0.17.0`. The `sparktype/tap/vox` formula installs the prebuilt executable and declares `uv` as a dependency. Users finish setup with `vox init` and then `vox install`.

Inspect the release binary with `file target/aarch64-apple-darwin/release/vox`. Worker tests run without a model: `VOX_WORKER_FAKE=1` makes `worker.py` emit deterministic sine chunks (ready immediately). End-to-end synthesis needs a real `vox init` on an Apple Silicon Mac. `VOX_TEST_MODEL_DIR` belonged to the removed Candle smoke test.

## Change rules

- Add a focused failing test before behavior changes.
- Check callers and downstream impact before editing an existing symbol (use an impact-analysis or code-graph tool when available, or search references across the workspace).
- Keep each host’s hook set exact. Claude and Codex keep start-family plus their host-only events. Grok’s owned file is `GROK_HOOK_EVENTS` (side effects only; do not put the turn-briefing paragraph there). Skills are `vox-install` + `vox-speak` (Grok via `grok_skills`). MCP tools are `speak` + `install`.
- Codex hook trust (`codex_trust.rs`) hashes the normalized command identity the way Codex main did in 2026-10, including `async: false`. SessionEnd and Interrupt clamp timeout to 1–3. Look up the current group and handler index only. Do not recommend `--dangerously-bypass-hook-trust`.
- Do not persist hook payload text or synthesized audio.
- Preserve unrelated host settings and modified installed files.
- Python is allowed only as the single inference worker (`worker.py`). Do not add Python to hooks, MCP, or wrappers, and do not reintroduce Node, Rust-side ONNX Runtime (`ort`) / Supertonic 3 (the worker's Python dependency is the only allowed form), Candle / `qwen_tts`, WSOLA, HTTP TTS servers, STT, or HTML speech envelopes.
- Run `cargo test --workspace`, `cargo clippy --workspace --all-targets`, and the release build before claiming completion.

## Active specs

| Spec | Topic |
| --- | --- |
| `docs/superpowers/specs/2026-07-15-swift-single-binary-tts-design.md` | Single-binary Swift TTS (superseded by the Rust rewrite; envelope contract superseded earlier) |
| `docs/superpowers/specs/2026-07-17-menubar-resident-tts-design.md` | Earlier menu-bar process (superseded for packaging) |
| `docs/superpowers/specs/2026-09-29-daemon-single-binary-design.md` | Headless daemon and CLI controls (implemented; body still says chorus) |
| `docs/superpowers/specs/2026-07-19-mcp-speak-tool-design.md` | MCP speak + install + Grok (see errata for product truth) |
| `docs/superpowers/specs/2026-07-22-reflective-companion-design.md` | Lane, emotion, 도우미 음성 (attitude/timing superseded 2026-09-29 by the turn briefing) |
| `docs/superpowers/specs/2026-09-30-rust-rewrite-design.md` | Rust rewrite: crate boundaries, synchronous concurrency model, native-tls pin, deployment pipeline (Supertonic/ONNX parts superseded) |
| `docs/superpowers/specs/2026-12-09-mlx-worker-design.md` | MLX inference worker, `vox init`, worker protocol, Candle removal (revision 1) |

Older material lives under `docs/archive/` and is not product truth.

## Codex integration and plugin assets

`CodexPaths` is the shared config-path source. CLI and the live MCP install runner resolve `CODEX_HOME` at the process boundary, then inject it into installers and diagnostics. Default constructors use the supplied home so test fixtures never inherit an unrelated real Codex profile. Shared skills stay in `~/.agents/skills`.

`EmbeddedTemplates` owns `vox-install`/`vox-speak` skill content. Regenerate the optional skills-only plugin (`plugins/vox`) with:

```sh
cargo run -p vox-core --example export_plugin_skills
cargo test -p vox-core --test codex_paths_contract
```

The parity test rejects stale skill copies, retired setup skills, and duplicate plugin lifecycle hooks. Plugin installation alone does not register MCP or lifecycle hooks; run `vox install` with explicit host flags. Codex trust approval stays in `/hooks` (App: Review hooks). The trust hash probe tracks the October 2026 format and is advisory, not a replacement for Codex's own review.
