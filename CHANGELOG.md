# Changelog

이 프로젝트의 주요 변경 사항을 버전별로 기록합니다.
형식은 [Keep a Changelog](https://keepachangelog.com/ko/1.1.0/)를 따릅니다.

## [0.18.0] - 2026-12-30

### 변경
- 감정 설정을 두 가지로 줄였습니다: `Rich`(풍부하게, 에이전트의 감정·어조를 살림)와 `Dry`(건조하게, 감정 없이 담담하게). 이전 `dynamic`·`expressive`는 `Rich`로, `calm`은 `Dry`로 이어집니다.
- 말을 중간에 끊으면 0.3초에 걸쳐 잦아듭니다(이전 0.06초). 음성 조각의 끝에서 끊어도 뚝 끊기지 않습니다.

### 수정
- 같은 목소리를 골라도 발화마다 다른 사람처럼 들리던 문제를 고쳤습니다. 목소리마다 기준 음색을 한 번 만들어 계속 씁니다. 목소리를 처음 쓸 때 한 번만 10여 초 걸리고, 프리셋의 음색이 이전과 다르게 들릴 수 있습니다.

### 업그레이드
- `brew upgrade sparktype/tap/vox` 후 `vox install`과 `vox restart`를 실행하세요. 런타임·모델은 `0.17.0`과 같아, 설치 끝에 `vox init` 안내가 나와도 실행하지 않아도 됩니다.

## [0.17.0] - 2026-12-29

### 추가
- `vox ui`에서 JSON을 직접 고쳐야 했던 설정을 바꿀 수 있습니다: 효과음, 브리핑 리마인더, 긴 작업 알림, 프로젝트 이름, 팀 알림, 권한 중계.
- `vox ui`에 전체 설정 검색(`/`), 값 목록에서 고르는 선택 창(`Enter`, 목소리는 고르면서 `p`로 미리 듣기), 음소거(`m`), 건너뛰기(`s`), 키 안내(`?`)를 추가했습니다.
- 소리가 나지 않는 원인을 `vox ui` 위쪽에 한 줄로 보여 주고 `f`로 바로 고칩니다. 문제가 있으면 그 항목에서 화면이 열립니다.
- `vox --version`을 추가했습니다.

### 변경
- `vox ui`를 General·Voice·English·Briefing·System 순서로 다시 묶었습니다. 숫자 키 `1`–`5`의 대상이 바뀝니다.
- 시작·중지·재시작·설치가 화면을 벗어나지 않고 진행됩니다. 모델을 받으면 데몬이 자동으로 다시 시작합니다.
- MCP `speak`가 인자를 거절할 때 무엇을 고쳐야 하는지 알려 줍니다.

### 수정
- `.m4a` 참조 음성을 고르면 모든 발화가 무음이던 문제를 고쳤습니다. 읽을 수 없는 참조 음성은 무음 대신 생성한 목소리로 말합니다.
- `vox ui`에서 음소거하면 재생 중이거나 대기 중인 발화도 바로 멈춥니다.
- 한 줄로 쓴 코드 펜스 뒤의 문장이 사라지고, `->`가 `-`로, `A100s`가 `A100초`로 읽히고, 목록 번호나 `1,234`가 끊겨 읽히던 문제를 고쳤습니다.
- `vox install`이 심볼릭 링크로 관리하는 호스트 설정 파일의 링크를 끊지 않습니다.
- 재생 사이에 오디오 장치가 사라지면 다음 발화가 멈췄다 다시 나오던 문제를 고쳤습니다.
- 짧은 시간 안의 중복 발화가 `vox doctor`에 오류로 남지 않습니다.
- 선택 인자 `phase`·`count`에 `null`을 보내는 호스트의 MCP 호출을 거절하지 않습니다.

### 업그레이드
- `brew upgrade sparktype/tap/vox` 후 `vox install`을 실행하세요. 데몬이 새 실행 파일과 워커로 다시 시작합니다. 런타임·모델은 `0.16.0`과 같아 `vox init`은 필요 없습니다.

## [0.16.2] - 2026-12-29

### 변경
- `vox ui`를 `xpub` 설정 화면처럼 터미널 상하·좌우 가운데에 모이는 컴팩트 프레임(최대 `84×16`, 다운로드 진행 중 `84×19`)으로 배치해, 큰 터미널에서도 헤더·목록·설명·하단 키 안내가 위아래로 벌어지지 않도록 개선했습니다.

### 업그레이드
- `brew upgrade sparktype/tap/vox`로 업그레이드하세요. 런타임·모델·훅은 `0.16.0`과 동일하므로 별도 재초기화가 필요 없습니다.

## [0.16.1] - 2026-12-29

### 변경
- `vox ui`를 `xpub` 스타일 TUI로 전면 개편했습니다: Mint/Slate/Selected 팔레트, 반전 브랜드 배지(` vox `)와 2줄 상태 헤더, 와이드 2-패널(`Sections` 사이드바 + `▌ ` 하이라이트 설정 리스트) 및 좁은 화면용 상단 탭 필 레이아웃, 유니코드 `Gauge` 다운로드 진행 바, 중앙 `Clear` 확인 모달을 적용했습니다. 기존 5개 탭·설정 항목·키 단축키는 모두 그대로 유지됩니다.

### 업그레이드
- `brew upgrade sparktype/tap/vox`로 업그레이드하세요. 런타임·모델·훅은 `0.16.0`과 동일하므로 별도 재초기화가 필요 없습니다.

## [0.16.0] - 2026-12-29

### 추가
- 한국어·영어·한영 혼용 단일 음성 엔진으로 **VoxCPM2 (`mlx-community/VoxCPM2-8bit`, 48kHz)**를 도입했습니다. AudioVAE V2 인과 디코더 슬라이딩 윈도우 기반 패치 단위 실시간 스트리밍을 지원합니다.
- 내장 8종 보이스 프리셋(`announcer`, `warm_female`, `bright_female`, `calm_female`, `announcer_male`, `warm_male`, `crisp_male`, `deep_male`)과 `~/.vox/voices/` 커스텀 참조 음성(`custom:<파일명>`, `.wav`/`.flac`/`.mp3`/`.m4a`)·`referenceAudio` 기반 Controllable Cloning을 지원합니다. 참조 음성이 없는 다문장 발화에서는 첫 문장 잠재 패치를 후속 문장에 자동 앵커링해 톤 일관성을 유지합니다.
- 10종 감정(`emotion`) + 3종 감정 모드(`dynamic` / `expressive` / `calm`) + 5단계 말하기 속도 힌트 + 야간 속삭임(`nightWhisper`) + 자연어 `tone`을 VoxCPM2 `(instruct)text` 제어 프롬프트로 직접 전달합니다.
- 구어체 낭독 전처리(`normalize_for_tts`)를 추가해 마크다운 기호(`#`, `**`, `` ` ``, 링크, 표, 코드 블록), 괄호·한자 병기(`표준(標準)`), 화살표, ISO 날짜, 버전, 단위(`10GB`, `48kHz`, `100ms`, `2.5s`, `95%`)를 자연스럽게 변환하고, 한국어 기본 발음 사전에 주요 기술 약어(`API`, `SQL`, `CLI`, `URL`, `HTTP/HTTPS`, `JSON` 등)를 확장했습니다.
- 120자 단위 문장 청킹과 문장 간 0.25~0.65초(기본 0.35초) 무음 파이프라인을 적용했습니다.
- `vox ui`의 **Voice** 탭에서 VoxCPM2 모델 다운로드, 프리셋·커스텀 참조 음성 선택, 감정 스타일(`Dynamic`/`Expressive`/`Calm`), 기본 속도(`speechSpeed`), 확산 품질(`Fast`/`Balanced`/`High`), General 탭의 `Night whisper`를 바로 설정하고 `p`로 미리 들을 수 있습니다.

### 제거
- 기존 `Supertonic 3`(`supertonic`, `onnxruntime`)과 `Kokoro`(`phonemizer-fork`, `espeakng-loader`) 모델 및 의존성을 제거하고 `mlx-audio==0.6.13` 단일 의존성으로 단순화했습니다. 기존 설정의 엔진·화자 이름(`F1`–`M5`, `sohee`–`uncle_fu`, `af_heart`)은 VoxCPM2 프리셋으로 자동 호환됩니다. 디스크에 남아 있는 옛 모델 폴더(`supertonic-3`, `kokoro-82m-bf16`)는 `vox doctor`에서 안내만 하며 자동 삭제하지 않습니다.

### 업그레이드
- `brew upgrade sparktype/tap/vox` 후 `vox init --repair`로 `mlx-audio==0.6.13` 런타임과 VoxCPM2-8bit 모델(약 3.23 GB)을 준비하고, `vox install`로 훅과 스킬을 갱신하세요.

## [0.15.0] - 2026-12-22

### 변경
- 새 설치에서 영어 듣기 모드를 켜고 Kokoro-82M BF16의 미국 영어 화자 `af_heart`를 0.90배속으로 사용합니다. 한국어는 Supertonic 3의 F1이 기본입니다.
- Qwen과 Ming을 제거했습니다. 기존 두 모델의 설정은 영어에서 Kokoro로, 한국어에서 Supertonic으로 전환됩니다. 합성 실패 시 다른 모델로 전환하지 않습니다.
- `vox ui`에서 언어 탭별로 `p`를 누르면 해당 언어를 미리 들을 수 있습니다. 좁은 화면의 탭 표시와 고정 화자 안내를 개선했습니다.

### 업그레이드
- `brew upgrade sparktype/tap/vox` 후 `vox init`으로 새 모델과 영어 발음 패키지를 준비하고 `vox install`로 연동을 갱신하세요. 기존 모델 파일은 자동 삭제하지 않습니다.

## [0.14.0] - 2026-12-18

### 추가
- `vox ui`의 Daemon 탭에서 실행 상태에 따라 시작·중지를 선택하고 재시작과 설치를 실행할 수 있습니다. 상단에는 데몬 상태와 언어별 모델 크기 및 준비 상태가 표시됩니다.
- Korean·English 탭에서 모델을 직접 내려받을 수 있습니다. 저장된 용량, 예상 진행률과 경과 시간을 표시합니다. 다운로드 후 `r`로 재시작하면 새 모델을 불러옵니다.
- MCP `status`로 음성 상태를 확인하고 `replay`로 현재 대화에서 재생한 브리핑을 다시 들을 수 있습니다.

### 변경
- 설정 화면과 사용자 가이드를 영문으로 변경했습니다. General → Language에서 음성 언어를 선택합니다. 각 항목의 설명은 값 오른쪽에, 좁은 화면에서는 하단에 표시합니다.
- MCP `speak`가 발화 요청의 처리 상태를 반환합니다. MCP `install` 호출에는 하나 이상의 호스트를 지정해야 합니다. CLI `vox install`의 기본 대상은 그대로입니다.

### 수정
- 초기화와 재생이 워커 프로토콜 2를 함께 사용해 정상 응답을 `runtime/handshake_failed`로 거절하던 문제를 해결했습니다.

업데이트 후 `vox init`, `vox restart`를 실행하고 에이전트를 다시 연결하세요. 스킬을 갱신하려면 기존 호스트 옵션으로 `vox install`을 실행하세요.

## [0.13.0] - 2026-12-18

**업그레이드 뒤 `vox init`을 꼭 실행하세요.** 음성 런타임에 Supertonic(`supertonic`, `onnxruntime`) 패키지가 추가되어, `brew upgrade sparktype/tap/vox` 다음 `vox init`을 실행하기 전까지 데몬은 말하지 않고 훅이 “먼저 `vox init`을 실행해 주세요.”를 안내합니다. 그다음 `vox install`로 훅과 스킬 안내를 갱신하세요. 이미 저장된 설정 값은 바뀌지 않습니다.

### 변경
- 설정은 모두 `vox ui`에서 바꿉니다. 탭 네 개 — 기본(음소거·모드·도우미 음성·방해금지·마이크 연동), 브리핑(방식·시작·압축 후·진행 알림 간격), 영어(영어 듣기·속도·수준·용어 설명·반복·영한·문장 사이 쉼), 음성(한국어·영어 모델과 목소리). `Tab`/`Shift+Tab`·`1`–`4`로 탭을 넘깁니다.
- 훅 지침과 스킬의 사용자 제어 안내가 `vox ui`로 바뀌었습니다.

### 추가
- 언어별 TTS 모델 선택: 한국어와 영어(영어 듣기 모드의 영어 원문)를 각각 Qwen3(기본), Ming-3.0-tts 0.5B(또렷한 발음, `US_Emma` 등 영어 목소리 5개), Supertonic 3(`F1`–`F5`·`M1`–`M5`) 중에서 고릅니다. 설정 키는 `koreanEngine`·`englishEngine`입니다.
- `vox restart`(·`vox ui`의 `r`)가 고른 모델 중 없는 것을 재시작 전에 진행 상황을 보이며 받습니다(Ming 약 1.5GB, Supertonic 약 0.4GB). 모델이 없거나 합성에 실패한 문장은 Qwen3로 읽습니다.
- `vox ui` 상태 박스에 데몬·모델·첫 소리 지연을 보이고, `r` 재시작·`i` 설치를 y/N 확인 뒤 실행합니다. `vox status`·`vox doctor`가 고른 모델과 준비 여부(`runtime.model.<engine>`)를 보입니다.

### 제거
- CLI 설정 명령 `vox mute`·`mode`·`companion`·`dnd`·`mic`·`voice`·`briefing`·`english`를 없앴습니다. 입력하면 “이 설정은 vox ui에서 바꿔 주세요.”를 내고 종료 코드 64입니다. 이 명령을 쓰던 스크립트·단축키는 바꿔 주세요. `vox session off|on`은 그대로입니다.

### 알려진 제한
- Ming은 감정·어조 지시와 빠르기를 쓰지 않습니다. Ming·Supertonic은 처음 쓸 때 모델을 올려 첫 문장이 몇 초 늦습니다.

## [0.12.0] - 2026-12-17

기존 사용자는 `brew upgrade sparktype/tap/vox` 후 `vox install`과 `vox restart`를 실행하세요. 데몬이 새 워커를 스스로 씁니다. 남은 Nano 모델 폴더는 `vox doctor` 안내를 보고 직접 지우세요.

### 수정
- 발화 중간중간 소리가 끊기던 문제를 고쳤습니다. 스트리밍 청크(약 2초)마다 출력 스트림을 새로 열어 청크 사이에 약 150ms씩 무음이 생겼습니다. 같은 형식이면 스트림을 이어 써서 청크 사이 추가 지연이 약 10ms로 줄었습니다. 쉬는 스트림은 1초 뒤 닫습니다.

### 추가
- `vox voice <이름|rotate|list>`로 도우미 목소리(Qwen3-TTS 화자 9명)를 고정하거나 세션 순환으로 되돌립니다. `vox voice preview <이름>`은 설정을 바꾸지 않고 한 문장을 들려줍니다(영어 듣기 중이면 영어). `vox status`에 도우미 목소리를 표시합니다.

### 제거
- MOSS-TTS-Nano(Bella)를 제거했습니다. 영어 듣기 모드도 Qwen3-TTS로 읽고, `vox english model`과 설정 키 `englishModel`은 없어졌습니다. `vox init`은 Nano를 더 받지 않으며 필요한 여유 공간은 약 5GB입니다. 이미 받은 `~/.vox/models/moss-tts-nano-mlx/`는 `vox doctor`가 `runtime.legacy_model`로 안내만 하고 자동으로 지우지 않습니다.

## [0.11.0] - 2026-12-17

기존 사용자는 `brew upgrade sparktype/tap/vox` 후 `vox install`로 훅과 스킬을 갱신하세요. 이미 저장된 설정 값은 바뀌지 않습니다.

### 변경
- 기본값을 바꿨습니다. 최종 브리핑 방식은 `explain`, 영어 듣기 모델은 Qwen, 영어 용어 설명은 켜짐, 쉐도잉 쉼은 1800ms입니다. 영어 듣기 자체는 계속 기본 꺼짐(`vox english on`)입니다. 설정 파일에 값이 적혀 있으면 그 값을 따릅니다.

### 추가
- `vox english model <qwen|nano>`로 영어 듣기 모델을 고릅니다. 기본값은 기존과 같은 Nano입니다. Qwen을 고르면 감정과 어조가 그대로 전달되고, 별도 어조가 없는 중립 도우미 안내는 활기차게 읽습니다.
- `vox english voice <이름|rotate|list>`와 `vox english voice preview <이름>`으로 Qwen 영어 목소리를 고정·순환·미리 듣습니다.
- `vox briefing start always`로 간단한 요청에도 시작 브리핑을 요청합니다. `complex`와 `on`은 기존 동작입니다.

## [0.10.0] - 2026-12-17

기존 vox 사용자는 `brew upgrade sparktype/tap/vox` 후 `vox install`로 스킬과 훅을 갱신하고 호스트를 다시 여세요. 처음 설치할 때는 `brew install sparktype/tap/vox`, `vox init`, `vox install` 순서로 실행합니다. debrief 사용자는 [이전 안내](https://github.com/sparktype/vox/blob/v0.10.0/README.md#기존-설치에서-vox로-옮기기)를 먼저 확인하세요.

### 추가
- Claude와 Codex가 복잡한 작업을 시작할 때 목표를 설명하고 주요 진행 상황을 알립니다. 진행 알림의 최소 간격은 기본 90초이며 `vox briefing progress 0`으로 끌 수 있습니다.
- `vox briefing summary|explain|learn|review`로 최종 브리핑 방식을 선택합니다. 자동 압축 후 다음 입력에서 같은 작업을 계속하면 진행 상황과 다음 단계를 안내합니다.
- 영어 듣기에 A2·B1·B2 수준, 기술 용어 설명, 문장 반복, 영어 다음 한국어 번역 재생, 쉐도잉 간격 설정을 추가했습니다.
- MCP `speak`의 선택 인자 `phase`로 시작·진행·복원·최종 브리핑을 구분합니다. 생략하면 기존처럼 최종 브리핑으로 처리합니다.

### 수정
- 음소거 상태의 발화 지침 충돌과 Codex 작업 중단 직후의 불필요한 완료 안내를 수정했습니다.
- 저장소와 배포 주소를 [sparktype/vox](https://github.com/sparktype/vox)로 변경했습니다.

## [0.9.0] - 2026-12-16

`brew install sparktype/tap/vox`로 설치한 뒤 `vox init`과 `vox install`을 실행합니다. 기존 사용자는 [기존 설치에서 vox로 옮기기](README.md#migrate-from-debrief)를 따릅니다. 첫 `vox init`은 수 분이 걸리고 디스크 여유 공간 약 6GB가 필요합니다.

### 추가
- 영어 듣기 모드(`vox english on`)에서 MOSS-TTS-Nano의 여성 음성 Bella를 48 kHz 스테레오로 합성합니다. 출력 장치가 모노면 두 채널을 합칩니다. `vox init`으로 Nano를 준비할 때까지 Qwen을 사용합니다.
- `vox init`이 Nano 모델과 오디오 코덱, 체크섬을 고정한 Bella 참조 음성을 받습니다. `vox doctor`의 `runtime.english_model`에서 준비 상태를 확인할 수 있습니다.
- MLX 추론 워커: 합성을 mlx-audio(`worker.py`, 한 줄 JSON 프로토콜, 스트리밍 청크)로 옮겼습니다. Python 금지 원칙은 이 워커에 한해 풀었고 훅·MCP·데몬·큐·재생은 계속 Rust입니다. 설계는 `docs/superpowers/specs/2026-12-09-mlx-worker-design.md`입니다. 같은 머신·96자 첫 문장·각 1~2회 실측에서 Candle F16은 RTF 1.4~1.6(첫 청크 9.5~25초), mlx-audio 8bit는 RTF 0.36(첫 청크 약 0.75초)이었습니다(8bit 대 F16, speed 1.0 대 0.93 등 조건 차이가 있는 비교).
- `vox init [--repair]`: uv로 `~/.vox/runtime/` venv를 만들고 해시 고정 잠금으로 설치한 뒤 모델을 `~/.vox/models/qwen3-tts-mlx/`에 받고 워커 핸드셰이크까지 합니다. 오류 코드는 `runtime/uv_missing`·`disk_space`·`install_failed`·`model_download_failed`·`handshake_failed`입니다.
- 모델은 Hugging Face 커밋 `41d3337e8b7f2843a75841595fc14e4b9a7a4b96`으로 고정해 받습니다(`MLX_MODEL_REVISION`, 마커·매니페스트에 기록). 리비전이 다르면 모델을 다시 받습니다.
- `vox status`의 "모델" 줄은 제거됐습니다. 런타임·모델 상태는 `vox doctor`의 `runtime.*`로 확인합니다.
- `vox status`에 "음성 런타임" 줄이 생겼고, `status --line`은 데몬 무응답·런타임 미준비면 `vox init 필요`를 냅니다.
- 런타임이 준비되지 않았으면 `vox install`·MCP `install`이 설치 완료 음성을 건너뛰고 "다음으로 `vox init`을 실행해 주세요."를 알립니다(MCP는 `nextStep`). 파킹한 데몬은 다시 등록하지 않습니다.
- 데몬은 시작할 때 `worker.py`만 바뀌었으면 내장본으로 다시 씁니다. `vox init --repair`는 워커 확인이 실패하면 venv를 다시 만들고 모델을 강제로 다시 받습니다.
- doctor는 옛 Candle 모델 디렉터리가 남아 있으면 경로·크기와 지워도 된다는 안내(`[안내] runtime.legacy_model`)만 합니다. 자동으로 지우지 않습니다.
- `vox install --repair`는 이제 호환용 플래그입니다. 설치는 항상 멱등 수리입니다.
- `vox doctor`에 `runtime.uv`·`runtime.venv`·`runtime.lock`·`runtime.model`·`runtime.worker` 항목. 내장 잠금이 바뀌면 `vox init --repair`를 안내합니다.
- 워커 로그 `~/Library/Caches/vox/worker.log`.

### 변경
- 설치 순서가 `brew install` → `vox init` → `vox install`입니다. Homebrew 포뮬러는 `depends_on "uv"`를 둡니다.
- `vox install`은 더 이상 모델을 받지 않습니다. 모델 위치는 `~/.vox/models/qwen3-tts-mlx/`이고 기본 저장소는 `mlx-community/Qwen3-TTS-12Hz-1.7B-CustomVoice-8bit`입니다. 런타임이 없으면 데몬이 `runtime/not_initialized`로 대기하고 훅은 `vox init`을 안내합니다.
- 프로젝트 이름은 Vox이고 실행 파일과 Homebrew 포뮬러 이름은 `vox`입니다. LaunchAgent, MCP 서버와 스킬 이름도 바뀌었습니다.
- 기본 음성 엔진은 MLX 기반 Qwen3-TTS 1.7B CustomVoice입니다. MCP `speak`의 `speed`를 모델에 전달하고 감정 10종과 자연어 `tone`을 지원합니다.

### 제거
- Candle 경로(`QwenEngine`, `qwen_tts`, `candle-*`), Rust 재생 경로의 WSOLA 속도 조절, 첫 청크 분할, 옛 `ModelInstaller`·모델 매니페스트와 doctor `model.*` 항목.

### 알려진 한계
- 8bit 양자화의 음질은 청취 검토 전입니다(bf16 전환 여부 미정).
- 실기기에서 워커를 강제 종료한 뒤의 복구 동작은 아직 확인하지 않았습니다.

### 수정
- Codex가 `config.toml`을 다시 쓰며 마커를 지우고 키 순서·숫자 표기(`15` → `15.0`)를 바꾸면 `install --repair`가 debrief MCP 경로를 고치지 못하던 문제. 0.8.4에서 이 경우 Codex MCP가 지워진 `~/.local/bin/debrief`를 가리켜 시작되지 않았습니다.
- Homebrew로 옮길 때 호스트 MCP 등록이 아직 옛 경로를 가리키면 이전 `~/.local/bin/debrief` 복사본을 지우지 않습니다.

## [0.8.4] - 2026-11-29

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`를 한 번 실행합니다(설정·모델 이동과 훅·MCP·LaunchAgent 경로 변경). Codex는 `/hooks`에서 다시 신뢰합니다.

### 변경
- Homebrew 설치는 실행 파일을 `~/.local/bin`에 복사하지 않고 LaunchAgent·MCP·훅이 `/opt/homebrew/bin/debrief`를 가리킵니다. `brew upgrade` 뒤에는 `debrief restart`만 하면 됩니다. 소스 빌드는 지금처럼 `~/.local/bin/debrief`로 복사합니다.
- 설정 `config.json`과 모델을 `~/.debrief/`로 옮겼습니다. `debrief install --repair`가 이전 위치(`~/Library/Application Support/debrief/`)에서 옮기고, 이전 `~/.local/bin/debrief` 복사본은 설치 기록과 같을 때만 지웁니다. Codex 훅 명령이 바뀌므로 `/hooks`에서 한 번 다시 신뢰합니다.

### 수정
- 실행 파일 경로가 바뀐 뒤 `install --repair`가 옛 경로 훅을 남겨 훅이 두 번 돌던 문제와, Claude가 MCP 항목에 `type`·`env`를 덧붙이면 경로를 고치지 못하고 사용자 수정으로 보존하던 문제.

## [0.8.3] - 2026-11-29

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`로 적용합니다.

### 변경
- `debrief help`를 한국어로 바꾸고 명령을 서비스·음성 설정·재생·설치·에이전트 연동으로 묶었습니다.
- `debrief status` 항목을 글머리표 대신 열을 맞춘 표 형태로 보여 줍니다.

### 수정
- Codex의 PermissionRequest 훅은 자동 심사나 다른 훅의 결정보다 먼저 실행되므로 실제 사용자 승인을 기다리지 않아도 권한 대기 안내를 내던 문제. 해당 이벤트만으로는 실제 대화상자를 확인할 수 없어 Codex 권한 요청 음성 알림을 끕니다.

## [0.8.2] - 2026-11-29

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`로 적용합니다.

### 수정
- Codex 서브에이전트가 부모 기록을 압축한 채 시작할 때마다 "컨텍스트를 정리하고 있습니다."가 반복되던 문제. 사용자 프롬프트를 받은 적 없는 세션의 압축은 알리지 않고, 같은 세션의 압축 알림은 2분 쿨다운을 둡니다.

## [0.8.1] - 2026-11-29

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`로 적용합니다. 줄어든 훅 지침과 스킬은 새 세션부터 반영됩니다.

### 수정
- Claude Code 자동 모드(`permission_mode`가 auto·bypassPermissions·dontAsk)에서 분류기 판정 전에 도는 PermissionRequest 훅이 실제 대화상자 없이 "권한 승인을 기다리고 있습니다."를 말하던 문제. 자동 모드에서 실제로 뜬 대화상자는 Notification `permission_prompt`로 알립니다.

### 변경
- MCP `speak`의 `voice`·`speed`·`volume`이 선택 인자가 되었습니다(기본 F1·0.93·0.85, companion은 세션 목소리). 프롬프트마다 들어가는 훅 지침과 스킬 표에서 이 인자를 빼 매 턴 토큰을 줄였습니다.

## [0.8.0] - 2026-11-25

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`로 적용합니다. 설치·복구가 물러난 `debrief-setup` 스킬을 지우고 줄어든 훅 지침을 넣으며, 새 세션부터 반영됩니다. 도우미 목소리를 고정하려면 설정에 `"companionVoice": "F1"`처럼 넣습니다.

### 추가

- `debrief session off|on|list|clear`: 다음 프롬프트를 보낸 세션만 음소거합니다(5분 안, 결정 대기·훅 알림 포함).
- `debrief status`에 첫 소리 지연 p50/p95를 보여 주고, 발화마다 `~/Library/Caches/debrief/latency.jsonl`에 남깁니다.
- 설정 `companionVoice`(F1–M5): 도우미 목소리를 세션 순환 없이 하나로 고정합니다.
- 설정 `synthesisSteps`(디노이징 단계 2–16)·`prosodyPunctuation`·`nightWhisper`.

### 변경

- 플러그인의 중복 생명주기 훅과 폐지된 setup 스킬을 제거했습니다. install/speak 스킬은 설치기 원본에서 생성하며 MCP·훅 등록은 `debrief install`이 맡습니다.
- 설치 스킬에 Codex만 선택하는 예제와 명시적 호스트 선택 지침을 추가했습니다.
- `prosodyPunctuation` 기본 켬: relieved·warm 감정의 문장 끝을 `!!`·`?!`로 바꿔 억양을 살립니다.
- 프롬프트마다 넣는 훅 지침을 437자에서 277자로, 세션 시작 지침을 1,295자에서 1,050자로 줄였습니다.
- `debrief-speak` 스킬을 짧게 정리하고 `companionVoice`를 안내합니다. `debrief-setup` 스킬은 없앴고, 설치 기록에 있고 내용이 그대로면 설치·복구가 지웁니다.

### 수정

- Codex 설치·제거·훅 신뢰 검사·진단이 `CODEX_HOME`을 함께 사용합니다(미지정·빈 값은 `~/.codex`). 공용 스킬 위치는 `~/.agents/skills`를 유지합니다.
- 재부팅 뒤 낡은 `daemon.pid`의 번호를 다른 프로세스가 쓰면 데몬이 "이미 실행 중"으로 끝나며 재시작을 반복하던 문제.
- `doctor`가 소켓 파일만 보고 정상이라 하던 문제: 이제 연결해 보고 `socket.unreachable`을 알립니다.
- 설치 확인음과 `start`·`restart`가 데몬이 소켓을 열기 전에 끝나 `chime_unavailable`·`daemon.missing`이 나던 문제(최대 10초 기다림).

## [0.7.0] - 2026-11-13

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`로 적용합니다. 영어 듣기 모드는 `debrief english on`으로 켜고, 새 세션부터 브리핑 지침이 들어갑니다.

### 추가

- 영어 듣기 모드(`debrief english [on|off|toggle]`, 기본 꺼짐): 에이전트를 쓰며 영어 듣기에 익숙해지기 위한 모드입니다. Claude·Codex 시작 계열 훅 지침이 쉬운 영어 브리핑을 요청하고, 고정 알림·서브에이전트 합치기·설치 완료 문구를 영어로 냅니다. 발음 사전은 건너뜁니다. Grok은 훅 지침을 받지 않아 영어로 입력할 때만 영어 브리핑이 됩니다.
- 영어 듣기 빠르기(`debrief english speed <0.7–2.0>`, 기본 0.9): 켜져 있는 동안 에이전트가 보낸 speed 대신 이 값으로 모든 발화를 재생합니다. `debrief status`에 표시됩니다.

### 변경

- 합성 언어 태그를 문장으로 정합니다. 한글이 있으면 `<ko>`, 없으면 `<en>`이라 영어 모드가 아니어도 영어 문장을 영어 발음으로 읽습니다.

## [0.6.1] - 2026-11-11

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`로 적용합니다. 이미 설치한 스킬 파일의 `description` 오류도 이 단계에서 다시 써집니다.

### 수정

- 설치되는 스킬(`debrief-speak`·`debrief-install`·`debrief-setup`)의 `description`을 YAML 작은따옴표로 감쌉니다. `(Claude: mcp__...)`의 `: `가 매핑으로 읽혀 Claude Code·Codex·Grok이 스킬을 YAML 파싱 오류로 건너뛰던 문제를 막습니다.

### 변경

- 발화를 중단할 때(새 발화로 교체, 인터럽트, 종료) 소리를 뚝 끊지 않고 60ms 동안 줄여 0으로 만든 뒤 스트림을 놓습니다. 장치가 멈춰 있어도 `stop`은 최대 200ms까지만 기다립니다.

## [0.6.0] - 2026-11-10

`brew upgrade sparktype/tap/debrief` 다음 `debrief install --repair`로 적용합니다. 데몬 소켓 경로가 바뀌므로 이 단계를 건너뛰면 `speak`가 닿지 않습니다. 이미 떠 있는 에이전트 세션의 MCP는 옛 경로에 심볼릭 링크로 이어지지만, 새 세션부터 새 경로를 씁니다.

### 추가

- `debrief doctor`가 `~/.local/bin/debrief` 설치본과 지금 실행한 바이너리의 내용이 다르면 `install.binary_stale`로 알리고 `debrief install --repair`를 안내합니다. brew upgrade 뒤 `install`을 잊으면 LaunchAgent·훅·MCP가 옛 설치본을 계속 쓰던 문제를 드러냅니다. 같으면 `install.binary_current`입니다.
- 모델 다운로드가 원본(`Supertone/supertonic-3`)에서 실패하면 같은 파일을 담은 공개 미러(`codeguru76/supertonic-3`, 고정 리비전)에서 자동으로 한 번 더 받습니다. `HF_ENDPOINT`는 두 곳 모두에 적용되고, 자산별 sha256·바이트 수 검증은 그대로입니다. 모두 실패하면 후보별 URL과 원인을 함께 보여 줍니다.
- Claude Code `Notification`의 `agent_completed`(백그라운드 세션이 끝나거나 실패함, 에이전트 뷰가 열려 있을 때만 발생)를 “백그라운드 작업이 끝났거나 멈췄습니다.”로 알립니다. 입력 대기 알림과 쿨다운(5분)을 따로 셉니다.

### 수정

- 중복 발화 판정(3초 창)이 효과음을 보지 않아, 텍스트 없이 효과음만 다른 요청(완료음·주의음)을 중복으로 버릴 수 있었습니다. 효과음을 판정에 포함합니다.
- 대기하는 동안 음소거·모드가 바뀌어 재생 직전에 거부될 발화도 첫 문장을 합성하던 낭비를 없앱니다. 재생 직전 판정은 그대로 한 번 더 합니다.
- 재생 중 출력 장치가 사라지거나 콜백이 멈춰도 재생 스레드가 영원히 기다리지 않습니다. 스트림 오류(`DeviceNotAvailable`·`StreamInvalidated`·`HostUnavailable`)나 클립 길이 + 3초 초과를 실패로 보고, 기존 규칙대로 재생기를 다시 만들어 한 번 재시도합니다.

### 변경

- 데몬 소켓을 `~/Library/Caches/debrief/debrief.sock`에서 `~/Library/Application Support/debrief/debrief.sock`으로 옮깁니다. 캐시 정리 도구가 소켓을 지워 `speak`가 `connect` 오류로 실패하던 문제(2회)를 막습니다. 이전 버전의 장수 MCP 프로세스를 위해 옛 경로에는 새 소켓으로 향하는 심볼릭 링크를 데몬이 실행되는 동안만 둡니다(0.7에서 제거).

## [0.5.0] - 2026-10-29

`brew upgrade sparktype/tap/debrief` 다음 `debrief install`로 적용합니다. Grok은 `/mcps`로 도구를 갱신하고, 집 밖 폴더는 `/hooks-trust`가 필요합니다. Codex는 `debrief doctor`가 안내할 때만 `/hooks`에서 다시 신뢰합니다.

### 추가

- Grok 부작용 훅 `~/.grok/hooks/debrief.json`: SessionStart, UserPromptSubmit, Stop, StopFailure, Notification, PermissionDenied, PreCompact, PostCompact, StopCancelled, SessionEnd. 턴 브리핑 문단은 넣지 않습니다. UserPromptSubmit은 그 세션의 지난 도우미 브리핑만 끊습니다. `StopCancelled`의 `user_interrupt`만 브리핑을 끊습니다. 데몬이 없으면 SessionStart의 `systemMessage`가 `debrief restart`를 안내합니다. 집 밖 폴더는 `/hooks-trust`가 필요하고, 아니면 `debrief doctor`가 `hooks.grok.folder_untrusted`를 냅니다. `GROK_HOOK_EVENT`가 있으면 Claude 출처 훅은 같은 이벤트를 다시 처리하지 않습니다.
- Codex 훅 신뢰: 지금 `hooks.json` 인덱스의 해시가 없거나 다르면 설치와 `debrief doctor`(`hooks.codex.untrusted`)가 `/hooks` 검토를 안내합니다. 해시가 맞으면 그 문장은 없습니다. `enabled = false`는 `hooks.codex.disabled`, `[features] hooks = false`는 `hooks.codex.feature_disabled`입니다. config.toml을 읽지 못하면 `hooks.codex.config_unreadable`이며 신뢰했다고 말하지 않습니다.
- `debrief status`가 모드가 올라간 이유를 말합니다. `speak` 응답에도 그때만 `reason`이 붙습니다. quiet 지침에는 `(mic)`, `(dnd)`, `(dnd, mic)`가 붙습니다.
- 45초를 넘긴 도우미 발화를 버릴 때 완료 효과음을 한 번 냅니다. 결정 대기·다시 듣기·작업 레인은 그대로 조용합니다.
- 설치가 끝나면 “설치가 끝났습니다. 이제 에이전트가 말하면 들려 드립니다.”를 한 번 말합니다. 데몬이나 오디오가 없어도 설치는 성공이고, `install/chime_unavailable`이 남습니다.
- 기본 발음: debrief, Codex, Grok, MCP. 사용자 사전이 있으면 그것이 이기고, 단어 그대로 적으면 기본 읽기를 끕니다. 설정 파일은 바꾸지 않습니다.
- 설치·시작·중지·데몬 실패의 화면 문구를 경어와 안정된 코드로 바꿉니다(`app/command_failed`, `daemon/start_failed`, `daemon/stop_failed`, `daemon/run_failed`). 자세한 원인은 `last-error.json`에 남습니다.

### 변경

- `debrief status --line`은 Claude Code와 Grok Build 상태 표시줄에 쓸 수 있습니다. 한 줄의 내용은 그대로입니다.
- 옵트인 `briefingReminder`의 Grok Stop은 `additionalContext`입니다. Codex는 `decision: block`입니다. 기본값은 여전히 꺼짐입니다.

## [0.4.0] - 2026-10-27

`brew upgrade sparktype/tap/debrief` 다음 `debrief install`로 적용합니다. 훅이 바뀌었으니 Codex는 `/hooks`에서 debrief 훅을 다시 신뢰하고, Claude Code는 새 세션부터 반영됩니다.

### 추가

- Codex 훅에 PreCompact·PostCompact(자동 압축 시작 문구·끝 완료음)와 Interrupt(중단한 턴의 브리핑 끊기)를 배선합니다.
- 데몬 소켓이 응답하지 않으면 Claude·Codex의 SessionStart·UserPromptSubmit 훅이 화면에 `debrief restart` 안내를 띄웁니다(세션당 10분에 한 번, 음소거면 생략).
- 음소거 중이거나 데몬에 전하지 못한 훅 알림(권한 요청·입력 대기·실패 등)을 Claude Code 터미널 데스크톱 알림으로 띄웁니다(Ghostty·Warp는 OSC 777, 그 밖은 OSC 9).
- 옵트인 `briefingReminder`: 에이전트가 말없이 `longTurnSeconds` 넘게 걸린 턴을 끝내려 하면 Stop 훅이 한 번 되돌려 `speak` 브리핑을 요청합니다. 되돌린 뒤에도 말없으면 기존 완료 알림이 나오고, quiet·night·음소거에서는 되돌리지 않습니다.
- `debrief status --line`: 상태 표시줄(Claude Code `statusLine`, claude-hud)용 한 줄. `debrief 꺼짐`·`debrief 음소거`·`debrief normal` 등.
- 옵트인 `permissionRelay`와 `debrief allow|deny [id]`: `claude --dangerously-load-development-channels server:debrief`로 실행한 세션의 도구 승인 요청을 debrief로 중계하고 CLI로 답합니다. Claude Code Channels(research preview)를 씁니다.
- `debrief status`에 `브리핑 리마인더` 설정 줄이 추가됩니다.

### 수정

- 클라이언트가 연결하자마자 닫히면 데몬이 소켓 설정 오류(EINVAL)를 회복 불가로 보고 accept 루프를 끝내던 문제를 고쳤습니다.

### 변경

- MCP stdio 프레임을 한 번의 쓰기로 내보냅니다(권한 중계 알림과 응답이 섞이지 않게).

## [0.3.2] - 2026-10-18

`brew upgrade sparktype/tap/debrief` 다음 `debrief install`로 적용합니다. huggingface.co가 막힌 망이면 `HF_ENDPOINT=https://<미러> debrief install`을 씁니다.

### 추가

- 모델 다운로드가 `HF_ENDPOINT` 미러를 따릅니다(huggingface.co 호스트만 바꾸고 sha256 검증은 그대로).

### 변경

- `model: DownloadFailed`에 실패한 자산 경로·URL·원인이 붙습니다. 기존 파일 복사 실패도 구분해 보여 줍니다.

## [0.3.1] - 2026-10-18

`brew upgrade sparktype/tap/debrief` 다음 `debrief install`로 새 바이너리를 복사하면 데몬도 다시 올라갑니다. 훅·스킬은 바뀌지 않았습니다.

### 추가

- `debrief restart`: 실행 중이어도 데몬을 내렸다가 다시 올립니다(실행 파일·plist·설정은 그대로).

### 변경

- `debrief status`가 버전과 함께 서비스 상태와 설정 토글을 블릿으로 나눠 보여 줍니다.
- 설치 오류 `Io`에 실패 단계와 원인이 붙습니다(예: `Io("hosts: SettingsRootMustBeObject")`).
- launchctl의 중간 메시지(`Boot-out failed`, 교체 중 첫 `Bootstrap failed: 5`)를 숨깁니다. 결과는 debrief 메시지와 종료 코드로 알립니다.

## [0.3.0] - 2026-10-18

바이너리를 교체한 뒤 `debrief stop` 다음 `debrief start`로 데몬을 재시작하세요. Claude·Codex 훅과 스킬은 바뀌지 않아 `install --repair`가 필요 없습니다. Gemini CLI를 쓰려면 `debrief install --gemini`를 실행합니다.

### 추가

- 새 프롬프트를 보내면 같은 세션의 지난 도우미 브리핑을 자동으로 끊습니다(Claude·Codex·Gemini). 결정 대기, 훅 알림, 다른 세션 발화는 그대로 재생합니다. speak의 `session`이 데몬까지 전달됩니다.
- 발음 사전: `config.json`의 `pronunciations`(예: `{"MCP": "엠씨피"}`)로 합성 직전에 단어 단위로 표기를 바꿉니다. 대소문자는 무시하고 긴 항목이 우선입니다. 다시 듣기 기록은 원문을 유지합니다.
- `debrief mic [on|off|toggle]`(옵트인): 다른 앱이 마이크를 쓰는 동안(통화·회의) 유효 모드를 최소 quiet로 올립니다. 녹음하지 않고 사용 여부만 읽습니다(macOS 14.2+). `doctor`에 `mic.readable`·`mic.unreadable`로 표시됩니다.
- Gemini CLI 호스트(옵트인 `debrief install --gemini`): `~/.gemini/settings.json`에 MCP 서버와 훅(SessionStart·BeforeAgent·AfterAgent·Notification·SessionEnd·PreCompress)을 넣습니다. 이후 플래그 없는 `install --repair`와 `uninstall`에도 포함됩니다. 도구 이름은 `mcp_debrief_speak`입니다.

### 변경

- 45초 넘게 대기한 발화는 재생 차례가 와도 버립니다(결정 대기·다시 듣기 제외).
- 재생 전인 서브에이전트 완료 발화가 겹치면 "서브에이전트 작업 N개가 끝났습니다." 한 줄로 합칩니다. 합쳐진 발화의 개별 문장은 재생되지 않습니다.

## [0.2.3] - 2026-10-18

바이너리만 교체하면 됩니다. `debrief stop` 다음 `debrief start`로 데몬을 재시작하세요.

### 변경

- 효과음을 순수 사인파에서 배음(1·2·3배음)과 지수 감쇠를 더한 벨 음색으로 바꿨습니다. 무선 이어폰이 첫 소리를 삼키는 경우를 줄이려고 앞에 0.08초 무음을 두고, 음 사이에 0.1초 간격을 둡니다. 4종의 리듬을 서로 다르게 했습니다(결정 2음 상승, 주의 1음, 실패 3음 하강, 완료 2음 상승). 근거는 The Sonification Handbook 14장(Table 14.2)입니다.

## [0.2.2] - 2026-10-14

바이너리만 교체하면 됩니다. `debrief stop` 다음 `debrief start`로 데몬을 재시작하세요.

### 변경

- `emotion`이 더 이상 속도를 바꾸지 않습니다. 에이전트가 보낸 `speed`를 그대로 씁니다(청취 결과 감정별 속도 변화보다 모델 기본 속도가 자연스러웠습니다).
- 감정 차이를 쉼과 볼륨으로 키웠습니다. 문장 사이 쉼: focused 0.1초, neutral 0.3초, relieved 0.55초, warm 0.7초, concerned 0.8초, tired 1.1초. 볼륨: tired 0.75배, concerned 1.05배. 표현 태그는 그대로입니다.

## [0.2.1] - 2026-10-14

바이너리만 교체하면 됩니다. 업그레이드 후 `debrief stop` 다음 `debrief start`로 데몬을 재시작하세요. 스킬 문구까지 갱신하려면 `debrief install --repair`를 실행합니다(선택).

### 변경

- 발화를 문장 단위로 합성해, 첫 문장을 재생하는 동안 다음 문장을 합성합니다. 첫 소리까지의 시간이 36~57% 줄었습니다(M1 Max 실측 1.13→0.72초 등).
- 중간 문장 합성이 실패하면 이미 재생한 앞 문장은 그대로 두고 오류만 기록합니다(이전에는 아무것도 재생하지 않음).
- mute·모드 판정은 전체 합성 후가 아니라 첫 문장이 준비된 시점에 합니다.

### 추가

- `emotion`이 문장 사이 쉼(focused 0.2초~tired 0.5초, neutral은 기존 0.3초)과 Supertonic 3 표현 태그(relieved `<laugh>`, warm `<breath>`, tired `<sigh>`)를 줍니다. 에이전트가 쓴 `<` `>`는 지워 태그 주입을 막습니다.
- 훅 context, MCP 도구 설명, speak 스킬에 감정 선택 기준(막히거나 실패하면 concerned, 문제가 풀리면 relieved, 긴 작업 뒤 warm)을 안내합니다.

## [0.2.0] - 2026-10-14

업그레이드 후 `debrief install --repair`(또는 `debrief stop` 후 `debrief start`)로 데몬을 재시작하세요. 재시작 전의 구버전 데몬은 `skip`·`replay`에 "지원하지 않습니다"로 답하고, 자동 압축 완료음 요청을 빈 발화로 받아 합성 오류를 한 번 기록할 수 있습니다.

### 변경

- MCP `speak` 성공 응답이 `{"ok":true}`에서 `{"ok":true,"mode":"<유효 모드>"}`로 바뀌었습니다(음소거면 `"muted":true` 추가). `ok`는 그대로입니다.

### 추가

- `debrief replay [n]`·`debrief skip [--all]`: 최근 재생한 발화(최대 10개, 데몬 메모리)를 다시 듣고, 재생 중인 발화를 끊거나 대기열까지 비웁니다. 데몬 소켓에 제어 명령을 더했습니다.
- MCP `speak`의 `intent: "decision"`: 사용자 결정 대기 발화는 결정 효과음과 함께 quiet·night·도우미 꺼짐에서도 요청 볼륨으로 들립니다(음소거만 막음, main 전용). 대기열에서 일반 main보다 앞섭니다.
- 모드 지침: 시작 계열 훅 context에 유효 모드(방해금지 반영)별 행동 규칙을 덧붙이고, `speak` 응답에 `mode`·`muted`를 돌려줍니다.
- 효과음(`earcons`, 기본 켜짐): 결정·주의(권한·입력 대기·자동 모드 거부)·실패(StopFailure)·완료(긴 턴·TaskCompleted·압축 완료). 코드로 만든 사인파입니다(이후 벨 음색으로 변경, 위 Unreleased 참고).
- Claude `PreCompact`·`PostCompact` 훅: 자동 압축 시작은 "컨텍스트를 정리하고 있습니다.", 끝은 완료음만 냅니다. 수동 `/compact`는 알리지 않습니다.

### 제거

- 로컬 판단 모델 `decide` 연동을 제거합니다. 턴 브리핑 침묵 판단, `emotion: "auto"`, subagent→main 승격, 미등록 `agent_type` 자동 분류, `debrief doctor`의 `decide.reachable`·모드 추천이 사라집니다. 미등록 `agent_type`은 `default` 역할 보이스를 쓰고, `emotion: "auto"`는 이제 인자 오류입니다. 기존 설정의 `decideEnabled` 키는 무시됩니다.

### 수정

- `debrief install`이 Codex/Grok `config.toml`의 debrief 블록에서 설치 경로(`command`)만 달라진 경우를 고치지 못하고 사용자 수정으로 보존만 하던 문제. 이전에 debrief가 설치한 기록이 있고 `command` 줄을 빼면 우리 조각과 같다면 낡은 경로로 보고 복구합니다. BEGIN 마커만 사라진 블록도 같은 조건에서 제자리에서 복구합니다. 다른 값을 직접 바꾼 블록과 설치 기록이 없는 외부 `debrief` 테이블은 이전처럼 보존합니다. 이 문제로 `debrief doctor`가 권하는 `install --codex --repair`가 `mcp.codex.stalePath`를 고치지 못했습니다.

## [0.1.3] - 2026-10-04

업그레이드 후 `debrief install --repair`를 한 번 실행해야 새 훅이 호스트 설정에 들어갑니다. `debrief doctor`가 누락된 이벤트를 알려 줍니다.

### 추가

- 훅 고정 문구 알림. 에이전트가 말할 수 없는 순간에 훅이 데몬으로 짧은 문구를 직접 보냅니다(LLM 생성 없음, `lane=work`, `mute`로만 꺼짐). 권한 요청, API 오류로 중단(StopFailure), 입력 대기(Notification `idle_prompt`·`agent_needs_input`, Elicitation), 자동 모드의 도구 호출 거부(PermissionDenied), 에이전트가 말하지 않은 `longTurnSeconds`(기본 60초) 이상 걸린 턴의 완료가 대상입니다. 잦은 유형에는 2~5분 쿨다운이 있습니다.
- 에이전트 팀 알림(TeammateIdle·TaskCompleted). `teamNotices`를 켠 경우에만 동작합니다(기본 꺼짐).
- 멀티 세션 구분. 다른 프로젝트 세션이 30분 안에 활성이면 발화 앞에 프로젝트 이름을 붙입니다(`sessionLabel`, 기본 켜짐). 워크트리 경로는 원래 프로젝트 이름을 씁니다.
- macOS 방해금지 연동 `debrief dnd [on|off|toggle]`(옵트인, 기본 꺼짐). 방해금지가 켜지면 유효 모드를 최소 quiet로 올립니다(night은 유지, 저장된 모드는 그대로).
- `debrief doctor`에 `hooks.<host>.missing`/`complete`(호스트별 훅 이벤트 누락 점검)와 `dnd.readable`/`dnd.unreadable`을 추가했습니다.

### 변경

- 서브에이전트는 사용자에게 브리핑하지 않지만, 작업이 끝나면 `priority=subagent`, `lane=work`로 사실 한 줄을 한 번 말합니다(focus/quiet/night에서는 억제).
- 설치하는 훅 이벤트가 늘었고 호스트별로 나뉩니다. 공통은 SessionStart, UserPromptSubmit, SubagentStart, PermissionRequest, Stop, SessionEnd이고, Claude에는 StopFailure, Notification, Elicitation, PermissionDenied, TeammateIdle, TaskCompleted가 더해집니다. Stop은 완료 알림 판단에만 쓰며 문장 추출은 하지 않습니다.
- 세션 상태(프로젝트·턴 시작·발화 여부)를 `session-state.json`에 보관하고 SessionEnd에서 정리합니다.

### 알려진 한계

- Claude 훅 문서가 일부 잘려 `notification_type`·`error_type` 필드명은 확인하지 못했습니다. 필드가 없으면 해당 알림은 나가지 않습니다(침묵).
- 방해금지가 켜진 상태의 `Assertions.json` 구조는 이 개발 환경에서 직접 관찰하지 못했습니다.

## [0.1.2] - 2026-10-02

### 추가

- 선택적 로컬 판단 모델 `decide`(`jev-style serve`, `http://127.0.0.1:8765`) 연동. 텍스트를 생성하지 않고 확률/선택만 반환하는 보강 전용이며, `decide` 불가·타임아웃·연결 끊김 시 전부 기존 동작으로 즉시 폴백합니다(fail-open). `DebriefConfiguration.decideEnabled`/`decideEndpoint`로 토글(기본 활성화).
  - 미등록 서브에이전트 `agent_type`을 9개 역할 카테고리 중 하나로 자동 분류(정적 매핑에 없을 때만 호출).
  - MCP `speak`의 main+companion 턴 브리핑에 침묵 판단(보고 가치가 낮으면 전송하지 않음)을 추가.
  - `emotion: "auto"` 요청 시 decide가 6개 emotion 중 하나를 선택.
  - subagent priority 사실을 decide가 중요하다고 판단하면 main으로 승격.
  - `debrief doctor`에 `decide.reachable` 상태와 참고용 모드 추천(자동 적용 없음)을 추가.

## [0.1.1] - 2026-10-01

### 수정

- 한국어 합성이 영어 음소에 가깝게 들리던 심각한 버그. Rust 재작성의 유니코드 정규화(NFKD)가 빈 스텁으로 남아 있어, 완성형 한글 음절(가/각/나 등)을 `unicode_indexer.json`이 아는 분해된 자모(초성/중성/종성)로 바꾸지 못했습니다. 그 결과 모든 한글 음절이 무효 토큰(-1)으로 인코딩되어 모델이 음소 정보 없이 추론했습니다. `unicode-normalization` 크레이트로 실제 NFKD 분해를 적용했습니다.

## [0.1.0] - 2026-10-01

### 변경

- Swift 단일 바이너리 구현을 Rust Cargo 워크스페이스(`debrief-core`, `debrief-tts`, `debrief`)로 전면 재작성했습니다. Swift Testing의 모든 테스트 케이스를 1:1로 포팅해 183개 Rust 테스트가 통과하며, 실제 설치된 Supertonic 3 모델로 한국어 합성·재생까지 수동 검증했습니다. ONNX 추론은 `ort` 크레이트, 오디오 재생은 `cpal`을 씁니다. 배포는 Homebrew가 소스를 빌드하지 않고 GitHub Release의 프리빌트 바이너리를 받습니다.
- `debrief install --claude`가 Claude Code MCP를 `~/.claude/settings.json`이 아니라 `~/.claude.json`에 등록합니다. Claude Code는 사용자 범위 MCP 서버를 `~/.claude.json`에서만 읽으므로, 이전 설치가 `settings.json`에 남긴 등록은 더 이상 작동하지 않았습니다. 설치 시 낡은 항목을 자동 이전합니다.

### 수정

- 발화 제출의 ACK 대기 타임아웃을 150ms에서 2초로 늘렸습니다. 서버가 부하로 느릴 때 짧은 타임아웃으로 재시도하면 같은 발화가 두 번 재생될 수 있었습니다.

## [0.0.6] - 2026-09-30

### 추가

- 코드 오너십 안내. 코드를 작성·수정·분석한 턴에서는 턴 브리핑의 "다음 행동"이 사용자가 직접 확인해야 할 핵심(동작 변경, 삭제, 보안·데이터 경로, 에이전트의 가정, 확인·되돌리기 방법)이 되어 인지 부채를 줄입니다. 훅 컨텍스트, `debrief-speak` 스킬, `speak` 도구 설명에 문구를 추가했으며 새 도구나 호출은 없습니다. 사소한 변경과 서브에이전트는 제외하고, 에이전트의 준수는 코드로 강제하지 않습니다.

### 수정

- 추적에서 제외된 `.agents/plugins/marketplace.json`을 읽어 실패하던 `RepositoryCutoverTests`.

## [0.0.5] - 2026-09-30

### 수정

- 0.0.4의 BTM 쓰로틀 회피가 불완전했던 부분. `install`이 `bootstrap` 호출은 건너뛰어도 LaunchAgent plist 파일 자체는 내용이 같아도 매번 다시 썼는데, 파일을 다시 쓰기만 해도 mtime이 바뀌어 macOS Background Task Management가 그 로그인 항목을 재스캔합니다. 반복하면 여전히 BTM의 알림 속도 제한에 걸릴 수 있었습니다. plist 내용이 실제로 바뀌지 않았으면 파일 쓰기 자체를 건너뛰도록 고쳤습니다.

## [0.0.4] - 2026-09-30

### 수정

- `debrief install`을 짧은 시간 안에 반복 실행하면 `launchctl bootstrap`이 `5: Input/output error`로 실패하던 문제. 원인은 launchd 자체가 아니라 macOS Background Task Management(BTM)의 알림 속도 제한(`Exceeded max notifications`)이었습니다 — `install`이 매번 무조건 LaunchAgent를 `bootout` → `bootstrap`으로 재등록했는데, 이 재등록마다 BTM이 로그인 항목을 다시 스캔하고, 짧은 간격으로 반복되면 BTM 스스로 알림을 제한하며 그 상태에서 `bootstrap`이 EIO로 실패했습니다. 실행 파일과 LaunchAgent plist 내용이 이전 설치와 동일하고 데몬이 이미 정상 동작 중이면 재등록 자체를 건너뛰도록 고쳤습니다.

## [0.0.3] - 2026-09-30

### 변경

- 소스 전반에 남아 있던 이전 제품명 `Chorus` 식별자를 `Debrief`로 통일했습니다 (모듈명 `ChorusCore`/`ChorusCLI` → `DebriefCore`/`DebriefCLI`, 타입명 `ChorusPaths`/`ChorusCommand`/`ChorusConfiguration`/`ChorusDaemon`/`ChorusMode`/`ChorusVersion` 등). 사용자 노출 동작 변경은 없습니다.
- `Chorus`·`prompt-recap`이라는 이전 제품명으로 설치된 잔재를 청소하던 레거시 마이그레이션 로직을 제거했습니다. 더 이상 그 이름으로 설치된 사용자가 없고, 리터럴이 현재 `Debrief` 식별자와 겹치는 채로 남아 있으면 오히려 현재 설치를 구버전으로 오인해 지울 위험이 있었습니다.

### 수정

- 리포지토리 소스 루트처럼 우연히 `debrief`라는 이름의 파일이나 디렉터리가 있는 위치에서 `debrief install`을 실행하면 `No such file or directory`로 실패하던 문제. 원인은 실행 파일 자기 경로를 `argv[0]`에서 구했는데, 쉘이 `PATH` 탐색으로 커맨드를 찾아 실행할 때 `argv[0]`은 절대경로가 아니라 사용자가 입력한 문자열 그대로 전달되기 때문입니다. `_NSGetExecutablePath`로 항상 정확한 절대경로를 구하도록 고쳤습니다.

## [0.0.2] - 2026-09-30

### 추가

- 도우미(companion) 목소리가 세션마다 F1–M5 여섯 종 사이를 순환합니다. 같은 세션 ID는 항상 같은 목소리를 유지합니다.
- 코드 리뷰 서브에이전트에는 전용 목소리(M2)를 배정했습니다.
- Homebrew 설치(`sparktype/tap/debrief`)를 정식 설치 경로로 문서화했습니다.

## [0.0.1] - 2026-09-29

### 추가

- Codex·Claude Code·Grok용 로컬 TTS 전용 macOS Apple Silicon 서비스 최초 릴리스.
- 단일 Swift 실행 파일이 Supertonic 3 모델 설치, 헤드리스 `LaunchAgent`, MCP `speak`/`install`, 호스트별 시작 훅·스킬 배선을 전부 담당합니다.
- Homebrew 설치: `brew install sparktype/tap/chorus`, 이후 `chorus install` (0.0.2부터 `debrief`로 개명).

[0.15.0]: https://github.com/sparktype/vox/compare/v0.14.0...v0.15.0
[0.10.0]: https://github.com/sparktype/vox/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/sparktype/vox/compare/v0.8.4...v0.9.0
[0.2.0]: https://github.com/sparktype/vox/compare/v0.1.3...v0.2.0
[0.1.3]: https://github.com/sparktype/vox/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/sparktype/vox/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/sparktype/vox/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/sparktype/vox/compare/v0.0.6...v0.1.0
[0.0.6]: https://github.com/sparktype/vox/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/sparktype/vox/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/sparktype/vox/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/sparktype/vox/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/sparktype/vox/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/sparktype/vox/releases/tag/v0.0.1
