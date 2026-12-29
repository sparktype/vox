// VoxCPM2 단일 TTS 엔진: 모델 위치·내장 보이스 프리셋·커스텀 참조 음성 탐색·레거시 별칭 변환

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::paths::VoxPaths;
use crate::runtime_init::{RuntimePaths, BASE_MODEL_REPO, BASE_MODEL_REVISION, MODEL_BYTES};

const READY_MARKER: &str = ".vox-ready";
pub const CUSTOM_VOICE_PREFIX: &str = "custom:";
const CUSTOM_VOICE_EXTENSIONS: [&str; 4] = ["wav", "flac", "mp3", "m4a"];

/// VoxCPM2 내장 Voice Design 보이스 프리셋.
/// 매 청크마다 일관된 화자 정체성 프롬프트를 고정 전달해 문장 간 음색 흔들림을 줄인다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoicePreset {
    pub id: &'static str,
    pub persona_name: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub design_prompt: &'static str,
}

pub const VOXCPM2_PRESETS: [VoicePreset; 8] = [
    VoicePreset {
        id: "announcer",
        persona_name: "연아",
        label: "Announcer",
        description: "Calm female announcer",
        design_prompt: "A calm, articulate female broadcast announcer in her 30s with a clear, warm, and well-paced studio voice",
    },
    VoicePreset {
        id: "warm_female",
        persona_name: "소희",
        label: "Warm Female",
        description: "Warm friendly female",
        design_prompt: "A warm, gentle, friendly young woman with a smooth, natural, and reassuring conversational voice",
    },
    VoicePreset {
        id: "bright_female",
        persona_name: "마리",
        label: "Bright Female",
        description: "Bright lively female",
        design_prompt: "A bright, lively, expressive young woman with a crisp, clear, and cheerful voice",
    },
    VoicePreset {
        id: "calm_female",
        persona_name: "제인",
        label: "Calm Female",
        description: "Composed podcast host",
        design_prompt: "A composed, thoughtful woman in her 30s with a soft, steady, and intelligent podcast host voice",
    },
    VoicePreset {
        id: "announcer_male",
        persona_name: "스티브",
        label: "Male Announcer",
        description: "Calm male announcer",
        design_prompt: "A calm, confident male announcer in his 30s with a clear, resonant, and well-paced broadcast voice",
    },
    VoicePreset {
        id: "warm_male",
        persona_name: "빌",
        label: "Warm Male",
        description: "Relaxed warm male",
        design_prompt: "A warm, steady, approachable man in his 30s with a relaxed and natural conversational voice",
    },
    VoicePreset {
        id: "crisp_male",
        persona_name: "리누스",
        label: "Crisp Male",
        description: "Crisp decisive male",
        design_prompt: "A crisp, articulate, decisive male speaker with a clean, focused, and energetic studio voice",
    },
    VoicePreset {
        id: "deep_male",
        persona_name: "팀",
        label: "Deep Male",
        description: "Deep calm narrator",
        design_prompt: "A deep, resonant, calm male narrator with a steady, grounded, and unhurried voice",
    },
];

pub const VOXCPM2_VOICES: [&str; 8] = [
    "announcer",
    "warm_female",
    "bright_female",
    "calm_female",
    "announcer_male",
    "warm_male",
    "crisp_male",
    "deep_male",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TtsEngine {
    #[default]
    VoxCpm2,
}

/// 내려받을 모델 저장소와 고정 리비전.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineModel {
    pub repo: &'static str,
    pub revision: &'static str,
    /// Sum of siblings[].size from the Hugging Face revision API (?blobs=true).
    /// Update with the pinned revision. This excludes runtime and cache space.
    pub snapshot_bytes: u64,
}

impl<'de> Deserialize<'de> for TtsEngine {
    /// 이전 설정 파일(supertonic·kokoro·qwen·ming 등)을 포함한 모든 값을 VoxCPM2로 매끄럽게 전환한다.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let _ = String::deserialize(deserializer)?;
        Ok(TtsEngine::VoxCpm2)
    }
}

pub fn format_bytes(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} B"),
        1_000..=999_999 => format!("{:.1} KB", bytes as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

/// `custom:<stem>` 형식의 안전한 커스텀 참조 음성 ID인지 검증한다(경로 이탈 차단).
pub fn is_valid_custom_voice_id(voice: &str) -> bool {
    let Some(stem) = voice.strip_prefix(CUSTOM_VOICE_PREFIX) else {
        return false;
    };
    !stem.is_empty()
        && stem.len() <= 64
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// `~/.vox/voices/`에서 사용자가 넣은 참조 음성 파일(`.wav`, `.flac`, `.mp3`, `.m4a`)을 찾는다.
/// 반환값은 `custom:<파일명(확장자 제외)>` 목록이며 사전순으로 정렬된다.
pub fn discover_custom_voices(home: &Path) -> Vec<String> {
    let dir = VoxPaths::for_home(home).voices_directory;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !CUSTOM_VOICE_EXTENSIONS
            .iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let id = format!("{CUSTOM_VOICE_PREFIX}{stem}");
        if is_valid_custom_voice_id(&id) {
            found.push(id);
        }
    }
    found.sort();
    found.dedup();
    found
}

/// 보이스 ID(`custom:<stem>`) 또는 설정의 `referenceAudio` 경로를 실제 존재하는 로컬 파일 경로로 해석한다.
pub fn resolve_reference_audio(
    home: &Path,
    voice: &str,
    configured_reference: Option<&str>,
) -> Option<PathBuf> {
    if is_valid_custom_voice_id(voice) {
        let stem = voice.strip_prefix(CUSTOM_VOICE_PREFIX)?;
        let dir = VoxPaths::for_home(home).voices_directory;
        for ext in CUSTOM_VOICE_EXTENSIONS {
            let candidate = dir.join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let raw = configured_reference.map(str::trim).filter(|s| !s.is_empty())?;
    let path = if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        let direct = PathBuf::from(raw);
        if direct.is_absolute() {
            direct
        } else {
            VoxPaths::for_home(home).voices_directory.join(direct)
        }
    };
    path.is_file().then_some(path)
}

impl TtsEngine {
    pub const ALL: [TtsEngine; 1] = [TtsEngine::VoxCpm2];

    pub fn from_name(_name: &str) -> Self {
        TtsEngine::VoxCpm2
    }

    pub fn as_str(self) -> &'static str {
        "voxcpm2"
    }

    pub fn label(self) -> &'static str {
        "VoxCPM2"
    }

    pub fn model(self) -> EngineModel {
        EngineModel {
            repo: BASE_MODEL_REPO,
            revision: BASE_MODEL_REVISION,
            snapshot_bytes: 3_226_617_581,
        }
    }

    pub fn download_size(self) -> String {
        format_bytes(self.model().snapshot_bytes)
    }

    /// Count model files and in-flight Hub files, excluding metadata and symlinks.
    pub fn downloaded_bytes(self, home: &Path) -> u64 {
        fn count(dir: &Path, cache: bool) -> u64 {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return 0;
            };
            let mut total = 0u64;
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                let bytes = if kind.is_dir() {
                    count(&path, cache || entry.file_name() == ".cache")
                } else if kind.is_file()
                    && entry.file_name() != READY_MARKER
                    && (!cache || path.extension().is_some_and(|ext| ext == "incomplete"))
                {
                    entry.metadata().map_or(0, |meta| meta.len())
                } else {
                    0
                };
                total = total.saturating_add(bytes);
            }
            total
        }
        count(&self.model_directory(home), false).min(self.model().snapshot_bytes)
    }

    /// 내려받기 전 디스크 여유 확인에 쓰는 대략의 크기.
    pub fn model_bytes(self) -> u64 {
        MODEL_BYTES
    }

    pub fn model_directory(self, home: &Path) -> PathBuf {
        RuntimePaths::for_home(home).model_directory
    }

    fn marker(self) -> String {
        let model = self.model();
        format!("{}@{}", model.repo, model.revision)
    }

    pub fn model_ready(self, home: &Path) -> bool {
        let directory = self.model_directory(home);
        std::fs::read_to_string(directory.join(READY_MARKER))
            .is_ok_and(|text| text.trim() == self.marker())
            && directory.join("config.json").is_file()
            && directory
                .join("model.safetensors")
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
    }

    pub fn mark_model_ready(self, home: &Path) -> std::io::Result<()> {
        let directory = self.model_directory(home);
        std::fs::create_dir_all(&directory)?;
        std::fs::write(directory.join(READY_MARKER), self.marker())
    }

    pub fn voices(self) -> &'static [&'static str] {
        &VOXCPM2_VOICES
    }

    pub fn preset(voice: &str) -> &'static VoicePreset {
        let resolved = TtsEngine::VoxCpm2.resolve_voice(voice);
        VOXCPM2_PRESETS
            .iter()
            .find(|preset| preset.id == resolved)
            .unwrap_or(&VOXCPM2_PRESETS[0])
    }

    /// 단일 엔진이므로 추가 엔진 폴더는 없다.
    pub fn ready_extra_engines(_home: &Path) -> Vec<(TtsEngine, PathBuf)> {
        Vec::new()
    }

    /// 이 엔진이 받는 목소리 이름으로 바꾼다. 레거시 별칭은 가까운 프리셋으로, 모르는 이름은 기본 프리셋(`announcer`)으로.
    pub fn resolve_voice(self, requested: &str) -> &'static str {
        self.known_voice(requested).unwrap_or(self.voices()[0])
    }

    pub fn known_voice(self, requested: &str) -> Option<&'static str> {
        let requested = requested.trim();
        if let Some(voice) = self
            .voices()
            .iter()
            .find(|v| v.eq_ignore_ascii_case(requested))
        {
            return Some(voice);
        }
        // 기존 설정·세션·MCP 호출자(Supertonic·Qwen·Kokoro·Ming)와 하위 호환을 유지한다.
        Some(match requested.to_ascii_lowercase().as_str() {
            "f1" | "sohee" | "us_emma" | "af_heart" => "announcer",
            "f2" | "serena" | "uk_charlotte" => "bright_female",
            "f3" | "vivian" | "us_stella" => "calm_female",
            "f4" | "ono_anna" => "warm_female",
            "f5" => "calm_female",
            "m1" | "ryan" | "us_james" => "announcer_male",
            "m2" | "aiden" | "uk_george" => "warm_male",
            "m3" | "eric" => "crisp_male",
            "m4" | "dylan" => "crisp_male",
            "m5" | "uncle_fu" => "deep_male",
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voxcpm2_serializes_lowercase_and_legacy_names_migrate_cleanly() {
        assert_eq!(
            serde_json::to_string(&TtsEngine::VoxCpm2).unwrap(),
            "\"voxcpm2\""
        );
        for legacy in ["\"supertonic\"", "\"kokoro\"", "\"qwen\"", "\"ming\"", "\"voxcpm2\""] {
            let parsed: TtsEngine = serde_json::from_str(legacy).unwrap();
            assert_eq!(parsed, TtsEngine::VoxCpm2);
        }
        assert_eq!(TtsEngine::from_name("supertonic"), TtsEngine::VoxCpm2);
        assert_eq!(TtsEngine::from_name("kokoro"), TtsEngine::VoxCpm2);
        assert_eq!(TtsEngine::from_name("voxcpm2"), TtsEngine::VoxCpm2);
    }

    #[test]
    fn voxcpm2_has_pinned_model_and_expected_directory() {
        let home = std::path::Path::new("/h");
        let model = TtsEngine::VoxCpm2.model();
        assert_eq!(model.repo, "mlx-community/VoxCPM2-8bit");
        assert_eq!(model.revision.len(), 40);
        assert_eq!(TtsEngine::VoxCpm2.download_size(), "3.23 GB");
        assert_eq!(
            TtsEngine::VoxCpm2.model_directory(home),
            crate::runtime_init::RuntimePaths::for_home(home).model_directory
        );
    }

    #[test]
    fn snapshot_size_and_local_bytes_exclude_metadata() {
        let home = tempfile::tempdir().unwrap();
        let engine = TtsEngine::VoxCpm2;
        assert_eq!(engine.downloaded_bytes(home.path()), 0);
        let root = engine.model_directory(home.path());
        let cache = root.join(".cache/huggingface/download");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("weights.incomplete"), [0; 100]).unwrap();
        std::fs::write(cache.join("weights.metadata"), [0; 50]).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        std::fs::write(root.join("model.safetensors"), [1u8; 8]).unwrap();
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
        engine.mark_model_ready(home.path()).unwrap();
        assert_eq!(engine.downloaded_bytes(home.path()), 110);
    }

    #[test]
    fn model_is_ready_only_with_marker_config_and_weights() {
        let home = tempfile::tempdir().unwrap();
        let engine = TtsEngine::VoxCpm2;
        let dir = engine.model_directory(home.path());
        assert!(!engine.model_ready(home.path()));
        engine.mark_model_ready(home.path()).unwrap();
        assert!(!engine.model_ready(home.path()), "config·가중치 파일이 있어야 한다");
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        assert!(!engine.model_ready(home.path()), "model.safetensors가 비어 있으면 안 된다");
        std::fs::write(dir.join("model.safetensors"), [1u8; 4]).unwrap();
        assert!(engine.model_ready(home.path()));
        std::fs::write(dir.join(".vox-ready"), "other@rev").unwrap();
        assert!(!engine.model_ready(home.path()));
    }

    #[test]
    fn every_preset_voice_is_allowed_and_legacy_aliases_map() {
        for preset in VOXCPM2_PRESETS {
            assert!(
                crate::voice_catalog::VoiceCatalog::allowed_voice_ids().contains(preset.id),
                "{}",
                preset.id
            );
            assert_eq!(TtsEngine::VoxCpm2.resolve_voice(preset.id), preset.id);
            assert!(!preset.design_prompt.is_empty());
        }
        assert_eq!(TtsEngine::VoxCpm2.resolve_voice("F1"), "announcer");
        assert_eq!(TtsEngine::VoxCpm2.resolve_voice("af_heart"), "announcer");
        assert_eq!(TtsEngine::VoxCpm2.resolve_voice("ryan"), "announcer_male");
        assert_eq!(TtsEngine::VoxCpm2.resolve_voice("M5"), "deep_male");
        assert_eq!(TtsEngine::VoxCpm2.resolve_voice("unknown"), "announcer");
        assert_eq!(TtsEngine::VoxCpm2.known_voice("unknown"), None);
    }

    #[test]
    fn custom_reference_voices_are_discovered_and_validated_safely() {
        let home = tempfile::tempdir().unwrap();
        let voices_dir = VoxPaths::for_home(home.path()).voices_directory;
        std::fs::create_dir_all(&voices_dir).unwrap();
        std::fs::write(voices_dir.join("anchor_ko.wav"), b"RIFF").unwrap();
        std::fs::write(voices_dir.join("studio-narrator.flac"), b"fLaC").unwrap();
        std::fs::write(voices_dir.join("notes.txt"), b"ignore").unwrap();
        std::fs::write(voices_dir.join("bad name.wav"), b"ignore").unwrap();

        assert_eq!(
            discover_custom_voices(home.path()),
            vec!["custom:anchor_ko", "custom:studio-narrator"]
        );
        assert_eq!(
            resolve_reference_audio(home.path(), "custom:anchor_ko", None),
            Some(voices_dir.join("anchor_ko.wav"))
        );
        assert_eq!(
            resolve_reference_audio(home.path(), "custom:../etc/passwd", None),
            None
        );
        assert!(!is_valid_custom_voice_id("custom:../escape"));
        assert!(!is_valid_custom_voice_id("custom:"));
        assert!(is_valid_custom_voice_id("custom:my_voice-01"));

        // 명시적 설정 경로(상대·홈·절대)도 해석한다.
        assert_eq!(
            resolve_reference_audio(home.path(), "announcer", Some("anchor_ko.wav")),
            Some(voices_dir.join("anchor_ko.wav"))
        );
        assert_eq!(
            resolve_reference_audio(
                home.path(),
                "announcer",
                Some("~/.vox/voices/studio-narrator.flac")
            ),
            Some(voices_dir.join("studio-narrator.flac"))
        );
    }
}
