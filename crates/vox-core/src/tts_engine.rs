// TTS 엔진(Supertonic·Kokoro)별 모델 위치·목소리 목록·목소리 이름 변환

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::runtime_init::{RuntimePaths, BASE_MODEL_REPO, BASE_MODEL_REVISION, MODEL_BYTES};

const READY_MARKER: &str = ".vox-ready";
// Required files in the pinned Kokoro snapshot. Check the hashes once on download.
const KOKORO_FILES: [(&str, u64, &str); 3] = [
    (
        "config.json",
        2351,
        "5abb01e2403b072bf03d04fde160443e209d7a0dad49a423be15196b9b43c17f",
    ),
    (
        "voices/af_heart.safetensors",
        522_320,
        "2c1c733b0e6576c810e268d3e440c21dea4e0f0131a3ba4cfc98d7fe6136d094",
    ),
    (
        "kokoro-v1_0.safetensors",
        327_115_152,
        "4e9ecdf03b8b6cf906070390237feda473dc13327cb8d56a43deaa374c02acd8",
    ),
];
const SUPERTONIC_VOICES: [&str; 10] = ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"];
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TtsEngine {
    #[default]
    Supertonic,
    Kokoro,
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
    /// 모르는 값은 설정 파일 전체를 깨지 않고 supertonic으로 본다.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_name(&String::deserialize(deserializer)?))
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

impl TtsEngine {
    pub const ALL: [TtsEngine; 2] = [TtsEngine::Supertonic, TtsEngine::Kokoro];

    pub fn from_name(name: &str) -> Self {
        match name {
            "kokoro" => TtsEngine::Kokoro,
            _ => TtsEngine::Supertonic,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TtsEngine::Supertonic => "supertonic",
            TtsEngine::Kokoro => "kokoro",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TtsEngine::Supertonic => "Supertonic",
            TtsEngine::Kokoro => "Kokoro",
        }
    }

    pub fn model(self) -> EngineModel {
        match self {
            TtsEngine::Kokoro => EngineModel {
                repo: "mlx-community/Kokoro-82M-bf16",
                revision: "a71e4d38b236d968966a2002c4c895dbd12b1c3c",
                snapshot_bytes: 389_410_807,
            },
            // supertonic 1.3.1 패키지가 고정한 리비전과 같다.
            TtsEngine::Supertonic => EngineModel {
                repo: BASE_MODEL_REPO,
                revision: BASE_MODEL_REVISION,
                snapshot_bytes: 403_513_201,
            },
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
        match self {
            TtsEngine::Supertonic => RuntimePaths::for_home(home).model_directory,
            TtsEngine::Kokoro => home.join(".vox/models/kokoro-82m-bf16"),
        }
    }

    fn marker(self) -> String {
        let model = self.model();
        format!("{}@{}", model.repo, model.revision)
    }

    pub fn model_ready(self, home: &Path) -> bool {
        let directory = self.model_directory(home);
        std::fs::read_to_string(directory.join(READY_MARKER))
            .is_ok_and(|text| text.trim() == self.marker())
            && (self != Self::Kokoro
                || KOKORO_FILES.iter().all(|(name, size, _)| {
                    directory
                        .join(name)
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.len() == *size)
                }))
    }

    pub fn mark_model_ready(self, home: &Path) -> std::io::Result<()> {
        let directory = self.model_directory(home);
        std::fs::create_dir_all(&directory)?;
        if self == Self::Kokoro {
            use sha2::{Digest, Sha256};
            for (name, _, expected) in KOKORO_FILES {
                let mut file = std::fs::File::open(directory.join(name))?;
                let mut hash = Sha256::new();
                std::io::copy(&mut file, &mut hash)?;
                if format!("{:x}", hash.finalize()) != expected {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        format!("Kokoro checksum mismatch: {name}"),
                    ));
                }
            }
        }
        std::fs::write(directory.join(READY_MARKER), self.marker())
    }

    pub fn voices(self) -> &'static [&'static str] {
        match self {
            TtsEngine::Supertonic => &SUPERTONIC_VOICES,
            TtsEngine::Kokoro => &["af_heart"],
        }
    }

    /// 워커에 넘길 supertonic 외 엔진과 모델 폴더. 모델이 준비된 것만(데몬은 내려받지 않는다).
    pub fn ready_extra_engines(home: &Path) -> Vec<(TtsEngine, PathBuf)> {
        Self::ALL
            .into_iter()
            .filter(|engine| *engine != TtsEngine::Supertonic && engine.model_ready(home))
            .map(|engine| (engine, engine.model_directory(home)))
            .collect()
    }

    /// 이 엔진이 받는 목소리 이름으로 바꾼다. 다른 엔진의 이름은 가까운 목소리로, 모르는 이름은 기본 목소리로.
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
        if self == Self::Kokoro {
            return None;
        }
        // 기존 설정과 세션에 저장된 화자 이름도 계속 읽는다.
        Some(match requested.to_ascii_lowercase().as_str() {
            "sohee" | "us_emma" => "F1",
            "serena" | "uk_charlotte" => "F2",
            "vivian" | "us_stella" => "F3",
            "ono_anna" => "F4",
            "ryan" | "us_james" => "M1",
            "aiden" | "uk_george" => "M2",
            "eric" => "M3",
            "dylan" => "M4",
            "uncle_fu" => "M5",
            _ => return None,
        })
    }
}

#[cfg(test)]
pub(crate) fn fixture_ready_kokoro(home: &Path) {
    let directory = TtsEngine::Kokoro.model_directory(home);
    std::fs::create_dir_all(directory.join("voices")).unwrap();
    for (name, size, _) in KOKORO_FILES {
        std::fs::File::create(directory.join(name))
            .unwrap()
            .set_len(size)
            .unwrap();
    }
    std::fs::write(directory.join(READY_MARKER), TtsEngine::Kokoro.marker()).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_serialize_lowercase_and_unknown_falls_back_to_supertonic() {
        assert_eq!(
            serde_json::to_string(&TtsEngine::Kokoro).unwrap(),
            "\"kokoro\""
        );
        let parsed: TtsEngine = serde_json::from_str("\"supertonic\"").unwrap();
        assert_eq!(parsed, TtsEngine::Supertonic);
        assert_eq!(TtsEngine::from_name("nano"), TtsEngine::Supertonic);
        assert_eq!(TtsEngine::from_name("kokoro"), TtsEngine::Kokoro);
        assert_eq!(TtsEngine::Kokoro.resolve_voice("ryan"), "af_heart");
    }

    #[test]
    fn each_engine_has_a_pinned_model_in_its_own_directory() {
        let home = std::path::Path::new("/h");
        let mut directories = std::collections::HashSet::new();
        for engine in TtsEngine::ALL {
            let model = engine.model();
            assert_eq!(model.revision.len(), 40, "{engine:?}");
            assert!(directories.insert(engine.model_directory(home)));
        }
        assert_eq!(
            TtsEngine::Supertonic.model_directory(home),
            crate::runtime_init::RuntimePaths::for_home(home).model_directory
        );
        assert_eq!(
            TtsEngine::Kokoro.model().repo,
            "mlx-community/Kokoro-82M-bf16"
        );
        assert_eq!(TtsEngine::Supertonic.model().repo, "Supertone/supertonic-3");
    }

    #[test]
    fn snapshot_size_and_local_bytes_exclude_metadata() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(TtsEngine::Kokoro.download_size(), "389.4 MB");
        let engine = TtsEngine::Supertonic;
        assert_eq!(engine.download_size(), "403.5 MB");
        assert_eq!(engine.downloaded_bytes(home.path()), 0);
        let root = engine.model_directory(home.path());
        let cache = root.join(".cache/huggingface/download");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("weights.incomplete"), [0; 100]).unwrap();
        std::fs::write(cache.join("weights.metadata"), [0; 50]).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
        engine.mark_model_ready(home.path()).unwrap();
        assert_eq!(engine.downloaded_bytes(home.path()), 102);
    }

    #[test]
    fn model_is_ready_only_with_the_matching_marker() {
        let home = tempfile::tempdir().unwrap();
        assert!(!TtsEngine::Supertonic.model_ready(home.path()));
        TtsEngine::Supertonic.mark_model_ready(home.path()).unwrap();
        assert!(TtsEngine::Supertonic.model_ready(home.path()));
        std::fs::write(
            TtsEngine::Supertonic
                .model_directory(home.path())
                .join(".vox-ready"),
            "other@rev",
        )
        .unwrap();
        assert!(!TtsEngine::Supertonic.model_ready(home.path()));
    }

    #[test]
    fn kokoro_needs_the_voice_and_weights_even_with_a_matching_marker() {
        let home = tempfile::tempdir().unwrap();
        let engine = TtsEngine::Kokoro;
        let directory = engine.model_directory(home.path());
        fixture_ready_kokoro(home.path());
        assert!(engine.model_ready(home.path()));
        assert_eq!(
            TtsEngine::ready_extra_engines(home.path()),
            vec![(engine, directory.clone())]
        );
        std::fs::write(directory.join("voices/af_heart.safetensors"), "").unwrap();
        assert!(!engine.model_ready(home.path()));
    }

    #[test]
    fn base_engine_is_never_an_extra_engine() {
        let home = tempfile::tempdir().unwrap();
        TtsEngine::Supertonic.mark_model_ready(home.path()).unwrap();
        assert!(TtsEngine::ready_extra_engines(home.path()).is_empty());
    }

    #[test]
    fn every_engine_voice_is_an_allowed_voice_id() {
        for engine in TtsEngine::ALL {
            for voice in engine.voices() {
                assert!(
                    crate::voice_catalog::VoiceCatalog::allowed_voice_ids().contains(*voice),
                    "{voice}"
                );
            }
        }
    }

    #[test]
    fn voices_keep_their_own_names_and_map_others() {
        assert_eq!(TtsEngine::Supertonic.resolve_voice("ryan"), "M1");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("m5"), "M5");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("US_Emma"), "F1");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("UK_George"), "M2");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("serena"), "F2");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("unknown"), "F1");
        assert_eq!(TtsEngine::Supertonic.known_voice("unknown"), None);
        assert_eq!(TtsEngine::Supertonic.known_voice("sohee"), Some("F1"));
        for engine in TtsEngine::ALL {
            for voice in engine.voices() {
                assert_eq!(engine.resolve_voice(voice), *voice, "{engine:?}");
            }
        }
    }
}
