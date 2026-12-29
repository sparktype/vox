// 세션별 도우미 보이스 라운드로빈 — 같은 세션은 같은 보이스를 유지
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionVoiceRotation {
    #[serde(default)]
    pub next: usize,
    #[serde(default)]
    pub sessions: HashMap<String, String>,
    #[serde(default = "SessionVoiceRotation::default_order_of_claims")]
    pub order_of_claims: Vec<String>,
}

impl SessionVoiceRotation {
    pub const ORDER: [&'static str; 8] = [
        "announcer",
        "warm_female",
        "bright_female",
        "calm_female",
        "announcer_male",
        "warm_male",
        "crisp_male",
        "deep_male",
    ];
    pub const RETAINED_SESSION_LIMIT: usize = 128;

    fn default_order_of_claims() -> Vec<String> {
        Vec::new()
    }

    pub fn new() -> Self {
        SessionVoiceRotation {
            next: 0,
            sessions: HashMap::new(),
            order_of_claims: Vec::new(),
        }
    }

    /// `session_id`에 저장된 보이스가 있으면 그걸 돌려주고, 없으면 `ORDER`의 다음 보이스를 할당한다.
    pub fn claim(&mut self, session_id: &str) -> String {
        if let Some(existing) = self.sessions.get(session_id) {
            return existing.clone();
        }
        let voice = Self::ORDER[self.next % Self::ORDER.len()].to_string();
        self.next += 1;
        self.sessions.insert(session_id.to_string(), voice.clone());
        self.order_of_claims.push(session_id.to_string());
        let overflow = self
            .order_of_claims
            .len()
            .saturating_sub(Self::RETAINED_SESSION_LIMIT);
        if overflow > 0 {
            for identifier in self.order_of_claims.drain(0..overflow).collect::<Vec<_>>() {
                self.sessions.remove(&identifier);
            }
        }
        voice
    }
}

impl Default for SessionVoiceRotation {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SessionVoiceError {
    EmptySession,
    LockFailed,
}

/// `SessionVoiceRotation`을 파일로 영속화해 훅·MCP 프로세스가 커서를 공유한다.
pub struct SessionVoiceStore {
    pub url: std::path::PathBuf,
}

impl SessionVoiceStore {
    pub fn new(url: std::path::PathBuf) -> Self {
        SessionVoiceStore { url }
    }

    pub fn claim(&self, session_id: &str) -> Result<String, SessionVoiceError> {
        use std::fs;
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        use std::os::unix::io::AsRawFd;
        use std::sync::atomic::{AtomicU64, Ordering};

        static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

        let identifier = session_id.trim();
        if identifier.is_empty() {
            return Err(SessionVoiceError::EmptySession);
        }

        let directory = self
            .url
            .parent()
            .expect("session voices url must have a parent directory");
        let directory_existed = directory.exists();
        fs::create_dir_all(directory).map_err(|_| SessionVoiceError::LockFailed)?;
        if !directory_existed {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
                .map_err(|_| SessionVoiceError::LockFailed)?;
        } else if directory != std::env::temp_dir() && directory != std::path::Path::new("/tmp") {
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }

        let mut lock_name = self
            .url
            .file_name()
            .expect("session voices url must have a file name")
            .to_os_string();
        lock_name.push(".lock");
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(directory.join(lock_name))
            .map_err(|_| SessionVoiceError::LockFailed)?;

        loop {
            // SAFETY: `lock_file` stays open for the lifetime of this function.
            if unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                break;
            }
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(SessionVoiceError::LockFailed);
        }

        let data = match fs::read(&self.url) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return Err(SessionVoiceError::LockFailed),
        };
        let mut state: SessionVoiceRotation =
            serde_json::from_slice(&data).unwrap_or_else(|_| SessionVoiceRotation::new());
        if let Some(existing) = state.sessions.get(identifier) {
            let voice = existing.clone();
            drop(lock_file);
            return Ok(voice);
        }

        let voice = state.claim(identifier);
        let encoded = serde_json::to_vec(&state).map_err(|_| SessionVoiceError::LockFailed)?;
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = directory.join(format!(".session-voices.{}.{seq}.tmp", std::process::id()));
        let write_result = (|| -> std::io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&encoded)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.url)
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(&temporary);
            drop(lock_file);
            return Err(SessionVoiceError::LockFailed);
        }

        drop(lock_file);
        Ok(voice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice_catalog::VoiceCatalog;

    #[test]
    fn walks_every_voice_then_wraps() {
        let mut state = SessionVoiceRotation::new();
        let mut heard = Vec::new();
        for index in 0..SessionVoiceRotation::ORDER.len() {
            heard.push(state.claim(&format!("session-{index}")));
        }
        assert_eq!(
            heard,
            SessionVoiceRotation::ORDER
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(state.claim("session-wrap"), "announcer");
        let order_set: std::collections::HashSet<_> = SessionVoiceRotation::ORDER
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(
            order_set.is_subset(VoiceCatalog::allowed_voice_ids()),
            "rotated voices must be accepted by VoiceCatalog::allowed_voice_ids()"
        );
    }

    #[test]
    fn same_session_keeps_its_voice() {
        let mut state = SessionVoiceRotation::new();
        assert_eq!(state.claim("alpha"), "announcer");
        assert_eq!(state.claim("beta"), "warm_female");
        assert_eq!(state.claim("alpha"), "announcer");
        assert_eq!(state.claim("gamma"), "bright_female");
    }

    #[test]
    fn store_remembers_across_opens() {
        let dir = tempfile::tempdir().unwrap();
        let url = dir.path().join("sub").join("voices.json");

        let first = SessionVoiceStore::new(url.clone());
        assert_eq!(first.claim("alpha").unwrap(), "announcer");
        let second = SessionVoiceStore::new(url.clone());
        assert_eq!(second.claim("beta").unwrap(), "warm_female");
        assert_eq!(second.claim("alpha").unwrap(), "announcer");

        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(dir.path().join("sub"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&url).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn claim_skips_disk_write_when_session_already_assigned() {
        let dir = tempfile::tempdir().unwrap();
        let url = dir.path().join("voices.json");
        let store = SessionVoiceStore::new(url.clone());

        assert_eq!(store.claim("alpha").unwrap(), "announcer");
        use std::os::unix::fs::MetadataExt;
        let inode_before = std::fs::metadata(&url).unwrap().ino();
        assert_eq!(store.claim("alpha").unwrap(), "announcer");
        let inode_after = std::fs::metadata(&url).unwrap().ino();
        assert_eq!(
            inode_before, inode_after,
            "이미 배정된 세션은 다시 쓰지 않는다"
        );
    }
}
