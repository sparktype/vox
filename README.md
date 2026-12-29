# vox

![vox — Local voice for coding agents. Fine gray lines form a waveform beside the vox wordmark.](docs/images/vox-cover.jpg)

Hear when your coding agent finishes a task, needs a decision, or hits a blocker. **vox** reads short updates in English or Korean on your Apple Silicon Mac. You can keep working in another window and replay a message you missed.

Your agent writes the update. vox turns it into speech locally, with no separate speech API key. Your coding agent still uses its own service and privacy settings.

[Quick start](#quick-start) · [Settings](#use-the-settings-screen) · [Voices and models](#choose-a-voice-and-download-a-model) · [Playback](#control-playback) · [Troubleshooting](#troubleshooting)

## Quick start

You'll need an Apple Silicon Mac running macOS 14 or later, about 6 GB of free space for the first setup, and at least one supported agent. The first download needs an internet connection and can take several minutes. If you used debrief, [migrate first](#migrate-from-debrief).

### 1. Install vox

With Homebrew, run these commands in Terminal.

```sh
brew install sparktype/tap/vox
vox init
vox install
```

`vox init` prepares the speech engine and downloads **VoxCPM2** (48 kHz streaming, Korean & English). `vox install` connects your agents and starts the background service, called the **daemon**. macOS starts it again when you log in.

By default, `vox install` connects Codex, Claude Code, and Grok. To limit setup to specific agents, replace the last command with one of the commands below. Combine flags to select more than one agent. Gemini CLI is optional.

| Agent | Install command | Finish setup |
| --- | --- | --- |
| Codex | `vox install --codex` | Reopen Codex. If prompted, review the vox hooks in `/hooks` or **Review hooks** in the app. |
| Claude Code | `vox install --claude` | Restart Claude Code so it can find the vox tools. |
| Grok | `vox install --grok` | Refresh tools with `/mcps`. Use `/hooks-trust` if Grok asks you to trust the project folder. |
| Gemini CLI | `vox install --gemini` | Reopen Gemini CLI and review the vox tool request when it appears. |

<details>
<summary>Build from this checkout</summary>

Install Rust and `uv` first. From the repository root, run the following commands to build and preview the current UI.

```sh
cargo build --release --locked
./target/release/vox ui
```

Press `q` to close the preview. To use this build with your agents, run the following commands.

```sh
./target/release/vox init
./target/release/vox install
export PATH="$HOME/.local/bin:$PATH"
```

A source install copies the binary to `~/.local/bin/vox`. Add the PATH line to your shell profile if needed. Homebrew uses `/opt/homebrew/bin/vox`. If you have both, run `which -a vox` to check which one your shell runs.

</details>

<details>
<summary>Use a separate Codex profile</summary>

Set `CODEX_HOME` to the same absolute path for installation, diagnostics, and removal. Shared skills stay in `~/.agents/skills/`. vox manages one Codex profile per user. Before switching profiles, run `vox uninstall --codex` with the old profile selected.

</details>

### 2. Hear your first update

1. Run `vox ui`. Look for **● On** and **Socket OK** in the top row.
2. Press `1` for **General**. Select **Language** with the arrow keys and choose **English** or **Korean**. Check that **Mute** is **Off**.
3. Press `p` to hear a sample. Press `q` to close the screen. The daemon keeps running.
4. In a new chat with your agent, try this prompt.

> Use the vox speak tool to say “The build is ready for review.”

If the sample plays but the agent stays silent, [check the agent connection](#troubleshooting). The agent calls the `speak` tool through the Model Context Protocol (MCP). There is no `vox speak` shell command.

### Check or replay a briefing in chat

Ask your agent to “Check vox status for this conversation” for a silent report on mute settings, the active mode, and service readiness. Ask it to “Replay my last two briefings in this conversation” to hear recent assistant updates from this chat. The agent needs the session ID from the host hooks to replay messages. Terminal playback with `vox replay` uses history across conversations.

## Use the settings screen

Run `vox ui` whenever you want to change a setting. Changes save immediately to `~/.vox/config.json`. Most apply to the next spoken message. The menus stay in English when you change the spoken language.

```text
 vox   0.16.2   ● On · Running · Socket OK
 VoxCPM2 · Ready · 3.23 GB  ·  First audio: p50 1.0s
┌ Sections · 5 ────┐┌ General · 8 ───────────────────────────────┐
│▌ 1 General       ││▌ Mute                               ○ Off  │
│  2 Voice         ││  Language                      ‹ Korean ›  │
│  3 English       ││  Mode                          ‹ normal ›  │
│  4 Briefing      ││  Companion voice                     ● On  │
│  5 System        ││  Sound cues                          ● On  │
└──────────────────┘└────────────────────────────────────────────┘
```

| Section | What you can do |
| --- | --- |
| `1` **General** | Mute audio, set the spoken language, choose a mode, turn sound cues on or off, or quiet speech during calls. |
| `2` **Voice** | Choose a preset or custom cloned voice, and tune speed, emotion style, and quality. |
| `3` **English** | Select the English voice, adjust speed, or practice listening. |
| `4` **Briefing** | Choose what the agent explains, when you hear updates, and which notices you get. |
| `5` **System** | Set up the voice model, start, stop, or restart the service, connect agents, or turn on permission relay. |

Use `↑` and `↓` to move and `←` and `→` to change a value. `Enter` opens the list of choices or runs the action. Everything stays on this screen, including confirmations and progress.

| Key | Action |
| --- | --- |
| `/` | Search every setting by name or description |
| `f` | Fix the problem shown at the top |
| `p` | Preview the voice, also while choosing one |
| `m` | Mute or unmute. Muting stops current and queued speech at once |
| `s` | Skip what is playing now |
| `r` / `i` | Restart the daemon / install hooks and MCP |
| `?` | Show all keys |

If something keeps vox silent, the second line says what it is, such as **Voice model isn't set up yet**, and the screen opens on the setting that fixes it.

The status panel refreshes every two seconds. **● On** means the daemon is responding. **○ Off** means it is stopped. **▲ Check** means the process and its connection need attention. **First audio** shows how long playback took to start. The median is labeled `p50`. About 95% of requests started within the time marked `p95`.

## Choose a voice and download a model

Both Korean and English (including mixed Korean/English technical terms) use **VoxCPM2 (`mlx-community/VoxCPM2-8bit`)** with native **48 kHz streaming** audio.

| Model | Download size | What to expect |
| --- | ---: | --- |
| **VoxCPM2** | 3.23 GB | Single 48 kHz streaming model for Korean, English, and mixed speech. Includes 8 built-in voice presets, 10 emotions + 3 emotion modes (`Dynamic`, `Expressive`, `Calm`), and Controllable Cloning from your own reference clips. |

1. Open **System** (`5`) and select **Voice model**, press `Enter`, then `y` to confirm. **Ready** means the files are already installed.
2. Watch the size, estimated progress, and elapsed time at the bottom. You can browse other sections while the download runs. The daemon restarts by itself when the model is ready.
3. Open **Voice** (`2`) and choose a built-in speaker (`Announcer`, `Warm Female`, `Bright Female`, `Calm Female`, `Male Announcer`, `Warm Male`, `Crisp Male`, `Deep Male`) or drop a ~30-second clean clip into `~/.vox/voices/` (`.wav`, `.flac`, `.mp3`, `.m4a`) to select `Custom: <name>` for Controllable Cloning.
4. Adjust **Emotion style** (`Dynamic`, `Expressive`, or `Calm`), **Speech speed**, and **Diffusion quality** (`Fast (6)`, `Balanced (10)`, `High (15)`), then press `p` to preview live.

**For listening practice**, set **General → Language** to **English**. In **English**, try **English speed** at `0.90`, **English level** at `B1`, and **Repeat sentences** on. Increase **Sentence pause** to leave time to speak along. **Korean translation** plays the translation after the English text when the agent supplies one.

## Choose when to hear updates

In **General**, turn on **Mute** to silence everything. Turn off **Companion voice** to skip ordinary assistant briefings while keeping work notifications. **Do Not Disturb sync** and **Microphone sync** reduce interruptions automatically. Microphone sync checks whether another app is using the microphone on macOS 14.2 or later. It does not record audio.

| Mode | When to use it |
| --- | --- |
| `normal` | Hear the main agent and its subagents. This is the default. |
| `focus` | Hear the main agent and skip subagent updates. |
| `quiet` | Skip subagent updates and cap volume at 45%. |
| `night` | Keep volume at or below 20% and skip subagent updates. |
| `verbose` | Include subagents and allow more detailed updates. |

In **Briefing**, choose `summary` for the result and next step, `explain` for the reasoning, `learn` for a concept and example, or `review` for risks and checks.

For Claude Code and Codex, **Startup briefing** controls when the agent introduces a task. **After compaction** asks for a recap when the agent resumes after shortening a long conversation. **Progress interval** sets the minimum time between significant updates. The default is 90 seconds. Set it to **Off** to skip progress updates.

## Control playback

| To do this | Run |
| --- | --- |
| Stop the current message | `vox skip` |
| Stop playback and clear the queue | `vox skip --all` |
| Replay the last message | `vox replay` |
| Replay the last three messages, oldest first | `vox replay 3` |
| Check the service and current settings | `vox status` or `vox status --line` |
| Start, stop, or restart the daemon | `vox start`, `vox stop`, or `vox restart` |
| Check the installation | `vox doctor` |

Replay accepts 1–10 messages. History lives in memory until the daemon stops.

### Mute one conversation

Run `vox session off`, then send a prompt in the conversation you want to mute within five minutes. The next conversation to send a prompt gets the change. To restore speech, run `vox session on` and send another prompt in that conversation. Use `vox session list` to check muted sessions and pending changes, or `vox session clear` to clear them all.

### Respond to a Claude Code permission request

If you enabled the optional [permission relay](ONBOARDING.md#permission-relay), run `vox allow` or `vox deny` to review a pending request. When several are waiting, use the request ID to choose one. Requests expire after ten minutes.

## Troubleshooting

Run `vox doctor` first. Match the reported issue to the steps below.

| Symptom | What to try |
| --- | --- |
| The UI looks different or a tab is missing | Run `which -a vox`. For the current checkout, build from source and run `./target/release/vox ui`. |
| The daemon is **Off** | Run `vox start`. If the LaunchAgent is missing, run `vox install` with your original host flags. |
| **Check** or `socket.unreachable` | Run `vox init` if the runtime is missing. Otherwise run `vox restart`. |
| `runtime/uv_missing` or `runtime/disk_space` | Install `uv` with `brew install uv` or free enough disk space, then run `vox init`. |
| `runtime/model_download_failed` | Check access to Hugging Face. Retry **Download model** or run `vox init` to prepare both defaults. If you use a mirror, set `HF_ENDPOINT`. |
| `runtime/handshake_failed` | The speech worker failed its startup check. Verify that you're running the current build and retry `vox init`. If it still fails, inspect the worker log before trying `vox init --repair`, which can rebuild the environment and download VoxCPM2 again. |
| The preview works but your agent is silent | Check **Mute**, **Companion voice**, and `vox session list`. Reopen the agent, review its hooks, and rerun the install command for that agent if needed. |
| `install.binary_stale` | For a source build, run `./target/release/vox install` with the original host flags to refresh the installed copy. |

Look in `~/Library/Caches/vox/worker.log` for worker output and `~/Library/Caches/vox/last-error.json` for the latest recorded error. Models live in `~/.vox/models/` and the speech runtime lives in `~/.vox/runtime/`.

## Update or remove vox

For a Homebrew upgrade, run the following commands.

```sh
brew upgrade sparktype/tap/vox
vox restart
vox doctor
```

Check the [release notes](CHANGELOG.md) for changes to hooks or skills. If needed, rerun `vox install` with the same host flags. For a source update, rebuild and repeat the source installation steps.

To disconnect one agent, use its flag, for example `vox uninstall --codex`. To disconnect all agents, run `vox uninstall`. If you installed with Homebrew, run `brew uninstall sparktype/tap/vox` afterward. Settings and downloaded models remain in `~/.vox/`.

### Migrate from debrief

Run `debrief uninstall` with the old executable and the original `CODEX_HOME`, if applicable. Disable old plugins to avoid duplicate notifications. To keep your preferences, copy `~/.debrief/config.json` to `~/.vox/config.json` only if the destination is missing. Otherwise merge the settings you want to keep. Follow the [quick start](#quick-start) and reopen your agents.

## More help

- [Agent setup and configuration reference](ONBOARDING.md) covers host files, advanced settings, and speech options.
- [Developer guide](DEVELOPER.md) covers the architecture, build process, and tests.
