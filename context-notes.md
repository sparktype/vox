# 컨텍스트 노트

## 2026-09-30 코드 오너십 노티
- 목적은 인지 부채 최소화. 사용자가 코드 오너십(이해·통제)을 잃지 않게 한다.
- 전달 채널은 기존 음성 브리핑 통합으로 결정. 새 도구·새 speak 호출 없음, 턴당 0–1회 유지.
- "다음 행동" 자리에 직접 확인할 핵심(동작 변경·삭제·보안/데이터 경로, 에이전트의 가정, 확인/되돌리기 방법)을 넣는다. 문장은 에이전트가 쓴다.
- 서브에이전트는 적용 제외. 사소한 변경은 기존 규칙대로.
- 한계: 문구 계약이라 에이전트 준수를 코드로 강제할 수 없다.
- UserPromptSubmit 컨텍스트는 400자 미만 테스트가 있어 문구를 짧게 유지한다.

## 2026-10-01 CI 소켓 테스트 실패
- 직접 원인: 모든 소켓에 걸린 SO_RCVTIMEO 150ms. 클라이언트가 ACK를 그 안에 못 받으면 `read`가 EAGAIN(35)으로 실패하고 재시도하며, 서버가 이미 처리했다면 같은 발화가 중복될 수 있다.
- 로컬에서 서버 ACK를 400ms 늦추는 테스트로 CI와 같은 `systemCall("read", 35)`를 재현했다.
- 수정: 클라이언트만 ACK 읽기 직전에 타임아웃을 2초로 늘린다. connect·write는 150ms 유지.
- CI(Swift 6.1.2, 적은 코어)에서만 실패한 이유는 미확정. CI 통과 여부로 확인한다.
- 정정: 1차 수정(ACK 2초)만으로는 CI가 실패했고 오히려 더 오래 막혔다. 존재하지 않는 소켓 연결 테스트가 4초 걸린 것은 클라이언트 Task.detached가 협력 스레드 풀 고갈로 시작하지 못했다는 뜻이다. 150ms는 원인이 아니라 증상.
- 2차 수정: 클라이언트의 블로킹 syscall을 서버 accept처럼 DispatchQueue.global로 옮겨 협력 풀을 붙잡지 않게 한다.

## 2026-10-07 categoryVoices 연결
- 역할 목소리는 재생 경로가 아니라 훅이 에이전트에게 안내하는 문구(SubagentStart·시작 훅의 "role voice")에만 쓰인다. 실제 재생 목소리는 에이전트가 speak에 넘기는 `voice`다. 그래서 연결 지점은 `voice_catalog.rs`의 context 생성 하나이고 MCP·데몬은 건드리지 않았다.
- `context` 시그니처를 바꾸면 기존 호출과 테스트가 줄줄이 깨져서, 새 `context_with_voices`를 만들고 `context`는 빈 맵으로 위임하게 했다.
- 덮어쓰는 것은 voice와 name뿐이고 baseline_speed는 역할 값을 유지한다(속도는 voiceSpeeds의 몫이며 아직 연결하지 않았다).
- 허용 목록(F1–M5)에 없는 값, 알 수 없는 역할 키는 조용히 무시한다(fail-open, 기존 동작).
- 도우미(companion) 세션 목소리 로테이션은 건드리지 않는다. `default` 키로 미등록 에이전트의 목소리는 바꿀 수 있다.
- 플러그인 스킬(sparktype/claude-plugins)은 아직 "효과 없음"으로 적혀 있다. 이 변경이 릴리스되기 전에는 그 설명이 현재 배포본에 맞다.

## 2026-10-07 의존성 업그레이드
- 직접 의존성 중 뒤처진 것은 libc(패치)와 sha2(0.10→0.11)뿐이었다. 나머지와 ort(rc.13이 최신 프리릴리스)는 이미 최신이었다.
- sha2 0.11은 0.x 호환 깨짐 가능성에 비해 얻는 기능이 없고 설치 기록·모델 무결성 검증 경로(54곳)라 보류했다. 필요해지면 별도 작업으로 한다.
- ort는 Cargo.toml이 rc.7로 적혀 있었으나 프리릴리스 캐럿 범위 덕에 잠금은 이미 rc.13이었다. 요구 버전만 rc.13으로 올려 실제와 맞췄다(동작 변화 없음).
- cargo-audit를 새로 설치했다(~/.cargo/bin). 이후 업그레이드 때 `cargo audit`를 같이 돌린다.

## 2026-10-14 TTS 모델 재검토 → Supertonic 3 유지
- 후보 실측(M1 Max): Chatterbox Multilingual ONNX RTF 2.3~3.7·4.4GB, MOSS-TTS-Nano RTF 0.28(청취 결과 어울리지 않음), MOSS-TTS-Local v1.5 MLX 복제 RTF 1.25~2.62·12.5GB·감정 지시 시 생성 폭주. 8B·Seamless(비상업)는 문서 검토로 탈락.
- HF Open TTS Leaderboard 한국어(CV3-Eval)에서 Supertonic 3가 WER 3.6·RTFx 56.7로 1위. 약점은 스트리밍이 없어 첫 소리까지 지연(CPU p50 1.55초).
- 그래서 모델 교체 대신 (1) 문장 단위 선재생, (2) Supertonic 안의 감정 표현으로 간다.

## 2026-10-14 문장 단위 선재생 + 감정 표현
- 기존 `split_text(text, 120)`는 120자까지 문장을 한 청크로 묶어 두 문장 브리핑이 청크 하나였다. 선재생하려면 문장마다 청크를 나눠야 한다.
- 합성과 재생을 겹치기 위해 데몬이 재생 스레드를 두고 채널로 문장 PCM을 받는다. `AudioPlaying::play`는 재생이 끝날 때까지 막히므로, 같은 스레드에서 합성·재생하면 겹치지 않는다.
- 문장 사이 쉼은 엔진이 아니라 데몬이 두 번째 문장부터 앞에 무음을 붙인다(감정별 길이를 core가 결정). 기존 고정 0.3초는 neutral 값으로 유지.
- 표현 태그 청취 실험: `<laugh>`는 또렷, `<sigh>`·`<breath>`는 거의 들리지 않음(음성 길이만 0.3~0.5초 늘어남). 사용자는 세 가지 모두 쓰기로 선택.
- 태그 매핑(가정): relieved→`<laugh>`, warm→`<breath>`, tired→`<sigh>`. concerned에 한숨은 짜증처럼 들릴 수 있어 태그 없음. 표 하나라 바꾸기 쉽다.
- 태그는 core가 텍스트 맨 앞에 붙인다(Supertonic 전용 문법이 core에 들어가는 대가로 TtsBackend 시그니처 변경을 피함). 에이전트가 태그를 직접 넣지 못하게 사용자 텍스트의 `<` `>`는 지운다.
- 동작 변화: 중간 문장 합성이 실패하면 앞 문장은 이미 재생된 상태로 오류를 기록한다(기존에는 아무것도 재생하지 않음).

## 2026-10-14 Supertonic 3 모델 미러
- Supertone Voice Builder 사이트(supertonic.supertone.ai)가 404. 본 사이트·GitHub·HF `Supertone/supertonic-3`(고정 리비전 3cadd1ee)은 살아 있다.
- 원본 소실에 대비해 `codeguru76/supertonic-3`(공개, 커밋 f26b6b0ac3583e5fc3706cb21d70c3c6cfc3f316)에 원본 리비전을 그대로 미러하고 출처를 밝히는 `MIRROR.md`만 추가했다. 매니페스트 자산 16개의 크기·sha256 일치 확인.
- OpenRAIL-M 4항: 재배포 허용. 라이선스 사본 제공, 출처 표시 유지, Attachment A 사용 제한 전달이 조건. 파일을 수정하지 않았으므로 4.c(수정 표시)는 해당 없음.
- 결정: debrief는 계속 원본에서 받는다. 원본이 사라지면 `ModelManifest::supertonic3`의 base URL을 미러로 바꾼다. sha256은 같고 revision만 미러 커밋으로 바뀐다.

## 2026-10-14 감정 표현 청취 튜닝 (v0.2.2)
- v0.2.1 값(속도 계수 0.92~1.02, 쉼 0.2~0.5초)은 실제 데몬 청취에서 "차이가 안 느껴짐".
- 속도·쉼을 두 단계 키운 샘플(속도 0.78~1.18, 쉼 0.1~1.1초) 뒤, 사용자가 "속도는 모델 기본 속도로" 결정. Supertonic 공식 기본 속도는 1.05(`helper.py`).
- 최종: 감정이 속도를 바꾸지 않는다(에이전트가 보낸 speed 그대로). 쉼 focused 0.1 / neutral 0.3 / relieved 0.55 / warm 0.7 / concerned 0.8 / tired 1.1초, 볼륨 tired ×0.75·concerned ×1.05, 태그는 그대로.
- 훅이 안내하는 기본 speed(~0.93~1.10)는 바꾸지 않았다(사용자가 그 선택지를 고르지 않음).

## 2026-10-18 에이전트 사용성 기능 5개
- 사용자가 질문 없이 바로 진행을 선택했다. 각 기능의 세부는 에이전트 판단이며 아래에 근거를 남긴다.
- 1번: 데몬은 지금까지 요청의 세션을 몰랐다. MCP speak의 `session`을 SpeechRequest·소켓 프레임(`session`)에 실어 데몬까지 보낸다. 끊는 대상은 같은 세션 + companion lane + 결정 대기 아님. 훅 알림(work lane)과 다른 세션, 결정 대기는 남긴다. session 없이 온 speak는 끊을 수 없다(호스트 context가 session을 안내하므로 대부분 실린다).
- 1번: UserPromptSubmit마다 데몬 소켓에 제어 프레임 하나를 보낸다. 데몬이 꺼져 있으면 끊을 것도 없으므로 전송 실패는 last-error에 기록하지 않는다(알림 실패 기록을 덮지 않게).
- 2번: 별도 lexicon 파일 대신 데몬이 발화마다 이미 읽는 `config.json`에 `pronunciations` 맵을 둔다(새 로더·경로 없이 재시작 없이 반영). 기본값은 비어 있다 — 어떤 용어를 어떻게 읽을지는 사용자 취향이라 내장 사전을 넣지 않았다.
- 2번: 매칭은 ASCII 영숫자 경계 + ASCII 대소문자 무시, 긴 키 우선. 한국어 조사가 바로 붙어도("MCP를") 경계로 본다. 치환은 EmotionProsody 앞에서 하므로 사전 값의 `<` `>`도 지워져 태그 주입이 안 된다. replay 기록은 원문을 유지하고 재생 때 다시 적용된다.
- 3번: 들어온 시각은 SpeechRequest가 아니라 대기열 내부(`Pending`)에 둔다 — 프레임·리터럴 12곳을 건드리지 않는다. 최대 대기 45초는 상수(테스트만 `with_max_wait`). 두 문장 브리핑 재생이 5~8초라 앞에 5~6개가 밀린 수준이다. 결정 대기와 replay는 사용자가 꼭 들어야 하므로 만료하지 않는다. 버릴 때 last-error에 기록하지 않는다(정상 동작).
- 3번: 서브에이전트 합치기는 "아직 재생 시작 전" 서브에이전트 항목이 있을 때만. 합쳐지면 각 사실 문장은 잃고 개수만 남긴다(첫 항목의 목소리·세션 유지). main이 오면 기존대로 대기 중 서브에이전트를 버린다.
- 3번 TDD 순서: 대기열 구현을 먼저 하고 테스트를 뒤에 붙였다(기존 테스트 1건이 바뀐 동작으로 깨져 그 테스트를 합치기 검증으로 바꿈).
- 4번: 신호는 CoreAudio `kAudioHardwarePropertyProcessObjectList`('prs#') + 프로세스별 `kAudioProcessPropertyIsRunningInput`('piri'). 기본 입력 장치의 `DeviceIsRunningSomewhere`는 헤드셋처럼 입출력이 같은 장치면 debrief 자신의 재생·음악 재생에도 켜져 오탐이라 버렸다. 새 의존성 없이 CoreAudio FFI(이미 cpal이 링크) 30줄. 마이크 권한(TCC)이 필요 없고 녹음하지 않는다.
- 4번: macOS 14.2 미만이면 읽기 실패 → 꺼진 것처럼 동작, doctor가 `mic.unreadable`. 이 Mac(27.2)에서 `Some(false)` 판독 확인. 실제 통화 중 `true`가 되는지는 에이전트가 확인하지 못함(마이크를 켜려면 권한이 필요).
- 4번: 방해금지와 같은 규칙(night 유지, 저장 모드 불변). 훅 모드 지침의 `(dnd)` 표시는 마이크로 올라가도 그대로 붙는다(문구만 부정확, 동작 영향 없음).
- 5번: 호스트는 Gemini CLI로 정했다. 공식 문서로 컨텍스트 주입(SessionStart·BeforeAgent `hookSpecificOutput.additionalContext`)과 MCP(`settings.json` `mcpServers`)를 확인했다. Cursor는 프롬프트 훅의 컨텍스트 주입을 공식 문서로 확인하지 못해 보류.
- 5번: Gemini는 옵트인. 플래그 없는 `install`은 manifest에 Gemini 훅이 있을 때만 Gemini를 포함하고(repair가 계속 고치도록), 플래그 없는 `uninstall`은 항상 포함한다(바이너리를 지운 뒤 낡은 훅이 남지 않게). MCP `install` 도구 기본값에는 넣지 않았다.
- 5번: `trust: true`는 넣지 않았다(Gemini 도구 확인을 모두 건너뛰게 되어 install 도구까지 무확인 실행). 사용자가 Gemini에서 항상 허용을 고르면 된다.
- 5번: doctor는 Gemini 훅 누락(`hooks.gemini.*`)과 설정 JSON 손상(`host.gemini.invalid_json`)만 보고하고, MCP 상태 목록(`statuses`)에는 넣지 않았다 — 옵트인 전 `~/.gemini/settings.json`이 있으면 `mcp.gemini.missing` 경고가 늘 뜨기 때문.
- 사고(5번 검증 중): 임시 HOME으로 `debrief install --gemini`를 실행했더니 실제 사용자 세션 `gui/501/com.debrief.tts` 라벨이 임시 바이너리로 올라갔다. 바로 bootout해 되돌렸다(테스트 전에도 데몬은 꺼져 있었음). 앞으로 install 스모크 테스트는 임시 HOME이어도 launchctl을 건드리므로 실행하지 않는다.

## 2026-10-27 에이전트 연동 강화 6개
- 사용자가 조사 추천 6개를 "모두 추가"로 승인. 세부는 에이전트 판단이며 근거를 아래에 남긴다.
- 근거 문서: Claude Code hooks(code.claude.com/docs/en/hooks), channels-reference, Codex hooks(learn.chatgpt.com/docs/hooks). 2026-10-27 조회.
- Codex 이벤트 12종 중 PreCompact·PostCompact(`trigger` manual|auto)·Interrupt(`turn_id`, 메인 스레드만)를 추가한다. SubagentStop은 기존 결정대로 설치하지 않는다.
- 3번은 옵트인(기본 꺼짐). 의도적 침묵(Silence only)도 한 번 되돌려지므로 비용(모델 1회)과 마찰이 있다. 임계값은 새 설정 없이 `longTurnSeconds`를 재사용해 "긴 턴 완료 알림"을 대체하는 위치에 둔다. 되돌린 뒤에도 말하지 않으면 기존 완료 알림으로 떨어진다. mute·quiet·night에서는 되돌리지 않는다(지침이 침묵을 허용).
- Claude Stop은 `decision: block` 대신 `hookSpecificOutput.additionalContext`를 쓴다(문서: 오류 알림 없이 "Stop hook feedback"으로 표시, 같은 루프 보호). Codex Stop은 additionalContext 미지원이라 `decision: block` + `reason`.
- 4번 terminalSequence는 Claude 전용. Ghostty·Warp는 OSC 777, 그 밖은 OSC 9(`TERM_PROGRAM`으로 고름).
- 1번 작업 중 발견한 버그: 클라이언트가 데몬 accept 전에 닫히면 `setsockopt(SO_NOSIGPIPE)`가 EINVAL(22)을 내고 `SystemCall`로 분류돼 회복 불가 → 데몬 accept 루프 종료. 훅이 타임아웃으로 죽는 경우에도 날 수 있었다. 소켓 설정을 클라이언트별 실패(InvalidFrame)로 옮겨 고쳤다(4859392).
- 1번 프로브(`UnixSocketClient::is_reachable`)는 연결 후 쓰기만 닫고 NAK/EOF를 최대 300ms 기다린다. 바로 닫으면 위 버그가 있는 구버전 데몬(≤0.3.2)을 멈추게 하므로 이 방식을 쓴다. UserPromptSubmit은 이미 보내는 SkipSession 제어의 성공 여부를 그대로 쓴다(`SystemCall` 오류만 끊김으로 본다, `Rejected`는 구버전 데몬이 살아 있다는 뜻).
- 1번 경고는 세션당 10분 쿨다운(`daemon_unreachable` 알림 키 재사용), 음소거면 내지 않는다(침묵이 의도). Gemini는 `systemMessage` 지원을 확인하지 않아 제외.
- 3번 판정: "말했다"는 MCP speak가 `session` 인자와 함께 와서 `mark_spoken`된 경우뿐이다. 에이전트가 session 없이 말하면 말했는데도 한 번 되돌려진다(훅 context가 session을 안내하므로 드묾). 되돌릴 때는 턴을 닫지 않아 다음 Stop(`stop_hook_active=true`)이 같은 턴으로 다시 판정한다.
- 5번 설계: 기존 `debrief mcp`가 옵트인 `permissionRelay`일 때만 `experimental.claude/channel` + `claude/channel/permission`을 선언한다. 호스트는 사용자가 `claude --dangerously-load-development-channels server:debrief`(research preview, 허용 목록 밖)로 고른 세션에서만 요청을 보낸다. 채널 이벤트(`notifications/claude/channel`)는 보내지 않는다 — 원격 입력을 세션에 넣는 경로가 생기지 않게 승인 중계만 쓴다.
- 5번 전달: 요청을 `Application Support/debrief/permissions/<id>.json`(디렉터리 0700, 파일 0600)에 남기고, CLI가 `<id>.verdict`를 쓰면 그 MCP 프로세스의 300ms 폴링 스레드가 stdout에 `notifications/claude/channel/permission`을 쓴다. 소켓을 하나 더 두는 대신 파일을 썼다(같은 사용자 권한이 곧 인증). 캐시 정리 사고 때문에 Caches가 아니라 데이터 디렉터리에 둔다. 요청 id는 `[a-km-z]{5}`만 받아 경로 조작을 막는다.
- 5번 안전장치: id 없이 `debrief allow`하면 도구·설명·입력 미리보기를 보여 주고 y를 한 번 더 받는다. 대기 요청이 여럿이면 id를 요구한다. 터미널에서 먼저 답해도 호스트가 알려 주지 않으므로 10분 지난 요청은 버린다(그 사이 낡은 id에 판정하면 호스트가 조용히 무시).
- 5번 음성: 훅 PermissionRequest의 "권한 승인을 기다리고 있습니다."를 그대로 쓰고 중계는 따로 말하지 않는다(같은 순간 두 번 말하지 않게).
- 5번 `write_frame`을 한 번의 `write_all`로 바꿨다. 판정 스레드와 응답이 같은 stdout을 쓰므로 Content-Length 헤더와 본문 사이에 끼어들지 않게 하기 위함.
- 검증: 임시 DEBRIEF_HOME에서 `debrief mcp`에 initialize + permission_request를 넣고 `debrief deny <id>` → stdout에 판정 알림, 대기 파일 삭제 확인. 실제 Claude Code 채널 세션에서는 확인하지 않았다.

## 2026-12-09 MLX 워커 도입 결정
- 근거 실측(같은 머신, 96자 첫 문장): Candle F16 RTF 1.4~1.6, 첫 청크 9.5초(39자 분할)~25초(96자). mlx-audio 8bit RTF 0.36, 스트리밍 첫 청크 0.74~0.76초. 8bit 양자화·speed 1.0 대 0.93 등 비교 한계가 있고 각 1~2회 측정이다.
- 사용자 결정: Python 금지 원칙을 깨고 mlx-audio 사용. 설치는 Homebrew 바이너리만, `vox init`이 uv로 런타임 + 모델까지.
- 첫 청크 분할(`split_sentences_fast_start`, 40자)은 Candle 경로에서만 유효한 완화책이다. 워커로 가면 스트리밍이 대신하지만 폴백 가능성 때문에 남겨 둔다(D 단계에서 Candle 제거 시 같이 정리).
- 모델 저장소·양자화는 상수 한 곳(`MLX_MODEL_REPO`)으로 둔다. bf16 전환은 청취 뒤 결정.
- 프로젝트 CLAUDE.md는 팀 모델을 sonnet으로 한정하지만(HMG 사내 Opus 미지원) 이 작업의 최종 검토는 사용자가 상위 모델을 명시 요청했다. 구현 에이전트는 sonnet, 검토는 opus.

## 2026-12-09 opus 검토 3회 반영 결정
- 문장 사이 쉼은 `PcmBuffer.continues_sentence`로 데몬이 계속 소유한다. MlxBackend는 문장마다 요청 하나를 보내고, 길이(160자)·줄바꿈으로 잘린 조각은 첫 청크도 true. 종결부호 없이 끝난 줄은 다음 줄과 이어 읽는다(목록형 줄은 쉼 없이 붙는 부작용, 미해결).
- 파킹 중 재등록 금지는 last-error 문자열이 아니라 `RuntimeState::inspect(..).healthy()`로 판정한다. 문자열은 훅 전송 실패로 덮어써지고(재등록 반복 → BTM 속도 제한), 낡아 남으면 재등록을 영구히 막았다(opus 3차 1·2번, 테스트로 재현 후 수정).
- 파킹 오류(`runtime/*`, `daemon/start_failed`, 옛 `daemon/model_unavailable`)는 `vox init` 성공과 데몬 정상 시작 두 시점에 지운다.
- `vox init --repair`가 venv를 지울 때 매니페스트도 지운다. 남겨 두면 `uv pip sync`가 실패해도 `healthy()`가 true였다(opus 3차 8번, 재현 후 수정).
- 옛 Candle 모델 디렉터리는 doctor가 안내만 한다(사용자 결정). 자동 삭제 금지.
- `vox install --repair`는 원래부터 동작 차이가 없었다(설치가 항상 멱등 수리). 호환용 플래그로만 남긴다.
- CHANGELOG가 문서 편집 중 손상돼(0.8.4~0.1.3 복제, `@@LIM` 흔적) 복구했다. 이력 부분은 HEAD와 diff 동일 확인. 원본 백업은 스크래치패드.
- 미해결(경미): 원문 선분할로 이모지·제로폭 문자 뒤 문장 경계를 못 잡음, 목록형 줄 쉼, 서로 다른 바이너리가 worker.py를 번갈아 덮어씀, 취소 직후 워커 사망이 합성 실패로 기록됨.

## 2026-12-17 영어 듣기 Qwen 목소리
- 기본 `englishModel`은 nano(기존 사용자 동작 유지). `vox english voice <이름>`은 Qwen 선택을 함께 적용하고, `model nano`→`model qwen`으로 돌아와도 마지막 목소리를 유지한다.
- rotate는 기존 세션 순환 순서(`SessionVoiceRotation::ORDER`)의 위치로 여성 4명(vivian·serena·sohee·ono_anna) 중 하나를 고른다. 새 상태 파일 없이 세션 고정이 유지된다.
- 활기(Excited) 기본값은 중립·어조 없음·도우미 레인·normal/verbose·결정 아님일 때만. 에이전트가 고른 감정이 이긴다.
- 미리 듣기는 영어 켜짐 + qwen일 때만 허용(데몬이 영어 화자를 쓰는 조건과 같음). 설정은 바꾸지 않는다.

## 2026-12-17 v0.11.0 기본값 결정
- 사용자 설정을 기본값으로 올리되 `english`는 계속 기본 꺼짐(사용자 선택). 켜면 새 설치 사용자 전원의 브리핑이 영어가 되기 때문이다.
- 바꾼 것: `briefingStyle` explain, `englishModel` qwen, `englishTerms` 켜짐, `shadowingMs` 1800. 쉐도잉·용어는 영어가 켜졌을 때만 쓰여 한국어 사용자에게 영향이 없다.
- 버린 안: 5개 모두(영어 기본 켜짐), 영어 관련 3개만(explain 제외).
- 주의: Nano 경로 테스트는 이제 `english_model: "nano"`를 명시해야 한다. 기본 explain으로 UserPromptSubmit 문맥이 392자가 되어 길이 테스트 상한을 400자(기존 예산)로 맞췄다.

## 2026-12-17 Nano 제거 + 도우미 목소리 CLI
- 사용자 결정: Nano 전부 제거, Qwen 단일 모델. 영어 모드는 항상 Qwen 경로(`englishVoice`, 활기 기본, 감정 전달).
- 남긴 것: 오디오 플레이어의 스테레오·리샘플 처리(재생 공용 기능, Nano 전용 아님). 워커 프로토콜의 청크별 sample_rate·channels 필드는 Nano만 썼으므로 제거.
- 이미 받은 `~/.vox/models/moss-tts-nano-mlx/`는 Candle 때와 같이 doctor `runtime.legacy_model` 안내만, 자동 삭제 없음.
- 설정 파일의 남은 `englishModel` 키는 serde가 무시한다(deny_unknown_fields 없음), 다음 저장 때 사라진다.
- `vox voice`는 기존 `companionVoice`를 쓰는 CLI일 뿐 새 상태가 없다. rotate는 None으로 되돌림. preview는 영어 듣기 중이면 영어 문장.

## 2026-12-17 발화 끊김 원인
- 원인: cpal 드라이버가 `play()`마다 기본 장치를 찾아 출력 스트림을 새로 열고 닫았다. 데몬은 워커의 스트리밍 청크(약 2초, `streaming_interval=2.0`)마다 `play()`를 부르므로 청크마다 무음이 생겼다.
- 실측(USB DAC 44.1 kHz, 0.5초 톤 연속 재생): 수정 전 청크당 추가 약 150ms(첫 청크 약 300ms), 수정 후 약 10ms. 남은 10ms는 마지막 콜백 버퍼의 0 채움 한 번이다.
- 결정: 정상 종료한 스트림을 1초간 열어 두고 같은 출력 형식이면 재생 상태 칸만 바꿔 이어 튼다. 쉬는 스트림을 계속 열어 두면 장치를 붙잡으므로 1초 뒤 닫는다. 콜백은 `try_lock` 실패 시 그 버퍼만 무음으로 채운다(오디오 스레드는 기다리지 않음).
- 버린 안: 데몬에서 받은 청크를 모아 한 번에 재생(스트리밍 첫 소리 이점이 사라지고 틈 수만 줄어듦).
- 주의: 재생 지연을 재려면 테스트가 아니라 실제 장치에서 `play()` 소요 시간 − 오디오 길이를 봐야 한다.

## 2026-12-29 안정성 점검과 vox ui 통합 개편
- m4a 무음의 원인: mlx-audio는 m4a에 ffmpeg가 필요한데 LaunchAgent의 PATH는 `/usr/bin:/bin:/usr/sbin:/sbin`이라 brew ffmpeg를 못 찾는다. PATH를 늘리거나 ffmpeg를 의존성에 넣는 대신 macOS 내장 `afconvert`로 바꾼다. 터미널에서 직접 돌리면 재현되지 않으니 PATH를 줄여서 확인한다.
- 참조 음성을 못 읽으면 합성 실패 대신 생성한 목소리로 말하고, 첫 문장 음색을 앵커로 고정한다. 틀린 목소리가 침묵보다 낫다고 봤다.
- 낭독 전처리 단위 테스트만으로는 화살표 버그를 못 잡았다. 데몬의 `sanitize_text`가 먼저 `>`를 지우기 때문이다. 전처리를 바꿀 때는 두 단계를 이어서 본다.
- vox ui의 실행 명령은 백그라운드 스레드에서 돌므로 stdout에 쓰면 화면이 깨진다. 그래서 `run_start` 등은 문장을 돌려주고 CLI만 출력한다.
- 음소거 즉시 중지는 UI가 `skipAll`을 보내는 방식이다. 데몬은 설정 파일을 발화마다 읽을 뿐 감시하지 않으므로, config.json을 직접 고치면 여전히 다음 발화부터 적용된다.
- 모델 다운로드만 확인 창 기본값이 No다(수 GB). 나머지는 Yes, 시작은 묻지 않는다.
- 발음 사전(`pronunciations`)과 `referenceAudio`는 텍스트 입력이 필요해 UI에 넣지 않았다.

## 2026-12-30 발화마다 바뀌는 목소리
- 원인: VoxCPM2의 Voice Design은 설명만 같을 뿐 음색을 매번 새로 뽑는다. 앵커 id가 발화마다 새로 생겨(`u1`, `u2`…) 한 발화 안에서만 고정됐다.
- 측정(ECAPA 코사인 유사도, `warm_male` 6발화 평균/최소): 이전 0.57/0.48, 건조하게 0.83/0.77, 풍부하게 0.75/0.66(같은 문장에 감정만 바꾸면 0.82/0.76). 음높이만으로는 억양과 구분되지 않아 화자 임베딩으로 쟀다.
- 이어 말하기(continuation)가 가장 고르지만 감정 지시를 무시한다. 지시문을 기준 문장과 새 문장 사이에 넣으면 길이가 늘어(지시문을 읽을 위험) 버렸다. 그래서 지시문이 있으면 음색만 참조한다.
- 화자 묘사를 지시문에 넣으면 참조 음색이 있어도 목소리가 흔들린다. `build_voxcpm2_instruct`에서 뺐다.
- `VOICE_TEXT`·`VOICE_SEED`를 바꾸면 모든 프리셋의 목소리가 달라진다.
- 자연스럽게 끝난 발화는 이미 무음으로 끝나(마지막 10ms ≈ 0) 페이드는 중단에만 둔다.
