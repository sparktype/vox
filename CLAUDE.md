# CLAUDE.md

Guidance for agents working in this repository.

## 팀 정보

**팀**: 개발생산성본부\
**오너**: 박상선 책임매니저\
**리포**: github.com/sparktype/vox

**팀 구성 시 모델**: `claude-sonnet-4-6`(Sonnet 4.6)만 사용합니다.\
HMG 사내 AI에서 Opus는 지원되지 않으며, Agent 파라미터 `model: "sonnet"`으로 지정합니다.

## 프로젝트 개요

vox는 Codex·Claude Code·Grok용 **로컬 TTS 전용** macOS Apple Silicon 서비스입니다.\
Rust 실행 파일 `vox`가 헤드리스 LaunchAgent, MCP (`speak` · `install`), start-family hook/skill 배선, 음성 런타임·모델 준비(`vox init`), 큐·재생을 담당하고, 합성은 **Qwen3-TTS 1.7B CustomVoice**를 mlx-audio(MLX)로 돌리는 **Python 추론 워커 하나**(`worker.py`)가 맡습니다.

**2026-12-09 개정: Python은 추론 워커 한정으로만 허용합니다.** 워커는 `vox init`이 uv로 만드는 `~/.vox/runtime/` venv에서 실행되고, 해시 고정 `requirements.lock`으로 의존성을 고정합니다. 훅·MCP·데몬·큐·재생은 계속 Rust입니다. `hook_voice`, `tts_server`, pytest, FastAPI, Whisper, LLM 요약은 여전히 재도입하지 마세요. 워커 밖의 Python(훅·MCP·래퍼 스크립트)도 금지입니다.\
**Candle 경로(`QwenEngine`, `qwen_tts`, `candle-*`, WSOLA, 첫 청크 분할)는 제거되었습니다.** 같은 머신·96자 첫 문장·각 1~2회 실측에서 Candle F16은 RTF 1.4~1.6(첫 청크 9.5~25초), mlx-audio 8bit는 RTF 0.36(스트리밍 첫 청크 약 0.75초)이었습니다(양자화·speed 차이가 있는 비교). 근거는 `docs/superpowers/specs/2026-12-09-mlx-worker-design.md`입니다.\
**Swift 소스(`Sources/`, `SwiftTests/`, `Package.swift`)와 이전 Rust Supertonic 3 / ONNX Runtime(`ort`) 백엔드는 제거되었습니다.** 재도입하지 마세요.\
**2026-12-17 개정: 언어별 엔진 선택.** Supertonic 3은 추론 워커(`worker.py`) 안의 Python 의존성(`supertonic`, `onnxruntime`)으로만 허용합니다. Rust 쪽 `ort`·Candle·WSOLA는 계속 금지입니다. 근거는 `docs/superpowers/specs/2026-12-17-multi-engine-tts-design.md`입니다.

## 툴체인 (필수)

Rust 툴체인(`rustup`)으로 빌드·테스트합니다.

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release
```

| 항목 | 값 |
|------|-----|
| 워크스페이스 | `vox-core`(lib) · `vox-tts`(lib, `MlxBackend`와 내장 `runtime/worker.py`·`requirements.lock`) · `vox`(bin) |
| 플랫폼 | macOS 14+, arm64 (Apple Silicon, MLX) |
| 버전 | `VoxVersion::CURRENT` = `0.15.0` (`CARGO_PKG_VERSION`, 태그 `v0.15.0`) |
| 환경변수 | `VOX_HOME` (직접 실행한 CLI의 홈 경로 기준, 기본 `~`. 런타임·모델 경로도 이 아래), `VOX_WORKER_FAKE=1` (워커가 모델 없이 결정적 사인파 청크를 내는 테스트용 가짜 모드), `HF_ENDPOINT` (모델을 미러에서 받을 때) |
| 사용자 설치 | `brew install sparktype/tap/vox`(프리빌트 바이너리, 포뮬러는 `depends_on "uv"`) → `vox init`(런타임+모델, 첫 실행은 수 분과 수 GB, PyPI·Hugging Face 접근 필요) → `vox install`(호스트 배선, 모델은 받지 않음). 소스 빌드는 `cargo build --release` 뒤 같은 순서 |

## 규범 문서

1. `README.md` — 사용자 진입점
2. `DEVELOPER.md` — 개발·빌드·범위
3. `ONBOARDING.md` — 설치·일상 사용
4. `docs/superpowers/specs/2026-07-15-swift-single-binary-tts-design.md` — 승인 설계 (envelope speech contract는 2026-07-19로 대체, 전체 구현은 Rust 재작성으로 대체)
5. `docs/superpowers/specs/2026-07-17-menubar-resident-tts-design.md` — 이전 메뉴바 상주 (패키징은 2026-09-29 데몬 스펙으로 대체)
5a. `docs/superpowers/specs/2026-09-29-daemon-single-binary-design.md` — 헤드리스 데몬 · CLI (구현됨. 본문 식별자는 chorus)
5b. `docs/superpowers/specs/2026-10-14-communication-channels-design.md` — 다시 듣기·끊기, 결정 대기 `intent`, 모드 지침, 효과음, 압축 알림
6. `docs/superpowers/specs/2026-07-19-mcp-speak-tool-design.md` — MCP speak + install + Grok (승인; 상단 errata 참고)
7. `docs/superpowers/specs/2026-07-22-reflective-companion-design.md` — lane · emotion · 도우미 음성 (태도·타이밍은 2026-09-29 턴 브리핑으로 대체)
8. `docs/superpowers/specs/2026-09-30-rust-rewrite-design.md` — Rust 재작성: 크레이트 경계, 동기 동시성 모델, 배포 파이프라인 (Supertonic/ONNX 부분은 대체됨)
8a. `docs/superpowers/specs/2026-12-09-mlx-worker-design.md` — MLX 추론 워커(Python 금지 원칙 개정), `vox init`, 워커 프로토콜, Candle 제거(개정 1)
8b. `docs/superpowers/specs/2026-12-17-settings-ui-design.md` — 설정은 `vox ui`에서만(CLI 설정 명령 제거)
8c. `docs/superpowers/specs/2026-12-17-multi-engine-tts-design.md` — 언어별 엔진 선택(Qwen3·Ming·Supertonic), 워커 프로토콜 2, 재시작 때 모델 다운로드
9. `docs/archive/` — 폐기된 Python 시대 문서 (제품 진실 아님)

## 제품 경계

**포함**

- 언어별 엔진(`koreanEngine`·`englishEngine`, `qwen`|`ming`|`supertonic`, 기본 `qwen`, 모르는 값은 `qwen`): `vox ui`의 Korean·English 탭에서 고릅니다. 각 탭의 Download model로 모델을 미리 받을 수 있습니다. 영어 엔진은 영어 듣기 모드의 영어 원문에만 쓰고 나머지(번역 포함)는 한국어 엔진입니다. Ming은 mlx-audio의 `mlx-community/Ming-3.0-tts-0.5B-8bit`(내장 목소리 `US_Emma`·`US_James`·`UK_George`·`UK_Charlotte`·`US_Stella`, `instruct`·`speed`는 쓰지 않음), Supertonic은 PyPI `supertonic`(`Supertone/supertonic-3`, `F1`–`F5`·`M1`–`M5`, 문장 전체를 한 청크로)이며 둘 다 44.1 kHz입니다. 저장소·리비전·폴더는 `TtsEngine::model()`·`model_directory()` 한 곳. 다른 엔진의 목소리 이름은 `TtsEngine::resolve_voice`가 가까운 목소리로 바꿉니다. 워커 프로토콜 2: `synthesize`에 `engine`(·`model_dir`), `chunk`에 `sample_rate`, 오류 코드 `model_missing`. 데몬은 모델이 준비된 엔진 폴더만 워커에 넘기고(`TtsEngine::ready_extra_engines`) 없는 엔진·실패한 문장(소리가 나가기 전)은 Qwen으로 읽습니다. 모델은 `vox restart`(·`vox ui`의 `r`)가 재시작 전에 앞에서 받고(`download_selected_models`), 데몬·`vox init`·`vox install`은 받지 않습니다. `doctor`는 고른 엔진에 `runtime.model.<engine>`을 봅니다
- **Qwen3-TTS 1.7B CustomVoice**(기본 `mlx-community/Qwen3-TTS-12Hz-1.7B-CustomVoice-8bit`, 저장소 상수 `MLX_MODEL_REPO` 한 곳)를 mlx-audio 워커로 실행(`MlxBackend`, 24 kHz, 문장마다 요청 하나, 스트리밍 청크 재생, `speed`는 모델 인자로 전달) + 오디오 재생 (`cpal`). 워커 프로토콜은 stdin/stdout 한 줄 JSON(`synthesize`·`cancel`·`shutdown` / `ready`·`chunk`·`done`·`error`)이고 stdin이 닫히면 워커도 끝납니다. 연속 2회 spawn·사망 실패 시 60초간 재시작하지 않습니다
- MCP `speak` (`text`, 선택 `voice`(Qwen3-TTS 화자 `sohee`·`ryan`·`aiden`·`serena`·`vivian`·`eric`·`dylan`·`ono_anna`·`uncle_fu` 또는 레거시 별칭 `F1`–`M5`, companion은 `companionVoice` 또는 세션 순환 목소리)/`emotion`(10종: `neutral`, `warm`, `focused`, `concerned`, `relieved`, `tired`, `excited`, `calm`, `urgent`, `curious`)/`tone`(200자 이하 자연어 어조·전달 스타일 지시)/`speed`(기본 0.93, 0.7–2.0)/`volume`(기본 0.85, 0.0–1.0)/`priority`/`lane`/`session`/`intent`). `intent: "decision"`(main 전용)은 결정 효과음과 함께 quiet·night·도우미 꺼짐을 뚫고 mute만 막습니다. 응답은 `{"ok":true,"mode":…}`(+`muted`, 모드가 올라갔을 때만 `reason`) + MCP `install` (`hosts`, `repair`)
- Unix domain socket (`~/Library/Application Support/vox/vox.sock`) + `vox daemon`의 `ResidentService` (LaunchAgent `com.vox.tts`, `gui/<uid>`)
- CLI: `init [--repair]` / `install` / `uninstall` / `daemon` / `start` / `stop` / `restart` / `status [--line]` / `doctor` / `ui` (모든 설정은 여기서만. ratatui 박스 화면: 위는 `Diagnostics::service_state_and_rows`(데몬·모델·첫 소리), 아래 탭 다섯 개 Daemon·General·Briefing·Korean·English의 설정 항목을 `ConfigurationCommands::apply_*`로 즉시 저장, `r`·`i`는 화면을 잠시 내리고 y/N 확인 뒤 `vox restart`·`vox install` 코드를 그대로 실행) / `session off|on|list|clear` / `skip [--all]` / `replay [n]` / `allow|deny [id]` / `hook` / `mcp` (`speak` CLI 없음). 옛 설정 명령 `mute`·`mode`·`companion`·`dnd`·`mic`·`voice`·`briefing`·`english`는 `VoxCommand::MovedToUi`로 “이 설정은 vox ui에서 바꿔 주세요.”와 종료 코드 64. `skip`·`replay`는 데몬 소켓 제어 명령이며, Claude·Codex·Grok의 UserPromptSubmit은 같은 세션의 지난 companion 브리핑(결정 대기 제외)을 자동으로 끊고, replay 기록은 재생된 발화 최대 10개(데몬 메모리). 설치 성공 뒤 작업 레인으로 “설치가 끝났습니다. 이제 에이전트가 말하면 들려 드립니다.”를 한 번 말합니다. 재생에 실패해도 설치는 성공이고 `install/chime_unavailable`을 남깁니다. 런타임이 준비되지 않았으면 말하지 않고 “다음으로 `vox init`을 실행해 주세요.”를 출력합니다(MCP `install` 결과에는 `nextStep`). 화면의 설치·시작·중지 실패는 경어와 코드(`app/command_failed`, `daemon/start_failed`, `daemon/stop_failed`, `daemon/run_failed`)이고 Debug는 `last-error.json`에만 둡니다
- Hooks (Claude/Codex): SessionStart, UserPromptSubmit, SubagentStart — speak 규약 context. PermissionRequest · Stop — 고정 문구 알림(아래). SessionEnd — 세션 상태 정리. Claude 전용 StopFailure · Notification · Elicitation · PermissionDenied · TeammateIdle · TaskCompleted — 고정 문구 알림. Claude·Codex PreCompact · PostCompact — 자동 압축만(시작 고정 문구, 끝 완료음). 사용자 프롬프트를 받은 적 없는 세션(부모 기록을 압축한 채 시작하는 Codex 서브에이전트)은 말하지 않고, 같은 세션은 2분 쿨다운. Codex 전용 Interrupt — 그 세션 브리핑 끊기. 설계는 `docs/superpowers/specs/2026-10-04-hook-notices-design.md`. Codex는 지금 `hooks.json` 인덱스의 `trusted_hash`가 맞을 때만 신뢰로 보고, 없거나 다르면 `/hooks` 검토를 안내합니다(`hooks.codex.untrusted`). `enabled = false`·`[features] hooks = false`·읽기 실패는 각각 `disabled`·`feature_disabled`·`config_unreadable`이며 미신뢰로 부르지 않습니다
- Grok 훅(`~/.grok/hooks/vox.json`, `--source grok`): SessionStart·UserPromptSubmit·Stop·StopFailure·Notification·PermissionDenied·PreCompact·PostCompact·StopCancelled·SessionEnd. 부작용만 합니다. UserPromptSubmit은 그 세션의 지난 도우미 브리핑을 끊고 stdout은 `{}`입니다. Grok은 허용 훅의 출력을 버리므로 브리핑 계약은 스킬과 MCP에 둡니다. StopCancelled는 `user_interrupt`일 때만 브리핑을 끊습니다. `permission_prompt`는 알림이 아닙니다. PermissionRequest·SubagentStart·Elicitation·TeammateIdle·TaskCompleted·Interrupt는 설치하지 않습니다. `GROK_HOOK_EVENT`가 있으면 `--source claude`는 알림·끊기 없이 `{}`만 돌려 같은 이벤트가 두 번 나가지 않게 합니다. 집 밖 폴더는 `/hooks-trust` 전까지 훅이 돌지 않고, 훅 파일이 있을 때만 `hooks.grok.folder_untrusted`를 냅니다
- 훅 알림(에이전트가 말할 수 없는 순간): Claude 권한 요청(`permission_mode`가 auto·bypassPermissions·dontAsk면 PermissionRequest는 분류기 판정 전이라 말하지 않고, auto에서 실제로 뜬 대화상자는 Notification `permission_prompt`로 알림). Codex PermissionRequest는 자동 심사 및 다른 훅의 결정 전이라 실제 사용자 승인 대기를 확인할 수 없어 말하지 않습니다. API 오류로 중단(StopFailure), 입력 대기(Notification idle_prompt·agent_needs_input / Elicitation), 백그라운드 세션 완료·실패(Notification agent_completed), 자동 모드 거부(PermissionDenied), 에이전트가 말하지 않은 `longTurnSeconds`(기본 60) 이상 턴의 완료. 팀 이벤트(TeammateIdle·TaskCompleted)는 `teamNotices`를 켠 경우만. 잦은 유형은 쿨다운(2~5분). LLM 생성 없는 고정 문구(`lane=work`)이며 `mute`와 그 세션의 `vox session off`로만 꺼집니다. 알림 앞에 효과음(주의·실패·완료)이 붙고 `earcons: false`로 끌 수 있습니다
- 화면 대체 출력: 데몬 소켓이 응답하지 않으면 `systemMessage`로 `vox restart`를 안내합니다(Claude·Codex는 SessionStart·UserPromptSubmit, Grok은 SessionStart만, 세션당 10분). 음소거·전송 실패로 소리가 안 나는 훅 알림은 Claude `terminalSequence` 데스크톱 알림(OSC 777/9)
- 브리핑 리마인더(옵트인 `briefingReminder`): 말없이 `longTurnSeconds` 넘은 턴의 Stop을 한 번 되돌려 speak를 요청(Claude·Grok Stop `additionalContext`, Codex `decision: block`, `stop_hook_active`면 기존 완료 알림). quiet·night·음소거 제외. 기본 꺼짐
- 권한 중계(옵트인 `permissionRelay`): `vox mcp`가 Claude Code 채널 능력(`claude/channel`·`claude/channel/permission`)을 선언하고, 사용자가 `--dangerously-load-development-channels server:vox`로 고른 세션의 승인 요청을 `~/Library/Application Support/vox/permissions/`에 남깁니다. `vox allow|deny [id]` 판정을 같은 MCP 프로세스가 `notifications/claude/channel/permission`으로 돌려줍니다. 채널 이벤트(세션에 텍스트 주입)는 보내지 않습니다
- 멀티 세션: 다른 프로젝트 세션이 30분 안에 활성이면 speak 앞에 `"<프로젝트>. "`를 붙입니다(`sessionLabel`, 기본 켜짐)
- 발음 사전: 설정 `pronunciations`(단어 → 읽을 표기)를 데몬이 합성 직전에 단어 단위·대소문자 무시로 적용합니다. 사용자 항목이 없으면 `vox`·`Codex`·`Grok`·`MCP`를 `복스`·`코덱스`·`그록`·`엠씨피`로 읽습니다. 같은 단어의 사용자 표기(단어 그대로 포함)가 이기고 파일은 바꾸지 않습니다
- 대기열 정리: 45초 넘게 기다린 발화는 재생 차례에 버립니다(결정 대기·다시 듣기 제외). 그때 버린 발화에 도우미 레인이 있으면 완료 효과음을 한 번 냅니다. 작업 레인은 조용합니다. 대기 중인 서브에이전트 완료가 겹치면 "서브에이전트 작업 N개가 끝났습니다." 한 줄로 합칩니다
- 방해금지 연동(옵트인, `vox ui` 기본 탭): macOS 방해금지가 켜지면 유효 모드를 최소 quiet로 올립니다(저장된 모드는 그대로, night은 유지). `vox doctor`의 `dnd.readable`로 판독 여부 확인. `doctor`는 호스트별 훅 이벤트 누락도 `hooks.<host>.missing`으로 알려 줍니다
- 마이크 사용 연동(옵트인, `vox ui` 기본 탭): 다른 앱이 마이크 입력을 쓰는 동안(CoreAudio 프로세스 `IsRunningInput`, macOS 14.2+) 유효 모드를 최소 quiet로 올립니다. 오디오를 녹음·분석하지 않습니다. `doctor`의 `mic.readable`·`mic.unreadable`로 판독 여부 확인
- 영어 듣기 모드(옵트인, `vox ui` 영어 탭, 빠르기 0.7–2.0·기본 0.9): 에이전트를 쓰며 영어 듣기에 익숙해지기 위한 모드. Claude·Codex 시작 계열 훅 지침에 쉬운 영어 브리핑을 요청하고, 고정 알림·서브에이전트 합치기·설치 완료 문구를 영어로 냅니다. 데몬은 모든 발화를 `englishSpeed`로 재생하고 발음 사전을 건너뜁니다. Grok은 훅 지침을 받지 않아 영어 입력 시에만 영어 브리핑. 영어 입력(STT)은 외부 앱 몫
- 세션별 음소거(`vox session off|on`): CLI가 대기 요청(5분 만료)을 쓰고, 다음 UserPromptSubmit 훅(모든 호스트)이 자기 session id를 `~/Library/Application Support/vox/session-mutes.json`에 넣거나 뺍니다(최대 64). 그 세션의 speak(결정 대기 포함)·훅 알림은 `ModePolicy::admit_request`에서 버립니다. `session` 없는 speak는 영향 없음. Claude·Codex만 확인 `systemMessage`, Grok은 `{}` 유지
- 진단·지연: `doctor`는 소켓에 실제 연결해 `socket.unreachable`을 알리고, pid는 실행 파일 이름(`proc_pidpath`)이 자신과 같을 때만 실행 중으로 봅니다(재부팅 뒤 pid 재사용). 데몬은 발화마다 대기·첫 문장 합성·첫 소리 ms를 `~/Library/Caches/vox/latency.jsonl`(400줄 넘으면 200줄로)에 남기고 `status`가 p50/p95를 보여 줍니다
- 표현·어조 설정: `emotion`(10종)과 `tone`(≤ 200자 자연어 전달 지시), `speed`(모델 `speed` 인자), `nightWhisper`(night 모드 속삭임 지시)가 합쳐져 Qwen3-TTS `instruct`로 전달됩니다
- Skills (모든 호스트): `vox-install` · `vox-speak`
- Grok: `~/.grok/config.toml` (`[mcp_servers.vox]`, `# BEGIN vox-mcp` / `# END vox-mcp`) + `~/.grok/hooks/vox.json` 부작용 훅 + 스킬. 턴 브리핑 문단은 훅이 넣지 않습니다. 도구 이름 `vox__speak` · `vox__install`
- Gemini CLI(옵트인 `vox install --gemini`, 이후 플래그 없는 repair·uninstall에 포함): `~/.gemini/settings.json`에 `mcpServers.vox` + 훅. 네이티브 이름 매핑 BeforeAgent→UserPromptSubmit, AfterAgent→Stop, Notification(ToolPermission)→PermissionRequest, PreCompress→PreCompact(`HookEventName::native_name`). 훅 timeout은 밀리초(5000). 스킬은 따로 두지 않습니다(Gemini가 `~/.agents/skills` 별칭을 읽음). 도구 이름 `mcp_vox_speak` · `mcp_vox_install`
- 제어: `vox ui`(설정) · `vox session` · `vox doctor` · `vox start` · `vox stop` · `vox restart`
- 턴 브리핑 계약: 사용자에게 보이는 턴마다 바뀐 점 + 다음 행동 한 줄 (`lane=companion`). 도우미 목소리는 세션마다 순환하고, 같은 `session`은 같은 목소리를 유지합니다. 설정 `companionVoice`(Qwen3-TTS 화자 또는 `F1`–`M5`)가 있으면 순환 없이 그 목소리로 고정합니다(훅 지침·알림·MCP 모두). 코드를 개발·분석한 턴의 다음 행동은 사용자가 직접 확인할 핵심(동작 변경·삭제·보안/데이터 경로·에이전트의 가정·확인/되돌리기 방법)으로 삼아 코드 오너십을 지키고 인지 부채를 줄입니다(서브에이전트·사소한 변경 제외). 새 사실도 다음 행동도 없을 때만 침묵. Claude·Codex 시작 계열 훅 context는 유효 모드 지침(focus·quiet·night·muted, quiet는 `(mic)`·`(dnd)`·`(dnd, mic)`)을 덧붙입니다. Grok은 그 문단을 훅으로 받지 않습니다

**제외**

- STT / Whisper / 마이크 녹음 (사용 중 여부 판독만 예외)
- vox 자체 텍스트 생성(LLM 호출)이나 외부 판단 모델(`decide` 등)에 의한 요약·브리핑·침묵 판단·추천
- 추론 워커 밖의 Python / Node / ONNX Runtime / Supertonic 3(워커 안 Python 의존성만 허용) / Candle·`qwen_tts` / WSOLA / FastAPI / Prometheus / DLQ
- HTML comment speech envelope / Stop·SubagentStop speech extraction
- PreToolUse / PostToolUse
- `vox init [--repair]`: uv 확인 → 디스크 여유(약 5GB) → `uv python install 3.12`·venv → `uv pip` 해시 고정 설치 → 워커·잠금·`runtime.json` 기록 → 모델 다운로드(이어받기) → `ready` 핸드셰이크. 멱등이며 오류 코드는 `runtime/uv_missing`·`runtime/disk_space`·`runtime/install_failed`·`runtime/model_download_failed`·`runtime/handshake_failed`입니다. 일반 `vox init`도 어긋난 부분을 고치고 항상 핸드셰이크하며, `--repair`는 핸드셰이크가 실패하면 venv를 다시 만들고 모델을 강제로 다시 받습니다(`--force`). 성공하면 LaunchAgent가 있을 때 데몬을 다시 시작하고 파킹 오류를 지웁니다. `vox install`은 모델을 받지 않고 호스트 배선만 하며, 설치는 항상 멱등 수리라 `vox install --repair`는 호환용 플래그입니다(MCP `install`의 `repair`도 같음). 데몬은 시작할 때 `worker.py`만 내장본과 다르면 스스로 다시 씁니다(네트워크 없음). 런타임이 없으면 데몬은 `runtime/not_initialized`로 파킹하고(`vox install`은 이 데몬을 다시 등록하지 않음) 훅은 `vox restart` 대신 “먼저 `vox init`을 실행해 주세요.”를 `systemMessage`로 냅니다. `doctor`는 `runtime.uv`·`runtime.venv`·`runtime.lock`·`runtime.model`·`runtime.worker`를 보고, 내장 잠금 해시가 매니페스트와 다르면(업그레이드 뒤) `vox init --repair`를 안내합니다. 옛 Candle 모델 디렉터리(`~/.vox/models/qwen3-tts-1.7b-customvoice`)가 남아 있으면 `[안내] runtime.legacy_model`로 경로·크기와 지워도 된다는 안내만 하고 자동으로 지우지 않습니다. `vox status`에는 “음성 런타임” 줄이 있고, `status --line`은 데몬 무응답·런타임 미준비면 `vox init 필요`를 냅니다
- `vox speak` CLI와 메뉴바 앱. 실행 파일은 Homebrew 설치면 `/opt/homebrew/bin/vox`(복사하지 않음), 소스 빌드면 `~/.local/bin/vox` 복사본입니다. 설정은 `~/.vox/config.json`, 런타임은 `~/.vox/runtime/`(`venv/`·`worker.py`·`requirements.lock`·`runtime.json`), 모델은 `~/.vox/models/qwen3-tts-mlx/`(소켓·세션 상태·매니페스트·권한 중계는 `~/Library/Application Support/vox/`, pid·에러·지연·워커 로그는 `~/Library/Caches/vox/`, 워커 stderr는 `worker.log`로 64KB를 넘으면 앞을 버립니다)

## Speech 흐름 (MCP)

```text
호스트가 /opt/homebrew/bin/vox(소스 빌드는 ~/.local/bin/vox) 절대 경로로 spawn
  → vox mcp
      → tools/call speak { text, voice?, emotion?, tone?, speed?, volume?, priority?, lane?, session?, intent? }
      → 검증 후 UDS enqueue 및 대기열 결과 (ModePolicy: mute / companionEnabled / subagent / ceiling)
      → tools/call status { session? }  (묵음·런타임·소켓 진단)
      → tools/call replay { session, count? }  (같은 세션의 재생 기록)
      → tools/call install { hosts, repair? }  (명시한 호스트 복구·배선)
  → vox daemon이 MlxBackend로 Python 워커(mlx-audio, Qwen3-TTS 1.7B CustomVoice)에 문장 단위 요청을 보내고 스트리밍 청크를 재생

Claude / Codex start hooks
  → …/vox hook --source claude|codex
      → SessionStart / UserPromptSubmit / SubagentStart
          추가 context: 턴 브리핑(what changed, next action; 코드 작업 후엔 ownership 확인) + Silence only + lane/emotion/tone + 역할 보이스
  → PermissionRequest / Stop(+ Claude 전용 알림 이벤트) 훅은 데몬에 고정 문구 알림만 직접 보냄 (Stop에서 문장 추출은 하지 않음)
  → SessionEnd 는 세션 상태만 지움
  → SubagentStop 은 설치하지 않음

Grok
  → ~/.grok/hooks/vox.json (--source grok): 지난 브리핑 끊기, 고정 알림, SessionStart 데몬 다운 systemMessage
  → 허용 훅 stdout은 버려지므로 턴 브리핑 문단은 넣지 않음 → 스킬 + MCP 도구 설명이 계약
  → /mcps 로 도구 갱신
  → 집 밖 폴더는 /hooks-trust
```

에이전트는 사용자에게 보이는 턴이 끝나면 MCP tool `speak`를 **한 번** 호출합니다 (한 턴에 0–1회).\
두 문장, 사용자 언어: 무엇이 바뀌었는지, 다음에 할 행동 하나(또는 기다림). 문장은 에이전트가 씁니다.\
새 사실도 다음 행동도 없으면 도구를 생략합니다 (Silence only).\
Claude Code: `mcp__vox__speak` / `mcp__vox__install`.\
Grok: `vox__speak` / `vox__install` (`search_tool` / `use_tool`).\
Codex: 서버 `vox`의 `speak` / `install`.\
Gemini CLI: `mcp_vox_speak` / `mcp_vox_install`.\
기본 lane은 `companion`, speed ~0.93, volume ~0.85. `voice`는 Qwen3-TTS 화자(`sohee`, `ryan`, `aiden`, `serena`, `vivian`, `eric`, `dylan`, `ono_anna`, `uncle_fu`) 또는 레거시 별칭 `F1`–`M5`를 받으며, 도우미 목소리는 세션마다 순환하고 `session`이 같으면 그 목소리를 유지합니다. `emotion`(10종: `neutral`, `warm`, `focused`, `concerned`, `relieved`, `tired`, `excited`, `calm`, `urgent`, `curious`)과 `tone`(도우미 레인 전용, 최대 200자 자연어 어조 지시), `speed`(모델 `speed` 인자로 전달, Rust 쪽 시간 늘이기 없음), `nightWhisper`가 결합되어 Qwen3-TTS `instruct`, 문장 사이 쉼, 미세 볼륨 조절로 반영됩니다. 재생은 문장마다 워커 요청 하나를 보내 스트리밍 청크가 오는 대로 재생합니다.\
서브에이전트는 사용자에게 브리핑하지 않지만, 작업이 끝나면 한 번 `priority: "subagent"`, `lane: "work"`, 사실 한 줄로 말합니다 (focus/quiet/night에서 subagent 억제).\
본문에 speech JSON·HTML 주석을 넣지 마세요. `vox ui`에서 도우미 음성을 끄면 companion lane은 재생되지 않습니다.

설치·복구:

```bash
cargo build --release
./target/release/vox init               # 런타임+모델 (필요 시 --repair)
./target/release/vox install --repair   # 호스트 배선. 또는 --claude / --codex / --grok / --gemini
```

MCP가 이미 되면 `install` 도구로 repair 가능합니다. Hook·MCP command는 HostInstaller가 `executable_url_for`가 고른 절대 경로로 merge합니다.

전송 실패·합성 실패는 `~/Library/Caches/vox/last-error.json`에 기록되며 `vox doctor`에 표시됩니다. 에이전트 완료는 막지 않습니다.

## 구현 규칙

1. 동작 변경 전 실패 테스트 먼저 (TDD).
2. Python은 추론 워커(`worker.py`) 하나로만 쓰고 훅·MCP·래퍼에 늘리지 않습니다. shell 런타임 래퍼, Rust 쪽 ONNX Runtime(`ort`) / Supertonic 3, Candle·`qwen_tts`·WSOLA를 다시 넣지 않습니다(Supertonic은 워커의 Python 의존성으로만).
3. 사용자 노출 문자열은 경어체를 유지합니다.
4. 완료 주장은 `cargo test --workspace`, `cargo clippy --workspace --all-targets`와 release 빌드 성공 이후에만.
