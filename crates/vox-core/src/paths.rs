use std::path::{Path, PathBuf};

/// 실행 중인 바이너리의 실제 경로. `argv[0]`는 셸이 `PATH`로 해석한 리터럴 명령일 뿐
/// 절대 경로가 아니므로, 여기서 그걸 쓰면 안 된다.
pub fn current_executable_url() -> PathBuf {
    match std::env::current_exe() {
        Ok(path) => path.canonicalize().unwrap_or(path),
        Err(_) => PathBuf::from("vox"),
    }
}

/// Homebrew가 버전과 무관하게 유지하는 링크. Cellar 경로는 `brew cleanup`에 지워지므로 배선에 쓰지 않는다.
pub const HOMEBREW_EXECUTABLE: &str = "/opt/homebrew/bin/vox";
const HOMEBREW_CELLAR: &str = "/opt/homebrew/Cellar/vox/";

/// 배선할 실행 파일 경로. Homebrew 설치본이면 brew 링크, 아니면(소스 빌드) `~/.local/bin` 복사본.
pub fn executable_url_for(home: &Path, source: &Path) -> PathBuf {
    if source.starts_with(HOMEBREW_CELLAR) || source == Path::new(HOMEBREW_EXECUTABLE) {
        PathBuf::from(HOMEBREW_EXECUTABLE)
    } else {
        home.join(".local/bin/vox")
    }
}

pub struct VoxPaths {
    pub home: PathBuf,
    /// 사용자 설정(`config.json`)과 모델을 두는 곳.
    pub settings_directory: PathBuf,
    pub data_directory: PathBuf,
    pub cache_directory: PathBuf,
    pub config_url: PathBuf,
    pub models_directory: PathBuf,
    /// 사용자 커스텀 참조 음성(`*.wav` 등)을 두는 곳.
    pub voices_directory: PathBuf,
    /// 0.8.3 이하의 설정·모델 위치. install이 `settings_directory`로 옮긴다.
    pub legacy_config_url: PathBuf,
    pub legacy_models_directory: PathBuf,
    /// 캐시 정리 도구에 지워지지 않도록 데이터 디렉터리에 둔다.
    pub socket_url: PathBuf,
    /// 0.5.0 이하가 쓰던 Caches 경로. 이전 버전의 장수 MCP 프로세스가 새 소켓에 닿도록 심볼릭 링크만 둔다.
    /// shortcut: 한시 호환, 0.7 릴리스에서 제거.
    pub legacy_socket_url: PathBuf,
    pub pid_url: PathBuf,
    pub executable_url: PathBuf,
    /// 소스 빌드가 복사하는 위치. Homebrew 설치로 바꾸면 install이 이전 복사본을 정리한다.
    pub local_executable_url: PathBuf,
    pub launch_agent_url: PathBuf,
    pub install_manifest_url: PathBuf,
    pub last_error_url: PathBuf,
    /// 발화별 지연 기록(JSONL).
    pub latency_url: PathBuf,
    /// MLX 워커의 stderr 로그.
    pub worker_log_url: PathBuf,
    pub session_voices_url: PathBuf,
    pub session_state_url: PathBuf,
    /// 세션별 음소거 집합과 CLI가 남긴 대기 요청.
    pub session_mute_url: PathBuf,
    /// 채널 권한 중계의 대기 요청·판정. 캐시 정리에 지워지지 않게 데이터 디렉터리에 둔다.
    pub permissions_directory: PathBuf,
}

impl VoxPaths {
    pub fn for_home(home: &Path) -> Self {
        let data_directory = home.join("Library/Application Support/vox");
        let cache_directory = home.join("Library/Caches/vox");
        let settings_directory = home.join(".vox");
        VoxPaths {
            home: home.to_path_buf(),
            settings_directory: settings_directory.clone(),
            data_directory: data_directory.clone(),
            cache_directory: cache_directory.clone(),
            config_url: settings_directory.join("config.json"),
            models_directory: settings_directory.join("models"),
            voices_directory: settings_directory.join("voices"),
            legacy_config_url: data_directory.join("config.json"),
            legacy_models_directory: data_directory.join("models"),
            socket_url: data_directory.join("vox.sock"),
            legacy_socket_url: cache_directory.join("vox.sock"),
            pid_url: cache_directory.join("daemon.pid"),
            executable_url: executable_url_for(home, &current_executable_url()),
            local_executable_url: home.join(".local/bin/vox"),
            launch_agent_url: home.join("Library/LaunchAgents/com.vox.tts.plist"),
            install_manifest_url: data_directory.join("install-manifest.json"),
            last_error_url: cache_directory.join("last-error.json"),
            latency_url: cache_directory.join("latency.jsonl"),
            worker_log_url: cache_directory.join("worker.log"),
            session_voices_url: data_directory.join("session-voices.json"),
            session_state_url: data_directory.join("session-state.json"),
            session_mute_url: data_directory.join("session-mutes.json"),
            permissions_directory: data_directory.join("permissions"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_under_the_provided_home() {
        let home = PathBuf::from("/Users/example");
        let paths = VoxPaths::for_home(&home);

        assert_eq!(
            paths.data_directory,
            PathBuf::from("/Users/example/Library/Application Support/vox")
        );
        assert_eq!(
            paths.cache_directory,
            PathBuf::from("/Users/example/Library/Caches/vox")
        );
        assert_eq!(
            paths.config_url,
            PathBuf::from("/Users/example/.vox/config.json")
        );
        assert_eq!(
            paths.legacy_config_url,
            PathBuf::from("/Users/example/Library/Application Support/vox/config.json")
        );
        assert_eq!(
            paths.socket_url,
            PathBuf::from("/Users/example/Library/Application Support/vox/vox.sock")
        );
        assert_eq!(
            paths.legacy_socket_url,
            PathBuf::from("/Users/example/Library/Caches/vox/vox.sock")
        );
        assert_eq!(
            paths.launch_agent_url,
            PathBuf::from("/Users/example/Library/LaunchAgents/com.vox.tts.plist")
        );
        assert_eq!(
            paths.pid_url,
            PathBuf::from("/Users/example/Library/Caches/vox/daemon.pid")
        );
        assert_eq!(
            paths.last_error_url,
            PathBuf::from("/Users/example/Library/Caches/vox/last-error.json")
        );
        assert_eq!(
            paths.latency_url,
            PathBuf::from("/Users/example/Library/Caches/vox/latency.jsonl")
        );
        assert_eq!(
            paths.worker_log_url,
            PathBuf::from("/Users/example/Library/Caches/vox/worker.log")
        );
        assert_eq!(
            paths.executable_url,
            PathBuf::from("/Users/example/.local/bin/vox")
        );
        assert_eq!(
            paths.local_executable_url,
            PathBuf::from("/Users/example/.local/bin/vox")
        );
        assert_eq!(
            paths.install_manifest_url,
            PathBuf::from("/Users/example/Library/Application Support/vox/install-manifest.json")
        );
        assert_eq!(
            paths.models_directory,
            PathBuf::from("/Users/example/.vox/models")
        );
        assert_eq!(
            paths.voices_directory,
            PathBuf::from("/Users/example/.vox/voices")
        );
        assert_eq!(
            paths.legacy_models_directory,
            PathBuf::from("/Users/example/Library/Application Support/vox/models")
        );
        assert_eq!(
            paths.session_voices_url,
            PathBuf::from("/Users/example/Library/Application Support/vox/session-voices.json")
        );
        assert_eq!(
            paths.session_state_url,
            PathBuf::from("/Users/example/Library/Application Support/vox/session-state.json")
        );
    }

    #[test]
    fn homebrew_install_is_wired_through_the_stable_brew_link() {
        let home = Path::new("/Users/example");
        assert_eq!(
            executable_url_for(home, Path::new("/opt/homebrew/Cellar/vox/0.8.3/bin/vox")),
            PathBuf::from("/opt/homebrew/bin/vox")
        );
        assert_eq!(
            executable_url_for(home, Path::new(HOMEBREW_EXECUTABLE)),
            PathBuf::from("/opt/homebrew/bin/vox")
        );
        assert_eq!(
            executable_url_for(home, Path::new("/Users/example/src/vox/target/release/vox")),
            PathBuf::from("/Users/example/.local/bin/vox")
        );
    }
}
