# 코드 오너십 노티 체크리스트

목적: 코드를 개발·분석한 턴에서 인지 부채를 줄이도록, 사용자가 직접 확인해야 할 핵심을 턴 브리핑에 녹인다.

- [x] 실패 테스트: VoiceCatalog 훅 컨텍스트(UserPromptSubmit < 400자 유지, SessionStart)
- [x] 실패 테스트: 스킬(EmbeddedTemplates), MCP speak 도구 설명
- [x] 구현: VoiceCatalog.context / companionSpeakSkillMarkdown / speakToolDefinition
- [x] 문서: CLAUDE.md, README/DEVELOPER/ONBOARDING, reflective-companion 스펙 errata
- [x] `./scripts/with-xcode.sh swift test` + release 빌드
- [x] 커밋

## 2026-10-07 categoryVoices 연결
- [x] 실패하는 테스트 먼저(voice_catalog 5건, hook_engine 1건)
- [x] `VoiceCatalog::context_with_voices` 추가, `context`는 빈 맵으로 위임
- [x] `HookEngine`이 설정의 `category_voices`를 넘김
- [x] README 설정 표 갱신
- [x] cargo test --workspace 253건 통과, clippy -D warnings 통과, release 빌드 성공
- [ ] 릴리스 후 sparktype/claude-plugins의 debrief-tune·debrief-voices 스킬을 "동작함"으로 정정
- [ ] voiceSpeeds 연결 여부 결정

## 2026-10-07 의존성 업그레이드
- [x] cargo-audit 설치, 업그레이드 전 `cargo audit` 취약점·경고 없음(197개 크레이트, 권고 1293건)
- [x] `cargo update`로 호환 업데이트 5개 반영(cc, libc, objc2, powerfmt, zeroize)
- [x] ort 요구 버전을 잠금과 같은 rc.13으로 맞춤
- [x] 업그레이드 후 test 253건·clippy·release 빌드·`cargo audit` 통과
- [ ] sha2 0.11 업그레이드는 보류(7개 파일 약 54곳, 설치·무결성 경로)

## 2026-10-14 문장 단위 선재생 + 감정 표현
- [x] EmotionProsody: 감정별 문장 사이 쉼(`pause_seconds`)·표현 태그(`expression_tag`) 실패 테스트 → 구현
- [x] TtsBackend: 문장 단위 합성 `synthesize_sentences`(기본 구현은 통째 합성 1회) 테스트 → 구현
- [x] Supertonic: 문장마다 청크(`split_sentences`)로 나눠 준비되는 대로 넘김
- [x] 데몬: 첫 문장 재생 중 다음 문장 합성(겹치기), 2번째 문장부터 감정별 쉼, 표현 태그 앞붙임, 사용자 텍스트의 `<` `>` 제거
- [x] 훅 context: emotion 선택 기준 안내(UserPromptSubmit 400자 제한 유지)
- [x] 문서: CLAUDE.md, debrief-speak 스킬, MCP 도구 설명
- [x] cargo test --workspace 279건, clippy -D warnings, release 빌드 통과
- [x] 실제 모델 첫 문장 준비 시간: 1.13→0.72초, 1.76→1.13초, 1.72→0.74초(36~57% 단축)
- [ ] 설치한 데몬으로 청취 확인(사용자)
- [ ] 커밋

## 2026-10-14 감정 표현 청취 튜닝 (v0.2.2)
- [x] 실패 테스트: 속도 불변, 쉼 값, tired 볼륨 0.75
- [x] EmotionProsody 구현, MCP 테스트 기대값 갱신
- [x] 문서·스킬·도구 설명에서 "pace" 제거
- [x] cargo test 279건, clippy 통과
- [x] 릴리스 v0.2.2, 탭 갱신, 데몬 교체

## 2026-10-18 에이전트 사용성 기능 5개 (1→5 순서)
- [x] 1. 새 프롬프트 제출 시 같은 세션의 companion 브리핑 끊기 (SpeechRequest.session, Control::SkipSession, UserPromptSubmit 훅)
- [x] 2. 발음 사전 (`~/.config/debrief/lexicon`, 합성 직전 단어 치환)
- [x] 3. 대기열 TTL + 서브에이전트 완료 합치기
- [x] 4. 마이크 사용 중이면 자동 quiet (옵트인)
- [x] 5. 호스트 추가 (Gemini CLI)
- [x] 기능마다 cargo test / clippy -D warnings / release 빌드 후 커밋

## 2026-10-27 에이전트 연동 강화 6개 (2→1→4→3→6→5 순서)
- [x] 2. Codex 새 이벤트: PreCompact·PostCompact(trigger auto)·Interrupt(같은 세션 브리핑 끊기, 턴 종료)
- [x] 1. 데몬에 닿지 않으면 SessionStart·UserPromptSubmit에서 `systemMessage`로 화면 경고(세션당 10분 쿨다운, Claude·Codex)
- [x] 4. 음소거 중이거나 데몬 전송 실패 시 훅 알림을 `terminalSequence` 데스크톱 알림으로 대체(Claude)
- [x] 3. 옵트인 `briefingReminder`: 말없이 끝난 긴 턴의 Stop을 한 번 되돌려 speak를 요청(Claude additionalContext, Codex decision block)
- [x] 6. `debrief status --line`: statusline용 한 줄
- [x] 5. 옵트인 `permissionRelay`: Claude Channels 권한 중계 + `debrief allow|deny [id]`
- [x] 문서: CLAUDE.md·README·CHANGELOG
- [x] 항목마다 cargo test / clippy -D warnings / release 빌드 후 커밋
- [x] 추가 발견: 연결 직후 닫힌 클라이언트가 데몬 accept 루프를 끝내던 버그 수정
- [ ] 사용자 실기기 확인: Codex `/hooks` 재신뢰 후 압축·중단, 데몬 끈 상태 경고, 음소거 중 데스크톱 알림, 리마인더, 채널 권한 중계
- [ ] 릴리스 여부 결정

## 2026-12-09 MLX 추론 워커 (Python 금지 원칙을 워커 한정으로 개정)
- 스펙: `docs/superpowers/specs/2026-12-09-mlx-worker-design.md`
- [x] 첫 청크 분할(40자) + 실측: Candle RTF 1.4~1.6, mlx-audio 8bit RTF 0.36 (스트리밍 첫 청크 0.75초)
- [x] 스펙 문서·파일 소유 경계
- [x] A. 워커 `worker.py` + 잠금 파일 (가짜 모드 포함)
- [x] B. `MlxBackend` (TtsBackend, 워커 수명·취소·재시작 1회)
- [x] C. `vox init [--repair]` + `doctor` 항목 + `runtime/not_initialized` 안내
- [x] D. 통합: `main.rs` 엔진 교체, Candle 제거 여부 결정, CLAUDE.md·DEVELOPER·README 개정
- [x] D-문서. CLAUDE.md·DEVELOPER·ONBOARDING·README·CHANGELOG(Unreleased)·기존 스펙 정오표 개정 (구현 항목은 스펙 근거 "설계"로 서술, 코드 확인 후 재검토)
- [x] E. 상위 모델(opus) 전체 검토 → 지적 반영
- [ ] 실기기: 8bit vs bf16 음질 청취, `vox init` 신규 환경, 워커 강제 종료 복구
- [x] cargo test --workspace / clippy -D warnings / release 빌드
- [x] opus 1·2차 검토 반영(개정 1·2), Candle 제거, 문서 개정
- [x] opus 3차 확인 → 파킹 판정을 실제 런타임 상태로, repair 중 매니페스트 제거, 정상 시작 시 파킹 오류 정리, CHANGELOG 손상 복구
- [ ] 실기기: `vox init` 신규 환경, 데몬 엔드투엔드 재생, 8bit 음질·청크 경계 청취, 워커 강제 종료 복구
- [ ] 커밋(이름 변경 커밋 뒤 MLX 워커를 별도 커밋)

## 2026-12-17 영어 듣기 Qwen 목소리 + 시작 브리핑 always (Codex에서 이어받음)
- [x] `english_model`(nano|qwen)·`english_voice`(이름|rotate) 설정과 CLI, `voice list`·`voice preview`
- [x] 데몬: Qwen 영어면 Nano 경로를 끄고 영어 화자 적용, 중립 도우미 안내는 Excited로
- [x] 훅: `briefing start always` 지침, Qwen 영어면 감정 맞추기 지침
- [x] cargo test --workspace 557건·clippy -D warnings·release 빌드
- [ ] 실기기: `vox english voice preview` 청취, rotate 세션별 목소리 확인

## 2026-12-17 Nano 제거 (Qwen 단일 모델)
- [x] 워커: Nano 로딩·`download-english`·스테레오 늘이기·`english_dir` 인자 제거
- [x] MlxBackend: `english_model_dir`·요청 `english`·청크별 샘플레이트/채널 덮어쓰기 제거, `TtsBackend::synthesize_sentences_for_mode` 제거
- [x] 데몬·훅·설정·CLI: `englishModel`·`vox english model` 제거, 영어 모드는 항상 Qwen 경로
- [x] `vox init`·doctor: Nano 다운로드·`runtime.english_model` 제거, 남은 Nano 폴더는 안내만(자동 삭제 없음)
- [x] 문서: README·ONBOARDING·CHANGELOG
- [x] cargo test / clippy -D warnings / release 빌드

## 2026-12-17 도우미 목소리 CLI
- [x] `vox voice <이름|rotate|list>`·`vox voice preview <이름>`(실패 테스트 → 구현), `vox status` 도우미 목소리 줄
- [ ] 실기기: preview 청취(데몬 재시작 후)

## 2026-12-29 안정성 점검과 vox ui 통합 개편
- [x] 전체 코드 읽기, 의심 지점 재현(실제 모델·launchd PATH 포함)
- [x] 버그 수정과 회귀 테스트(참조 음성, 낭독 전처리, 오디오 스트림, 심볼릭 링크, 중복 오류, MCP null)
- [x] vox ui: 섹션 재구성, 선택 창, 검색, 문제 안내, 화면 안 실행, 빠진 설정 6개
- [x] cargo test / clippy -D warnings / release 빌드
- [ ] 실기기: 새 바이너리로 `vox ui`에서 재시작·설치 실행, m4a 참조 음성 청취

## 2026-12-30 발화마다 바뀌는 목소리
- [x] 재현과 측정(화자 유사도), 기준 음색 저장·재사용
- [x] 감정 설정 두 단계(풍부하게·건조하게), 중단 페이드아웃 0.3초
- [x] cargo test / clippy -D warnings / release 빌드
- [ ] 실기기: 여러 발화의 목소리가 같은지, 건너뛰기 때 잦아드는지 청취
