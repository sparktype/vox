// 데몬/모델/호스트 설정 상태를 모아 `vox status`/`vox doctor`에 보여주는 진단
use crate::configuration::{VoxConfiguration, VoxMode};
use crate::hook_event::HostSource;
use crate::host_mcp_status::{HostMcpProbe, HostMcpStatus};
use crate::install_manifest::{AtomicInstallerFile, InstallManifest, InstallerDigest};
use crate::paths::VoxPaths;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonProcessState {
    Missing,
    Running,
    Stale,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    On,
    Off,
    Warning { running: bool },
}

impl ServiceState {
    pub fn is_running(self) -> bool {
        matches!(self, Self::On | Self::Warning { running: true })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusSnapshot {
    pub mode: VoxMode,
    pub muted: bool,
    pub companion_enabled: bool,
    pub process: DaemonProcessState,
    pub socket_present: bool,
    /// 소켓 파일이 있고 실제로 연결도 되는지. 파일만 남은 죽은 소켓은 false.
    pub socket_reachable: bool,
    /// 디스크 위 MLX 런타임(venv·워커·잠금·모델)이 모두 준비됐는지. 핸드셰이크는 하지 않는다.
    pub runtime_healthy: bool,
    pub launch_agent_installed: bool,
    pub host_settings_readable: std::collections::HashMap<&'static str, bool>,
    pub owned_hook_count: usize,
    pub owned_skill_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticFinding {
    pub code: String,
    pub ok: bool,
    pub recovery: Option<String>,
}

impl DiagnosticFinding {
    /// `vox doctor`용 짧은 한국어 한 줄.
    pub fn summary_line(&self) -> String {
        // 정상이면서 안내문이 있으면 문제로 세지 않는 정보성 항목이다.
        let status = match (self.ok, &self.recovery) {
            (true, Some(_)) => "안내",
            (true, None) => "정상",
            (false, _) => "문제",
        };
        if let Some(recovery) = &self.recovery {
            return format!("[{status}] {} — {recovery}", self.code);
        }
        format!("[{status}] {}", self.code)
    }
}

fn directory_size(path: &Path) -> u64 {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => directory_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurrentError {
    pub timestamp: String,
    pub component: String,
    pub code: String,
    pub message: String,
}

impl CurrentError {
    pub const MAXIMUM_MESSAGE_LENGTH: usize = 160;
}

pub struct Diagnostics<'a> {
    paths: VoxPaths,
    codex_paths: crate::CodexPaths,
    process_exists: Box<dyn Fn(i32) -> bool + 'a>,
    socket_probe: Box<dyn Fn(&Path) -> bool + 'a>,
}

/// `~/.grok/trusted_folders.toml`의 `[folders."/abs"] trusted = true`. 파일이 없으면 None.
fn folder_is_trusted(trusted_folders: &Path, cwd: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(trusted_folders).ok()?;
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let Some(folders) = doc.get("folders").and_then(|item| item.as_table_like()) else {
        return Some(false);
    };
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    for (folder, entry) in folders.iter() {
        let folder_path = Path::new(folder);
        let folder_canon = folder_path
            .canonicalize()
            .unwrap_or_else(|_| folder_path.to_path_buf());
        if folder_canon == cwd || folder_path == cwd {
            let trusted = entry
                .as_table_like()
                .and_then(|table| table.get("trusted"))
                .and_then(|item| item.as_bool())
                == Some(true);
            return Some(trusted);
        }
    }
    Some(false)
}

/// 설치본이 지금 실행 중인 바이너리 및 마지막 `install` 기록과 같은지 본다. brew upgrade 뒤 `install`을
/// 잊으면 LaunchAgent·훅·MCP는 옛 상태에 남는다. 설치본이 없으면 None(다른 진단이 다룬다).
fn installed_binary_finding(
    installed: &Path,
    running: &Path,
    manifest: Option<&InstallManifest>,
) -> Option<DiagnosticFinding> {
    let installed_bytes = std::fs::read(installed).ok()?;
    let same_as_running = running.canonicalize().ok() == installed.canonicalize().ok()
        || std::fs::read(running).is_ok_and(|bytes| bytes == installed_bytes);
    if !same_as_running {
        return Some(DiagnosticFinding {
            code: "install.binary_stale".to_string(),
            ok: false,
            recovery: Some(format!(
                "설치본({})이 지금 실행한 vox와 다릅니다. 이 실행 파일로 `vox install --repair`를 실행해 주세요.",
                installed.display()
            )),
        });
    }
    if let Some(recorded) = manifest.and_then(|m| {
        m.runtime_files
            .iter()
            .find(|f| Path::new(&f.path) == installed)
    }) {
        if InstallerDigest::data(&installed_bytes) != recorded.sha256 {
            return Some(DiagnosticFinding {
                code: "install.binary_stale".to_string(),
                ok: false,
                recovery: Some(format!(
                    "설치본({})이 마지막 install 이후 변경되었습니다. `vox install --repair`를 실행해 주세요.",
                    installed.display()
                )),
            });
        }
    }
    Some(DiagnosticFinding {
        code: "install.binary_current".to_string(),
        ok: true,
        recovery: None,
    })
}

impl<'a> Diagnostics<'a> {
    pub fn new(home: &Path) -> Self {
        Self::with_checks(home, Self::live_process_exists, Self::live_socket_probe)
    }

    /// 소켓 연결 검사는 파일이 있으면 응답하는 것으로 본다(검사 주입이 필요 없는 테스트용).
    pub fn with_process_check(home: &Path, process_exists: impl Fn(i32) -> bool + 'a) -> Self {
        Self::with_checks(home, process_exists, |_| true)
    }

    pub fn with_checks(
        home: &Path,
        process_exists: impl Fn(i32) -> bool + 'a,
        socket_probe: impl Fn(&Path) -> bool + 'a,
    ) -> Self {
        Diagnostics {
            paths: VoxPaths::for_home(home),
            codex_paths: crate::CodexPaths::for_home(home),
            process_exists: Box::new(process_exists),
            socket_probe: Box::new(socket_probe),
        }
    }

    pub fn with_codex_paths(mut self, paths: crate::CodexPaths) -> Self {
        self.codex_paths = paths;
        self
    }

    /// 데몬 소켓에 실제로 연결해 본다. 연결만 되면 충분하다.
    fn live_socket_probe(socket: &Path) -> bool {
        std::os::unix::net::UnixStream::connect(socket).is_ok()
    }

    pub fn status(&self) -> StatusSnapshot {
        let configuration = VoxConfiguration::load(&self.paths.config_url);
        let manifest = InstallManifest::load(&self.paths.install_manifest_url).unwrap_or_default();
        self.status_with(&configuration, &manifest)
    }

    fn status_with(
        &self,
        configuration: &VoxConfiguration,
        manifest: &InstallManifest,
    ) -> StatusSnapshot {
        let process = self.process_state();
        let runtime_healthy = crate::runtime_init::RuntimeState::inspect(
            &crate::runtime_init::RuntimePaths::for_home(&self.paths.home),
        )
        .healthy();

        let mut host_settings_readable = std::collections::HashMap::new();
        host_settings_readable.insert(
            "codex",
            Self::settings_readable(&self.codex_paths.hooks_url)
                && Self::settings_readable_toml(&self.codex_paths.config_url),
        );
        host_settings_readable.insert(
            "claude",
            Self::settings_readable(&self.paths.home.join(".claude/settings.json")),
        );
        host_settings_readable.insert(
            "grok",
            Self::settings_readable_toml(&self.paths.home.join(".grok/config.toml")),
        );
        host_settings_readable.insert(
            "gemini",
            Self::settings_readable(&self.paths.home.join(".gemini/settings.json")),
        );

        let socket_present = self.paths.socket_url.exists();
        StatusSnapshot {
            mode: configuration.mode,
            muted: configuration.muted,
            companion_enabled: configuration.companion_enabled,
            process,
            socket_present,
            socket_reachable: socket_present && (self.socket_probe)(&self.paths.socket_url),
            runtime_healthy,
            launch_agent_installed: self.paths.launch_agent_url.exists(),
            host_settings_readable,
            owned_hook_count: manifest.hooks.len(),
            owned_skill_count: manifest
                .files
                .iter()
                .filter(|file| !file.path.starts_with("mcp:"))
                .count(),
        }
    }

    /// CLI `vox status` 출력줄. 데몬이 꺼져 있어도 0으로 종료한다.
    pub fn status_text(&self) -> String {
        let configuration = VoxConfiguration::load(&self.paths.config_url);
        let manifest = InstallManifest::load(&self.paths.install_manifest_url).unwrap_or_default();
        let snapshot = self.status_with(&configuration, &manifest);
        let process = Self::process_label(snapshot.process);
        // 방해금지·마이크 연동으로 지금 올라가 있는 모드는 이유와 함께 보인다.
        let dnd_active = configuration.dnd_sync
            && crate::macos_dnd::MacosDnd::is_active(&self.paths.home).unwrap_or(false);
        let mic_in_use =
            configuration.mic_sync && crate::macos_mic::MacosMic::is_in_use().unwrap_or(false);
        let (effective_configuration, restriction) =
            configuration.effective_with_reason(dnd_active, mic_in_use);
        let effective = effective_configuration.mode;
        let mode = match restriction {
            Some(reason) => format!(
                "{} (지금 {}입니다. {})",
                snapshot.mode.as_str(),
                effective.as_str(),
                reason.sentence()
            ),
            None if effective == snapshot.mode => snapshot.mode.as_str().to_string(),
            None => format!("{} (지금 {})", snapshot.mode.as_str(), effective.as_str()),
        };
        let on_off = |on: bool| if on { "켜짐" } else { "꺼짐" };
        let long_turn = match configuration.long_turn_seconds {
            0 => "꺼짐".to_string(),
            seconds => format!("{seconds}초"),
        };
        let service = [
            ("프로세스", process.to_string()),
            (
                "소켓",
                if !snapshot.socket_present {
                    "없음"
                } else if snapshot.socket_reachable {
                    "있음"
                } else {
                    "응답 없음"
                }
                .to_string(),
            ),
            (
                "음성 런타임",
                if snapshot.runtime_healthy {
                    "준비됨"
                } else {
                    "준비 안 됨 — `vox init`을 실행해 주세요"
                }
                .to_string(),
            ),
            (
                "LaunchAgent",
                if snapshot.launch_agent_installed {
                    "설치됨"
                } else {
                    "없음"
                }
                .to_string(),
            ),
            (
                "첫 소리 지연",
                crate::latency_log::LatencyLog::status_value(&self.paths.latency_url),
            ),
        ];
        let settings = [
            ("음소거", on_off(snapshot.muted).to_string()),
            ("모드", mode),
            (
                "도우미 음성",
                on_off(snapshot.companion_enabled).to_string(),
            ),
            ("효과음", on_off(configuration.earcons).to_string()),
            ("방해금지 연동", on_off(configuration.dnd_sync).to_string()),
            ("마이크 연동", on_off(configuration.mic_sync).to_string()),
            (
                "브리핑",
                format!(
                    "{} · 시작 {} · 압축 후 {} · 진행 {}",
                    configuration.briefing_style,
                    if !configuration.briefing_start {
                        "꺼짐"
                    } else if configuration.briefing_start_always {
                        "매번"
                    } else {
                        "복잡한 작업"
                    },
                    on_off(configuration.briefing_resume),
                    match configuration.progress_interval_seconds {
                        0 => on_off(false).to_string(),
                        seconds => format!("{seconds}초"),
                    }
                ),
            ),
            (
                "영어 학습",
                format!(
                    "{} · 용어 {} · 반복 {} · 영한 {} · 쉼 {}ms",
                    configuration.english_level,
                    on_off(configuration.english_terms),
                    on_off(configuration.english_repeat),
                    on_off(configuration.english_bilingual),
                    configuration.shadowing_ms.min(5000)
                ),
            ),
            (
                "도우미 목소리",
                format!(
                    "{} · {}",
                    configuration.korean_engine.label(),
                    configuration
                        .fixed_companion_voice()
                        .unwrap_or_else(|| "세션마다 순환".into())
                ),
            ),
            (
                "영어 음성",
                format!(
                    "{} · {}",
                    configuration.english_engine.label(),
                    configuration.english_voice
                ),
            ),
            (
                "영어 듣기",
                if configuration.english {
                    format!("켜짐 (빠르기 {})", configuration.english_speed)
                } else {
                    on_off(false).to_string()
                },
            ),
            (
                "세션 레이블",
                on_off(configuration.session_label).to_string(),
            ),
            ("팀 알림", on_off(configuration.team_notices).to_string()),
            ("긴 턴 완료 알림", long_turn),
            (
                "브리핑 리마인더",
                on_off(configuration.briefing_reminder).to_string(),
            ),
        ];
        // 항목 이름은 한글과 ASCII만 사용한다. 한글은 터미널에서 두 칸을 차지한다.
        let width = |label: &str| {
            label
                .chars()
                .map(|c| if c.is_ascii() { 1 } else { 2 })
                .sum::<usize>()
        };
        let rows = |items: &[(&str, String)]| {
            let widest = items
                .iter()
                .map(|(label, _)| width(label))
                .max()
                .unwrap_or(0);
            items
                .iter()
                .map(|(label, value)| {
                    format!("  {label}{}  {value}", " ".repeat(widest - width(label)))
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        format!(
            "vox {}\n\n서비스\n{}\n\n설정\n{}",
            crate::vox_version::VoxVersion::CURRENT,
            rows(&service),
            rows(&settings)
        )
    }

    /// 상태 표시줄용 한 줄(`vox status --line`). 데몬 연결 여부는 호출자가 소켓으로 확인해 넘긴다.
    fn process_label(process: DaemonProcessState) -> &'static str {
        match process {
            DaemonProcessState::Running => "실행 중",
            DaemonProcessState::Missing => "없음",
            DaemonProcessState::Stale => "오래된 pid",
            DaemonProcessState::Invalid => "잘못된 pid",
        }
    }

    /// 설정에서 고른 기본 모델 외 엔진(중복 없이).
    fn selected_extra_engines(
        configuration: &VoxConfiguration,
    ) -> Vec<crate::tts_engine::TtsEngine> {
        let mut engines = vec![configuration.korean_engine, configuration.english_engine];
        engines.dedup();
        engines.retain(|engine| *engine != crate::tts_engine::TtsEngine::Supertonic);
        engines
    }

    /// `vox ui` 상태 박스 줄: 데몬, 모델(저장소·준비 여부), 첫 소리 지연.
    pub fn service_rows(&self) -> Vec<(&'static str, String)> {
        self.service_state_and_rows(None).1
    }

    pub fn service_state_and_rows(
        &self,
        active: Option<crate::tts_engine::TtsEngine>,
    ) -> (ServiceState, Vec<(&'static str, String)>) {
        let configuration = VoxConfiguration::load(&self.paths.config_url);
        let manifest = InstallManifest::load(&self.paths.install_manifest_url).unwrap_or_default();
        let snapshot = self.status_with(&configuration, &manifest);
        let state = match (
            snapshot.process,
            snapshot.socket_present,
            snapshot.socket_reachable,
        ) {
            (DaemonProcessState::Running, true, true) => ServiceState::On,
            (DaemonProcessState::Missing, false, false) => ServiceState::Off,
            _ => ServiceState::Warning {
                running: snapshot.process == DaemonProcessState::Running
                    || snapshot.socket_reachable,
            },
        };
        let process = match snapshot.process {
            DaemonProcessState::Running => "Running",
            DaemonProcessState::Missing => "Stopped",
            DaemonProcessState::Stale => "Stale PID",
            DaemonProcessState::Invalid => "Invalid PID",
        };
        let socket = if !snapshot.socket_present {
            "No socket"
        } else if snapshot.socket_reachable {
            "Socket OK"
        } else {
            "Socket unresponsive"
        };
        let model = |engine: crate::tts_engine::TtsEngine| {
            let status = if active == Some(engine) {
                "Downloading"
            } else if !engine.model_ready(&self.paths.home) {
                "Not downloaded"
            } else if !snapshot.runtime_healthy {
                "Setup needed"
            } else {
                "Ready"
            };
            format!("{} · {status} · {}", engine.label(), engine.download_size())
        };
        let rows = vec![
            ("Daemon", format!("{process} · {socket}")),
            ("Korean model", model(configuration.korean_engine)),
            ("English model", model(configuration.english_engine)),
            (
                "First audio",
                crate::latency_log::LatencyLog::read_summary(&self.paths.latency_url)
                    .map(|(p50, p95, n)| {
                        format!(
                            "p50 {:.1}s · p95 {:.1}s (n={n})",
                            p50 as f64 / 1000.0,
                            p95 as f64 / 1000.0
                        )
                    })
                    .unwrap_or_else(|| "No samples".into()),
            ),
        ];
        (state, rows)
    }

    pub fn status_line(&self, daemon_reachable: bool) -> String {
        let effective = VoxConfiguration::load_effective(&self.paths.config_url, &self.paths.home);
        if !daemon_reachable {
            // 런타임이 없으면 데몬은 파킹만 해 소켓이 없다. 꺼짐이 아니라 `vox init`이 필요한 상태다.
            let runtime = crate::runtime_init::RuntimeState::inspect(
                &crate::runtime_init::RuntimePaths::for_home(&self.paths.home),
            );
            return if runtime.healthy() {
                "vox 꺼짐"
            } else {
                "vox init 필요"
            }
            .to_string();
        }
        if effective.muted {
            return "vox 음소거".to_string();
        }
        let mut line = format!("vox {}", effective.mode.as_str());
        if !effective.companion_enabled {
            line.push_str(" · 도우미 꺼짐");
        }
        line
    }

    pub fn doctor(&self) -> Vec<DiagnosticFinding> {
        let config_result = VoxConfiguration::load_strict(&self.paths.config_url);
        let configuration = config_result.as_ref().cloned().unwrap_or_default();
        let manifest = InstallManifest::load(&self.paths.install_manifest_url).unwrap_or_default();
        let snapshot = self.status_with(&configuration, &manifest);
        let recovery = Self::operational_recovery(&snapshot);
        let mut findings = Vec::new();

        if let Err(error) = &config_result {
            findings.push(DiagnosticFinding {
                code: "config.invalid_json".to_string(),
                ok: false,
                recovery: Some(format!(
                    "{} 파일을 올바른 JSON으로 수정해 주세요. ({error:?})",
                    self.paths.config_url.display()
                )),
            });
        }

        match snapshot.process {
            DaemonProcessState::Running => findings.push(DiagnosticFinding {
                code: "daemon.running".to_string(),
                ok: true,
                recovery: None,
            }),
            DaemonProcessState::Stale => findings.push(DiagnosticFinding {
                code: "daemon.stale_pid".to_string(),
                ok: false,
                recovery: Some(recovery.clone()),
            }),
            DaemonProcessState::Invalid => findings.push(DiagnosticFinding {
                code: "daemon.invalid_pid".to_string(),
                ok: false,
                recovery: Some(recovery.clone()),
            }),
            DaemonProcessState::Missing => findings.push(DiagnosticFinding {
                code: "daemon.missing".to_string(),
                ok: false,
                recovery: Some(recovery.clone()),
            }),
        }

        let mut mcp_statuses = self.host_mcp_statuses();
        if manifest
            .hooks
            .iter()
            .any(|owned| owned.host == HostSource::Gemini)
        {
            mcp_statuses.push(HostMcpProbe::status_for_host(
                &self.paths.home,
                &self.paths.executable_url,
                &self.codex_paths,
                HostSource::Gemini,
            ));
        }
        let unreadable_mcp_hosts: std::collections::HashSet<_> = mcp_statuses
            .iter()
            .filter(|s| s.state == crate::host_mcp_status::HostMcpState::Unreadable)
            .map(|s| s.host)
            .collect();
        for host in [
            HostSource::Codex,
            HostSource::Claude,
            HostSource::Grok,
            HostSource::Gemini,
        ] {
            if snapshot.host_settings_readable.get(host.as_str()) == Some(&false) {
                // MCP probe가 같은 파일을 이미 다루면 단일 mcp.*.unreadable을 우선한다.
                // Codex(hooks.json vs config.toml)와 Claude(settings.json vs ~/.claude.json)는 별도 파일이므로 훅 JSON 오류를 숨기지 않는다.
                let suppressed_by_mcp = match host {
                    HostSource::Codex => {
                        Self::settings_readable(&self.codex_paths.hooks_url)
                            && unreadable_mcp_hosts.contains(&host)
                    }
                    HostSource::Claude => false,
                    HostSource::Grok | HostSource::Gemini => unreadable_mcp_hosts.contains(&host),
                };
                if suppressed_by_mcp {
                    continue;
                }
                findings.push(self.host_settings_finding(host));
            }
        }
        for mcp in mcp_statuses.iter().filter(|s| s.is_problem()) {
            findings.push(DiagnosticFinding {
                code: mcp.doctor_code(),
                ok: false,
                recovery: mcp.recovery(),
            });
        }

        if snapshot.socket_present && !snapshot.socket_reachable {
            findings.push(DiagnosticFinding {
                code: "socket.unreachable".to_string(),
                ok: false,
                recovery: Some("vox restart".to_string()),
            });
        } else {
            findings.push(DiagnosticFinding {
                code: if snapshot.socket_present {
                    "socket.present".to_string()
                } else {
                    "socket.missing".to_string()
                },
                ok: snapshot.socket_present,
                recovery: if snapshot.socket_present {
                    None
                } else {
                    Some(recovery.clone())
                },
            });
        }
        findings.push(DiagnosticFinding {
            code: if snapshot.launch_agent_installed {
                "launch_agent.installed".to_string()
            } else {
                "launch_agent.missing".to_string()
            },
            ok: snapshot.launch_agent_installed,
            recovery: if snapshot.launch_agent_installed {
                None
            } else {
                Some(recovery)
            },
        });

        if let Some(finding) = installed_binary_finding(
            &self.paths.executable_url,
            &crate::paths::current_executable_url(),
            Some(&manifest),
        ) {
            findings.push(finding);
        }

        findings.extend(self.hook_findings_with(&manifest));
        if let Some(finding) = self.codex_trust_finding() {
            findings.push(finding);
        }
        if let Some(finding) = self.grok_folder_finding() {
            findings.push(finding);
        }

        if configuration.dnd_sync {
            let readable = crate::macos_dnd::MacosDnd::is_active(&self.paths.home).is_some();
            findings.push(DiagnosticFinding {
                code: if readable {
                    "dnd.readable".to_string()
                } else {
                    "dnd.unreadable".to_string()
                },
                ok: readable,
                recovery: (!readable).then(|| {
                    "방해금지 상태 파일을 읽을 수 없어 연동이 꺼진 것처럼 동작합니다".to_string()
                }),
            });
        }

        if configuration.mic_sync {
            let readable = crate::macos_mic::MacosMic::is_in_use().is_some();
            findings.push(DiagnosticFinding {
                code: if readable { "mic.readable".to_string() } else { "mic.unreadable".to_string() },
                ok: readable,
                recovery: (!readable).then(|| "마이크 사용 상태를 읽을 수 없어(macOS 14.2 이상 필요) 연동이 꺼진 것처럼 동작합니다".to_string()),
            });
        }

        if let Some(error) = self.current_error() {
            findings.push(DiagnosticFinding {
                code: format!("last_error.{}", error.code),
                ok: false,
                recovery: Some(error.message),
            });
        }

        findings.extend(self.runtime_findings());
        findings.extend(self.legacy_model_findings());
        findings
    }

    /// 옛 Candle 모델과 제거된 MOSS-TTS-Nano 모델 디렉터리가 남아 있으면 알리기만 한다.
    /// 자동으로 지우지 않으며 문제로 세지 않는다(`ok: true`인 안내 항목).
    fn legacy_model_findings(&self) -> Vec<DiagnosticFinding> {
        ["qwen3-tts-1.7b-customvoice", "moss-tts-nano-mlx"]
            .iter()
            .map(|name| self.paths.models_directory.join(name))
            .filter(|directory| directory.is_dir())
            .map(|directory| {
                let gigabytes = directory_size(&directory) as f64 / (1024.0 * 1024.0 * 1024.0);
                DiagnosticFinding {
                    code: "runtime.legacy_model".to_string(),
                    ok: true,
                    recovery: Some(format!(
                        "옛 모델이 {} 에 남아 있습니다(약 {gigabytes:.1}GB). 더 이상 쓰지 않으니 직접 지우셔도 됩니다.",
                        directory.display()
                    )),
                }
            })
            .collect()
    }

    /// MLX 런타임 점검. 핸드셰이크(콜드 로드 약 18초)는 `vox init`만 하고, 여기서는 파일·해시·venv 실행 파일까지만 본다.
    fn runtime_findings(&self) -> Vec<DiagnosticFinding> {
        use crate::runtime_init::{find_uv_executable, RuntimePaths, RuntimeState};
        let paths = RuntimePaths::for_home(&self.paths.home);
        let state = RuntimeState::inspect(&paths);
        let init = "먼저 `vox init`을 실행해 주세요.".to_string();
        let repair = "`vox init --repair`를 실행해 주세요.".to_string();
        let finding = |code: &str, ok: bool, recovery: &str| DiagnosticFinding {
            code: code.to_string(),
            ok,
            recovery: (!ok).then(|| recovery.to_string()),
        };
        let uv = find_uv_executable().is_some();
        let python_runs = state.venv_python
            && std::process::Command::new(&paths.python)
                .arg("--version")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
        let runtime_missing = !paths.root.exists();
        vec![
            finding("runtime.uv", uv, "`brew install uv`로 uv를 설치해 주세요."),
            finding(
                "runtime.venv",
                state.venv_python && state.python_current,
                if runtime_missing { &init } else { &repair },
            ),
            finding(
                "runtime.lock",
                state.lock_current,
                if runtime_missing { &init } else { &repair },
            ),
            finding(
                "runtime.model",
                state.model_ready,
                if runtime_missing { &init } else { &repair },
            ),
            finding(
                "runtime.worker",
                python_runs && state.worker_current,
                if runtime_missing { &init } else { &repair },
            ),
        ]
        .into_iter()
        .chain(
            Self::selected_extra_engines(&VoxConfiguration::load(&self.paths.config_url))
                .into_iter()
                .map(|engine| {
                    finding(
                        &format!("runtime.model.{}", engine.as_str()),
                        engine.model_ready(&self.paths.home),
                        "`vox restart`로 모델을 받아 주세요.",
                    )
                }),
        )
        .collect()
    }

    /// 첫 번째로 일치하는 운영 문제가 복구 명령을 고른다.
    pub(crate) fn operational_recovery(snapshot: &StatusSnapshot) -> String {
        if !snapshot.launch_agent_installed {
            return "vox install --repair".to_string();
        }
        // 런타임이 없으면 데몬을 다시 띄워도 파킹만 하므로 `vox init`이 먼저다.
        if !snapshot.runtime_healthy {
            return "vox init".to_string();
        }
        if matches!(snapshot.process, DaemonProcessState::Running) && !snapshot.socket_present {
            return "vox install --repair".to_string();
        }
        if !matches!(snapshot.process, DaemonProcessState::Running)
            && snapshot.launch_agent_installed
        {
            return "vox start".to_string();
        }
        "vox install --repair".to_string()
    }

    /// `vox doctor`용 실패 항목만.
    pub fn doctor_problem_lines(&self, limit: usize) -> Vec<String> {
        self.doctor()
            .into_iter()
            .filter(|f| !f.ok)
            .take(limit)
            .map(|f| f.summary_line())
            .collect()
    }

    /// 이미 계산한 `doctor()` 결과로 평문 doctor 리포트를 만든다.
    pub fn doctor_report_text_from(&self, findings: &[DiagnosticFinding]) -> String {
        let lines: Vec<String> = findings.iter().map(|f| f.summary_line()).collect();
        let mut body = format!("vox 진단 ({})\n", crate::VoxVersion::CURRENT);
        if lines.is_empty() {
            body.push_str("(결과 없음)");
        } else {
            body.push_str(&lines.join("\n"));
        }
        body
    }

    /// 클립보드 복사를 위한 전체 평문 doctor 리포트.
    pub fn doctor_report_text(&self) -> String {
        self.doctor_report_text_from(&self.doctor())
    }

    /// 호스트별(Claude/Codex/Grok) vox MCP 배선 상태.
    pub fn host_mcp_statuses(&self) -> Vec<HostMcpStatus> {
        HostMcpProbe::statuses_with_codex_paths(
            &self.paths.home,
            &self.paths.executable_url,
            &self.codex_paths,
        )
    }

    pub fn record_error(&self, component: &str, code: &str, message: &str) -> std::io::Result<()> {
        let normalized: String = message.split_whitespace().collect::<Vec<_>>().join(" ");
        let value = CurrentError {
            timestamp: Self::now_rfc3339(),
            component: component.chars().take(64).collect(),
            code: code.chars().take(64).collect(),
            message: normalized
                .chars()
                .take(CurrentError::MAXIMUM_MESSAGE_LENGTH)
                .collect(),
        };
        let data = serde_json::to_vec_pretty(&value).expect("current error always serializes");
        AtomicInstallerFile::write(&data, &self.paths.last_error_url, 0o600)
    }

    /// 있다면 가장 최근의 유계(bounded) 에러를 읽는다.
    pub fn current_error(&self) -> Option<CurrentError> {
        let data = std::fs::read(&self.paths.last_error_url).ok()?;
        serde_json::from_slice(&data).ok()
    }

    /// 성공적인 복구(서비스 시작/훅 전달) 후 이전 에러를 제거한다.
    pub fn clear_current_error(&self) -> std::io::Result<()> {
        if self.paths.last_error_url.exists() {
            std::fs::remove_file(&self.paths.last_error_url)?;
        }
        Ok(())
    }

    /// 설치 성공 뒤 이전 오류를 지우되, 런타임 미준비 파킹(`runtime/not_initialized`)은 남긴다.
    /// 남겨 두어야 다음 `vox install`이 파킹된 데몬을 다시 등록하지 않는다.
    pub fn clear_current_error_keeping_runtime_parking(&self) -> std::io::Result<()> {
        let parked = self
            .current_error()
            .is_some_and(|e| e.component == "runtime" && e.code == "not_initialized");
        if parked {
            return Ok(());
        }
        self.clear_current_error()
    }

    /// `vox init` 성공 뒤와 데몬 정상 시작 시 파킹 오류(`runtime/*`, `daemon/start_failed`,
    /// 옛 버전의 `daemon/model_unavailable`)를 지운다. 다른 오류는 남긴다.
    pub fn clear_parking_error(&self) -> std::io::Result<()> {
        let parked = self.current_error().is_some_and(|error| {
            error.component == "runtime"
                || (error.component == "daemon"
                    && matches!(error.code.as_str(), "model_unavailable" | "start_failed"))
        });
        if parked {
            self.clear_current_error()?;
        }
        Ok(())
    }

    pub fn live_process_exists(pid: i32) -> bool {
        // SAFETY: kill(pid, 0) sends no signal — it only probes whether the pid exists
        // and is reachable, which is why its errno (EPERM) also counts as "exists".
        let alive = unsafe { libc::kill(pid, 0) == 0 || *libc::__error() == libc::EPERM };
        alive && Self::is_vox_process(pid)
    }

    /// 재부팅 뒤 낡은 daemon.pid의 번호가 다른 프로세스에 재사용될 수 있어, 살아 있음만으로는 데몬이라 볼 수 없다.
    /// 판정하는 쪽은 늘 vox 바이너리이므로 "나와 같은 실행 파일 이름"으로 비교한다.
    pub fn is_vox_process(pid: i32) -> bool {
        let own = Self::process_executable_name(std::process::id() as i32);
        own.is_some() && Self::process_executable_name(pid) == own
    }

    pub fn process_executable_name(pid: i32) -> Option<String> {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer is valid for its full length; proc_pidpath writes at most that many bytes.
        let length =
            unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        if length <= 0 {
            return None;
        }
        buffer.truncate(length as usize);
        let path = std::path::PathBuf::from(String::from_utf8_lossy(&buffer).into_owned());
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }

    fn process_state(&self) -> DaemonProcessState {
        let bytes = match std::fs::read(&self.paths.pid_url) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return DaemonProcessState::Missing
            }
            Err(_) => return DaemonProcessState::Invalid,
        };
        let Ok(data) = std::str::from_utf8(&bytes) else {
            return DaemonProcessState::Invalid;
        };
        let Ok(pid) = data.trim().parse::<i32>() else {
            return DaemonProcessState::Invalid;
        };
        if pid <= 0 {
            return DaemonProcessState::Invalid;
        }
        if (self.process_exists)(pid) {
            DaemonProcessState::Running
        } else {
            DaemonProcessState::Stale
        }
    }

    /// 호스트 설정에 기대하는 vox 훅 이벤트가 모두 있는지 본다. 설치 흔적이 없는 호스트는 건너뛴다.
    fn hook_findings_with(&self, manifest: &InstallManifest) -> Vec<DiagnosticFinding> {
        let mut findings = Vec::new();
        for (host, settings) in [
            (HostSource::Codex, self.codex_paths.hooks_url.clone()),
            (
                HostSource::Claude,
                self.paths.home.join(".claude/settings.json"),
            ),
            (
                HostSource::Grok,
                self.paths.home.join(".grok/hooks/vox.json"),
            ),
            (
                HostSource::Gemini,
                self.paths.home.join(".gemini/settings.json"),
            ),
        ] {
            let Some(hooks) = std::fs::read(&settings)
                .ok()
                .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok())
                .and_then(|root| {
                    root.get("hooks")
                        .and_then(|hooks| hooks.as_object().cloned())
                })
            else {
                continue;
            };
            let present: std::collections::HashSet<&str> = hooks
                .iter()
                .filter(|(_, groups)| Self::has_vox_command(groups))
                .map(|(event, _)| event.as_str())
                .collect();
            if present.is_empty() && !manifest.hooks.iter().any(|owned| owned.host == host) {
                continue;
            }
            let missing: Vec<&str> =
                crate::embedded_templates::EmbeddedTemplates::hook_events(host)
                    .iter()
                    .map(|event| event.native_name(host))
                    .filter(|name| !present.contains(name))
                    .collect();
            findings.push(if missing.is_empty() {
                DiagnosticFinding {
                    code: format!("hooks.{}.complete", host.as_str()),
                    ok: true,
                    recovery: None,
                }
            } else {
                DiagnosticFinding {
                    code: format!("hooks.{}.missing", host.as_str()),
                    ok: false,
                    recovery: Some(format!(
                        "vox install --{} --repair (누락 {})",
                        host.as_str(),
                        missing.join(", ")
                    )),
                }
            });
        }
        findings
    }

    fn codex_trust_finding(&self) -> Option<DiagnosticFinding> {
        use crate::codex_trust::{CodexHookTrust, CodexTrust};
        let hooks = self.codex_paths.hooks_url.clone();
        let config = self.codex_paths.config_url.clone();
        let finding = match CodexTrust::assess(&hooks, &config) {
            CodexHookTrust::Silent | CodexHookTrust::Trusted => return None,
            CodexHookTrust::Untrusted => DiagnosticFinding {
                code: "hooks.codex.untrusted".to_string(),
                ok: false,
                recovery: Some(
                    "Codex에서 /hooks를 열어 vox hook을 검토하고 신뢰하세요.".to_string(),
                ),
            },
            CodexHookTrust::Disabled => DiagnosticFinding {
                code: "hooks.codex.disabled".to_string(),
                ok: false,
                recovery: Some(
                    "Codex 훅이 꺼져 있습니다. config.toml의 hooks.state에서 enabled를 켜 주세요."
                        .to_string(),
                ),
            },
            CodexHookTrust::FeatureDisabled => DiagnosticFinding {
                code: "hooks.codex.feature_disabled".to_string(),
                ok: false,
                recovery: Some(
                    "Codex 훅 기능이 꺼져 있습니다. config.toml의 [features] hooks를 켜 주세요."
                        .to_string(),
                ),
            },
            CodexHookTrust::ConfigUnreadable => DiagnosticFinding {
                code: "hooks.codex.config_unreadable".to_string(),
                ok: false,
                recovery: Some(
                    "Codex config.toml을 읽지 못해 훅 신뢰를 확인하지 못했습니다.".to_string(),
                ),
            },
        };
        Some(finding)
    }

    /// 집 밖 폴더는 `/hooks-trust` 전까지 `~/.grok/hooks`가 실행되지 않는다. 홈과 루트는 신뢰된 것으로 본다.
    fn grok_folder_finding(&self) -> Option<DiagnosticFinding> {
        let hooks = self.paths.home.join(".grok/hooks/vox.json");
        if !hooks.exists() {
            return None;
        }
        let Ok(cwd) = std::env::current_dir() else {
            return None;
        };
        let cwd = cwd.canonicalize().unwrap_or(cwd);
        let home = self
            .paths
            .home
            .canonicalize()
            .unwrap_or_else(|_| self.paths.home.clone());
        if cwd == home || cwd.parent().is_none() {
            return None;
        }
        if folder_is_trusted(&self.paths.home.join(".grok/trusted_folders.toml"), &cwd)
            == Some(true)
        {
            return None;
        }
        Some(DiagnosticFinding {
            code: "hooks.grok.folder_untrusted".to_string(),
            ok: false,
            recovery: Some("이 폴더에서 /hooks-trust로 신뢰해야 개인 훅이 실행됩니다.".to_string()),
        })
    }

    fn has_vox_command(groups: &serde_json::Value) -> bool {
        groups.as_array().is_some_and(|groups| {
            groups.iter().any(|group| {
                group
                    .get("hooks")
                    .and_then(|hooks| hooks.as_array())
                    .is_some_and(|hooks| {
                        hooks.iter().any(|hook| {
                            hook.get("command")
                                .and_then(|command| command.as_str())
                                .is_some_and(|c| c.contains("vox") && c.contains(" hook --source "))
                        })
                    })
            })
        })
    }

    fn settings_readable(url: &Path) -> bool {
        if !url.exists() {
            return true;
        }
        let Ok(data) = std::fs::read(url) else {
            return false;
        };
        matches!(
            serde_json::from_slice::<serde_json::Value>(&data),
            Ok(serde_json::Value::Object(_))
        )
    }

    /// Grok 설정은 TOML이다: 파일이 없으면 ok, UTF-8로 읽히면 ok (JSON 파싱 없음).
    fn settings_readable_toml(url: &Path) -> bool {
        if !url.exists() {
            return true;
        }
        std::fs::read_to_string(url).is_ok()
    }

    /// 호스트별 doctor 코드: JSON 호스트는 invalid_json, TOML 호스트는 invalid_toml.
    fn host_settings_finding(&self, host: HostSource) -> DiagnosticFinding {
        match host {
            HostSource::Grok => DiagnosticFinding {
                code: "host.grok.invalid_toml".to_string(),
                ok: false,
                recovery: Some(
                    "~/.grok/config.toml을 올바른 UTF-8 TOML로 수정한 뒤 vox install --grok --repair를 실행해 주세요."
                        .to_string(),
                ),
            },
            HostSource::Codex => {
                let hooks_ok = Self::settings_readable(&self.codex_paths.hooks_url);
                if !hooks_ok {
                    DiagnosticFinding {
                        code: "host.codex.invalid_json".to_string(),
                        ok: false,
                        recovery: Some(format!(
                            "{} 파일을 올바른 JSON으로 수정한 뒤 vox install --codex --repair를 실행해 주세요.",
                            self.codex_paths.hooks_url.display()
                        )),
                    }
                } else {
                    DiagnosticFinding {
                        code: "host.codex.invalid_toml".to_string(),
                        ok: false,
                        recovery: Some(format!(
                            "{} 파일을 올바른 UTF-8 TOML로 수정한 뒤 vox install --codex --repair를 실행해 주세요.",
                            self.codex_paths.config_url.display()
                        )),
                    }
                }
            }
            HostSource::Claude => DiagnosticFinding {
                code: "host.claude.invalid_json".to_string(),
                ok: false,
                recovery: Some(
                    "~/.claude/settings.json을 올바른 JSON으로 수정한 뒤 vox install --claude --repair를 실행해 주세요."
                        .to_string(),
                ),
            },
            HostSource::Gemini => DiagnosticFinding {
                code: "host.gemini.invalid_json".to_string(),
                ok: false,
                recovery: Some(
                    "~/.gemini/settings.json을 올바른 JSON으로 수정한 뒤 vox install --gemini --repair를 실행해 주세요."
                        .to_string(),
                ),
            },
        }
    }

    fn now_rfc3339() -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        format!("{}", now.as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install_manifest::{InstallManifest, OwnedHook, OwnedInstalledFile};
    use std::fs;
    use std::path::PathBuf;

    fn temporary_home() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let url = std::env::temp_dir().join(format!("vox-diagnostics-tests-{nanos}-{counter}"));
        fs::create_dir_all(&url).unwrap();
        url
    }

    #[test]
    fn reused_pid_of_another_live_process_is_not_the_daemon() {
        // 재부팅 뒤 낡은 daemon.pid가 다른 프로세스(여기선 launchd, pid 1)를 가리키는 경우.
        assert!(!Diagnostics::is_vox_process(1));
        assert!(!Diagnostics::live_process_exists(1));
    }

    #[test]
    fn executable_name_of_own_process_matches_current_exe() {
        let expected = std::env::current_exe()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            Diagnostics::process_executable_name(std::process::id() as i32),
            Some(expected)
        );
    }

    fn write_json(value: &serde_json::Value, url: &Path) {
        fs::create_dir_all(url.parent().unwrap()).unwrap();
        fs::write(url, serde_json::to_vec_pretty(value).unwrap()).unwrap();
    }

    #[test]
    fn installed_binary_finding_compares_the_running_binary_with_the_installed_copy() {
        let home = temporary_home();
        let installed = home.join("installed");
        let running = home.join("running");
        fs::write(&running, b"new build").unwrap();

        assert!(
            installed_binary_finding(&installed, &running, None).is_none(),
            "설치본이 없으면 다른 진단이 다룬다"
        );

        fs::write(&installed, b"old build").unwrap();
        let stale = installed_binary_finding(&installed, &running, None).unwrap();
        assert_eq!(
            (stale.code.as_str(), stale.ok),
            ("install.binary_stale", false)
        );
        let recovery = stale.recovery.unwrap();
        assert!(recovery.contains("vox install --repair"), "{recovery}");
        assert!(
            recovery.contains(&installed.display().to_string()),
            "{recovery}"
        );

        fs::write(&installed, b"new build").unwrap();
        let current = installed_binary_finding(&installed, &running, None).unwrap();
        assert_eq!(
            (current.code.as_str(), current.ok),
            ("install.binary_current", true)
        );

        let same_file = installed_binary_finding(&installed, &installed, None).unwrap();
        assert!(same_file.ok);

        // Homebrew 업그레이드 후 install을 잊어 매니페스트 다이제스트와 달라진 경우도 감지한다.
        let outdated_manifest = InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![crate::install_manifest::OwnedRuntimeFile {
                path: installed.to_string_lossy().to_string(),
                sha256: InstallerDigest::data(b"old brew build"),
            }],
        };
        let brew_stale =
            installed_binary_finding(&installed, &installed, Some(&outdated_manifest)).unwrap();
        assert_eq!(
            (brew_stale.code.as_str(), brew_stale.ok),
            ("install.binary_stale", false)
        );
        assert!(brew_stale
            .recovery
            .unwrap()
            .contains(&installed.display().to_string()));

        let fresh_manifest = InstallManifest {
            hooks: Vec::new(),
            files: Vec::new(),
            runtime_files: vec![crate::install_manifest::OwnedRuntimeFile {
                path: installed.to_string_lossy().to_string(),
                sha256: InstallerDigest::data(b"new build"),
            }],
        };
        let brew_current =
            installed_binary_finding(&installed, &installed, Some(&fresh_manifest)).unwrap();
        assert_eq!(
            (brew_current.code.as_str(), brew_current.ok),
            ("install.binary_current", true)
        );
        fs::remove_dir_all(&home).ok();
    }

    /// 유닉스 소켓 경로 길이 제한(104바이트) 때문에 짧은 임시 홈을 쓴다.
    fn short_home() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let url = PathBuf::from(format!(
            "/tmp/vox-diag-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(VoxPaths::for_home(&url).socket_url.parent().unwrap()).unwrap();
        url
    }

    #[test]
    fn live_socket_probe_connects_to_listener_but_not_to_leftover_file() {
        let home = short_home();
        let socket = VoxPaths::for_home(&home).socket_url;
        {
            let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
            assert!(Diagnostics::live_socket_probe(&socket));
        }
        // 리스너가 닫혀도 소켓 파일은 남는다. 이것이 죽은 데몬의 모습이다.
        assert!(socket.exists());
        assert!(!Diagnostics::live_socket_probe(&socket));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_reports_uninitialized_runtime_with_init_guidance() {
        let home = temporary_home();
        let findings = Diagnostics::with_checks(&home, |_| false, |_| false).doctor();
        for code in [
            "runtime.venv",
            "runtime.lock",
            "runtime.model",
            "runtime.worker",
        ] {
            let finding = findings.iter().find(|f| f.code == code).unwrap();
            assert!(!finding.ok, "{code}");
            assert!(finding.recovery.as_ref().unwrap().contains("vox init"));
        }
        assert!(findings.iter().any(|f| f.code == "runtime.uv"));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_points_to_init_repair_when_lock_hash_differs() {
        use crate::runtime_init::RuntimePaths;
        let home = temporary_home();
        let paths = RuntimePaths::for_home(&home);
        fs::create_dir_all(&paths.root).unwrap();
        fs::write(&paths.lock, "stale").unwrap();
        let findings = Diagnostics::with_checks(&home, |_| false, |_| false).doctor();
        let lock = findings.iter().find(|f| f.code == "runtime.lock").unwrap();
        assert!(!lock.ok);
        assert!(lock
            .recovery
            .as_ref()
            .unwrap()
            .contains("vox init --repair"));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_judges_lock_and_worker_separately() {
        use crate::runtime_init::RuntimePaths;
        let home = temporary_home();
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        let paths = RuntimePaths::for_home(&home);
        fs::write(&paths.worker, "old worker").unwrap();
        let findings = Diagnostics::with_checks(&home, |_| false, |_| false).doctor();
        let find = |code: &str| findings.iter().find(|f| f.code == code).unwrap();
        assert!(
            find("runtime.lock").ok,
            "워커 해시가 lock 판정에 섞이면 안 된다"
        );
        assert!(!find("runtime.worker").ok);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_reports_unreachable_socket_with_restart_recovery() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.socket_url.parent().unwrap()).unwrap();
        fs::write(&paths.socket_url, []).unwrap();

        let diagnostics = Diagnostics::with_checks(&home, |_| false, |_| false);
        let finding = diagnostics
            .doctor()
            .into_iter()
            .find(|f| f.code == "socket.unreachable")
            .unwrap();
        assert!(!finding.ok);
        assert_eq!(finding.recovery, Some("vox restart".to_string()));
        assert!(diagnostics.status_text().lines().any(|line| line
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            == "소켓 응답 없음"));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn status_reports_only_current_state_for_healthy_installation() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        VoxConfiguration {
            mode: VoxMode::Focus,
            muted: false,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        fs::create_dir_all(paths.socket_url.parent().unwrap()).unwrap();
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.socket_url, []).unwrap();
        fs::write(&paths.pid_url, "123").unwrap();
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "plist").unwrap();
        InstallManifest {
            hooks: vec![OwnedHook {
                host: HostSource::Codex,
                event: crate::hook_event::HookEventName::Stop,
                sha256: "a".repeat(64),
            }],
            files: vec![OwnedInstalledFile {
                host: HostSource::Codex,
                path: "/missing".to_string(),
                sha256: "b".repeat(64),
            }],
            runtime_files: Vec::new(),
        }
        .save(&paths.install_manifest_url)
        .unwrap();
        write_json(&serde_json::json!({}), &home.join(".codex/hooks.json"));
        write_json(&serde_json::json!({}), &home.join(".claude/settings.json"));

        let status = Diagnostics::with_process_check(&home, |pid| pid == 123).status();

        assert_eq!(status.mode, VoxMode::Focus);
        assert_eq!(status.process, DaemonProcessState::Running);
        assert!(status.socket_present);
        assert!(status.runtime_healthy);
        assert_eq!(status.owned_hook_count, 1);
        assert_eq!(status.owned_skill_count, 1);

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_finds_stale_process_and_unreadable_host_and_no_legacy_model_findings() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, "999").unwrap();
        write_json(&serde_json::json!([]), &home.join(".codex/hooks.json"));

        let findings = Diagnostics::with_process_check(&home, |_| false).doctor();
        assert!(findings
            .iter()
            .any(|f| f.code == "daemon.stale_pid" && !f.ok));
        assert!(findings
            .iter()
            .any(|f| f.code == "host.codex.invalid_json" && !f.ok));
        assert!(!findings.iter().any(|f| f.code.starts_with("model.")));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn status_line_names_the_one_state_that_matters() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let line =
            |reachable| Diagnostics::with_process_check(&home, |_| false).status_line(reachable);
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        assert_eq!(line(false), "vox 꺼짐");
        assert_eq!(line(true), "vox normal");
        VoxConfiguration {
            mode: VoxMode::Quiet,
            companion_enabled: false,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        assert_eq!(line(true), "vox quiet · 도우미 꺼짐");
        VoxConfiguration {
            muted: true,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        assert_eq!(line(true), "vox 음소거");
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn status_line_asks_for_init_when_the_runtime_is_missing_and_no_daemon_answers() {
        let home = temporary_home();
        let diagnostics = Diagnostics::with_process_check(&home, |_| false);
        assert_eq!(diagnostics.status_line(false), "vox init 필요");
        assert_eq!(
            diagnostics.status_line(true),
            "vox normal",
            "응답하는 데몬이 있으면 그대로 보인다"
        );
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        assert_eq!(diagnostics.status_line(false), "vox 꺼짐");
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn service_state_checks_both_process_and_socket() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        let state = |running, reachable| {
            Diagnostics::with_checks(&home, |_| running, |_| reachable)
                .service_state_and_rows(None)
                .0
        };
        assert_eq!(state(false, false), ServiceState::Off);
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, "123").unwrap();
        assert_eq!(state(true, false), ServiceState::Warning { running: true });
        fs::create_dir_all(paths.socket_url.parent().unwrap()).unwrap();
        fs::write(&paths.socket_url, "").unwrap();
        assert_eq!(state(true, false), ServiceState::Warning { running: true });
        assert_eq!(state(false, true), ServiceState::Warning { running: true });
        assert_eq!(
            state(false, false),
            ServiceState::Warning { running: false }
        );
        assert_eq!(state(true, true), ServiceState::On);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn service_rows_show_daemon_model_and_latency() {
        let home = temporary_home();
        let diagnostics = Diagnostics::with_process_check(&home, |_| false);
        let rows = diagnostics.service_rows();
        let labels: Vec<_> = rows.iter().map(|(label, _)| *label).collect();
        assert_eq!(
            labels,
            ["Daemon", "Korean model", "English model", "First audio"]
        );
        assert_eq!(rows[0].1, "Stopped · No socket");
        assert_eq!(rows[1].1, "Supertonic · Not downloaded · 403.5 MB");
        assert_eq!(rows[2].1, "Kokoro · Not downloaded · 389.4 MB");
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        assert_eq!(
            diagnostics.service_rows()[1].1,
            "Supertonic · Ready · 403.5 MB"
        );
        let (_, rows) =
            diagnostics.service_state_and_rows(Some(crate::tts_engine::TtsEngine::Kokoro));
        assert_eq!(rows[2].1, "Kokoro · Downloading · 389.4 MB");
        fs::remove_dir_all(&home).ok();
    }

    fn save_engines(home: &Path, english: crate::tts_engine::TtsEngine) {
        VoxConfiguration {
            english_engine: english,
            ..Default::default()
        }
        .save(&VoxPaths::for_home(home).config_url)
        .unwrap();
    }

    #[test]
    fn doctor_asks_for_restart_only_for_a_selected_engine_without_a_model() {
        let home = temporary_home();
        let doctor = || Diagnostics::with_checks(&home, |_| false, |_| false).doctor();
        save_engines(&home, crate::tts_engine::TtsEngine::Supertonic);
        assert!(!doctor()
            .iter()
            .any(|f| f.code.starts_with("runtime.model.")));
        save_engines(&home, crate::tts_engine::TtsEngine::Kokoro);
        let findings = doctor();
        let finding = findings
            .iter()
            .find(|f| f.code == "runtime.model.kokoro")
            .unwrap();
        assert!(!finding.ok);
        assert!(finding.recovery.as_ref().unwrap().contains("vox restart"));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn status_text_shows_one_runtime_line() {
        let home = temporary_home();
        let diagnostics = Diagnostics::with_process_check(&home, |_| false);
        let runtime_line = |text: String| {
            text.lines()
                .find(|l| l.contains("음성 런타임"))
                .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        };
        assert_eq!(
            runtime_line(diagnostics.status_text()).as_deref(),
            Some("음성 런타임 준비 안 됨 — `vox init`을 실행해 주세요")
        );
        crate::runtime_init::write_healthy_runtime_for_test(&home);
        assert_eq!(
            runtime_line(diagnostics.status_text()).as_deref(),
            Some("음성 런타임 준비됨")
        );
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_only_informs_about_the_old_candle_model_and_never_deletes_it() {
        let home = temporary_home();
        let diagnostics = Diagnostics::with_checks(&home, |_| false, |_| false);
        assert!(!diagnostics
            .doctor()
            .iter()
            .any(|f| f.code == "runtime.legacy_model"));

        let old = VoxPaths::for_home(&home)
            .models_directory
            .join("qwen3-tts-1.7b-customvoice");
        fs::create_dir_all(old.join("sub")).unwrap();
        fs::write(old.join("sub/weights.bin"), vec![0u8; 4096]).unwrap();
        let findings = diagnostics.doctor();
        let finding = findings
            .iter()
            .find(|f| f.code == "runtime.legacy_model")
            .unwrap();
        assert!(finding.ok, "문제로 세지 않는다");
        let note = finding.recovery.as_ref().unwrap();
        assert!(
            note.contains(&old.display().to_string()) && note.contains("GB"),
            "{note}"
        );
        assert!(finding.summary_line().starts_with("[안내]"));
        assert!(old.join("sub/weights.bin").exists(), "자동 삭제 금지");
        let nano = VoxPaths::for_home(&home)
            .models_directory
            .join("moss-tts-nano-mlx");
        fs::create_dir_all(&nano).unwrap();
        let legacy = diagnostics.doctor();
        let legacy: Vec<_> = legacy
            .iter()
            .filter(|f| f.code == "runtime.legacy_model")
            .collect();
        assert_eq!(legacy.len(), 2);
        assert!(nano.is_dir(), "자동 삭제 금지");
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn install_success_keeps_the_runtime_parking_error_only() {
        let home = temporary_home();
        let diagnostics = Diagnostics::new(&home);
        diagnostics
            .record_error("runtime", "not_initialized", "m")
            .unwrap();
        diagnostics
            .clear_current_error_keeping_runtime_parking()
            .unwrap();
        assert!(diagnostics.current_error().is_some());
        diagnostics
            .record_error("daemon", "start_failed", "m")
            .unwrap();
        diagnostics
            .clear_current_error_keeping_runtime_parking()
            .unwrap();
        assert!(diagnostics.current_error().is_none());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn clearing_the_parking_error_leaves_unrelated_errors_alone() {
        let home = temporary_home();
        let diagnostics = Diagnostics::new(&home);
        for (component, code, cleared) in [
            ("runtime", "not_initialized", true),
            ("runtime", "handshake_failed", true),
            ("daemon", "model_unavailable", true),
            ("daemon", "start_failed", true),
            ("hook", "delivery_failed", false),
        ] {
            diagnostics.record_error(component, code, "m").unwrap();
            diagnostics.clear_parking_error().unwrap();
            assert_eq!(
                diagnostics.current_error().is_none(),
                cleared,
                "{component}/{code}"
            );
        }
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn status_text_uses_cli_lines() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        VoxConfiguration {
            mode: VoxMode::Night,
            muted: true,
            companion_enabled: false,
            mic_sync: true,
            earcons: false,
            ..Default::default()
        }
        .save(&paths.config_url)
        .unwrap();
        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "plist").unwrap();

        let text = Diagnostics::with_process_check(&home, |_| false).status_text();
        assert!(text.starts_with(&format!(
            "vox {}\n",
            crate::vox_version::VoxVersion::CURRENT
        )));
        assert!(
            text.lines().any(|line| line == "  프로세스      없음"),
            "서비스 항목은 읽기 쉽게 정렬한다: {text}"
        );
        assert!(text.contains("\n서비스\n"));
        assert!(text.contains("\n설정\n"));
        for line in [
            "프로세스 없음",
            "소켓 없음",
            "LaunchAgent 설치됨",
            "음소거 켜짐",
            "모드 night",
            "도우미 음성 꺼짐",
            "효과음 꺼짐",
            "방해금지 연동 꺼짐",
            "마이크 연동 켜짐",
            "세션 레이블 켜짐",
            "팀 알림 꺼짐",
            "긴 턴 완료 알림 60초",
            "브리핑 리마인더 꺼짐",
        ] {
            assert!(
                text.lines()
                    .any(|l| l.split_whitespace().collect::<Vec<_>>().join(" ") == line),
                "{line}\n{text}"
            );
        }
        assert!(!text.to_lowercase().contains("menu"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_parked_daemon_suggests_repair_not_the_menu() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, "123").unwrap();
        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "plist").unwrap();
        crate::runtime_init::write_healthy_runtime_for_test(&home);

        let diagnostics = Diagnostics::with_process_check(&home, |pid| pid == 123);
        let findings = diagnostics.doctor();
        assert!(findings.iter().any(|f| f.code == "daemon.running" && f.ok));
        let socket = findings
            .iter()
            .find(|f| f.code == "socket.missing")
            .unwrap();
        assert!(!socket.ok);
        assert_eq!(socket.recovery, Some("vox install --repair".to_string()));
        let report = diagnostics.doctor_report_text();
        assert!(!report.to_lowercase().contains("menu"));
        assert!(!report.contains("menubar"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_without_a_ready_runtime_points_to_init_not_install_repair() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, "123").unwrap();
        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "plist").unwrap();

        let findings = Diagnostics::with_process_check(&home, |pid| pid == 123).doctor();
        let socket = findings
            .iter()
            .find(|f| f.code == "socket.missing")
            .unwrap();
        assert_eq!(socket.recovery, Some("vox init".to_string()));

        // LaunchAgent 자체가 없으면 배선 복구가 먼저다.
        fs::remove_file(&paths.launch_agent_url).unwrap();
        let findings = Diagnostics::with_process_check(&home, |pid| pid == 123).doctor();
        let agent = findings
            .iter()
            .find(|f| f.code == "launch_agent.missing")
            .unwrap();
        assert_eq!(agent.recovery, Some("vox install --repair".to_string()));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_stopped_daemon_with_plist_suggests_start() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);
        fs::create_dir_all(paths.launch_agent_url.parent().unwrap()).unwrap();
        fs::write(&paths.launch_agent_url, "plist").unwrap();
        crate::runtime_init::write_healthy_runtime_for_test(&home);

        let findings = Diagnostics::with_process_check(&home, |_| false).doctor();
        let daemon = findings
            .iter()
            .find(|f| f.code == "daemon.missing")
            .unwrap();
        assert_eq!(daemon.recovery, Some("vox start".to_string()));
        assert!(findings
            .iter()
            .any(|f| f.code == "socket.missing" && f.recovery == Some("vox start".to_string())));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_uses_host_aware_code_for_unreadable_grok_toml() {
        let home = temporary_home();
        let grok = home.join(".grok/config.toml");
        fs::create_dir_all(grok.parent().unwrap()).unwrap();
        fs::write(&grok, [0xFFu8, 0xFE, 0xFD]).unwrap();

        let findings = Diagnostics::with_process_check(&home, |_| false).doctor();
        assert!(findings
            .iter()
            .any(|f| f.code == "mcp.grok.unreadable" && !f.ok));
        assert!(!findings.iter().any(|f| f.code == "host.grok.invalid_toml"));
        assert!(!findings.iter().any(|f| f.code == "host.grok.invalid_json"));
        let grok_finding = findings
            .iter()
            .find(|f| f.code == "mcp.grok.unreadable")
            .unwrap();
        assert!(grok_finding.recovery.is_some());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_reports_missing_claude_mcp_when_settings_exist() {
        let home = temporary_home();
        write_json(
            &serde_json::json!({"mcpServers": {}}),
            &home.join(".claude.json"),
        );

        let findings = Diagnostics::with_process_check(&home, |_| false).doctor();
        assert!(findings
            .iter()
            .any(|f| f.code == "mcp.claude.missing" && !f.ok));
        let statuses = Diagnostics::new(&home).host_mcp_statuses();
        assert!(statuses.iter().any(|s| s.host == HostSource::Claude
            && s.state == crate::host_mcp_status::HostMcpState::Missing));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_reports_mic_readability_only_when_sync_is_on() {
        let home = temporary_home();
        let diagnostics = Diagnostics::new(&home);
        assert!(!diagnostics
            .doctor()
            .iter()
            .any(|f| f.code.starts_with("mic.")));
        let config_url = VoxPaths::for_home(&home).config_url;
        crate::configuration::VoxConfiguration {
            mic_sync: true,
            ..Default::default()
        }
        .save(&config_url)
        .unwrap();
        assert!(diagnostics
            .doctor()
            .iter()
            .any(|f| f.code == "mic.readable" || f.code == "mic.unreadable"));
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_reports_dnd_readability_only_when_sync_is_on() {
        let home = temporary_home();
        let diagnostics = Diagnostics::new(&home);
        assert!(!diagnostics
            .doctor()
            .iter()
            .any(|f| f.code.starts_with("dnd.")));

        let config_url = VoxPaths::for_home(&home).config_url;
        crate::configuration::VoxConfiguration {
            dnd_sync: true,
            ..Default::default()
        }
        .save(&config_url)
        .unwrap();
        assert!(diagnostics
            .doctor()
            .iter()
            .any(|f| f.code == "dnd.unreadable" && !f.ok));

        let assertions = crate::macos_dnd::MacosDnd::assertions_url(&home);
        fs::create_dir_all(assertions.parent().unwrap()).unwrap();
        fs::write(&assertions, r#"{"data":[{"storeInvalidationRecords":[]}]}"#).unwrap();
        assert!(diagnostics
            .doctor()
            .iter()
            .any(|f| f.code == "dnd.readable" && f.ok));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_reports_missing_hook_events_only_for_hosts_that_use_vox() {
        let home = temporary_home();
        let diagnostics = Diagnostics::new(&home);
        assert!(
            !diagnostics
                .doctor()
                .iter()
                .any(|f| f.code.starts_with("hooks.")),
            "설치 흔적이 없으면 말하지 않는다"
        );

        let command = "'/Users/x/.local/bin/vox' hook --source claude";
        let group = serde_json::json!([{"hooks": [{"type": "command", "command": command}]}]);
        let claude = home.join(".claude/settings.json");
        write_json(
            &serde_json::json!({"hooks": {"SessionStart": group, "UserPromptSubmit": group}}),
            &claude,
        );
        let findings = diagnostics.doctor();
        let missing = findings
            .iter()
            .find(|f| f.code == "hooks.claude.missing")
            .expect("누락 보고");
        assert!(!missing.ok);
        let recovery = missing.recovery.clone().unwrap();
        assert!(
            recovery.contains("install --claude --repair") && recovery.contains("StopFailure"),
            "{recovery}"
        );

        let all: serde_json::Map<String, serde_json::Value> =
            crate::embedded_templates::EmbeddedTemplates::hook_events(HostSource::Claude)
                .iter()
                .map(|event| (event.as_str().to_string(), group.clone()))
                .collect();
        write_json(&serde_json::json!({ "hooks": all }), &claude);
        let findings = diagnostics.doctor();
        assert!(findings
            .iter()
            .any(|f| f.code == "hooks.claude.complete" && f.ok));
        assert!(!findings.iter().any(|f| f.code.starts_with("hooks.codex")));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_includes_last_error_and_problem_lines() {
        let home = temporary_home();
        let diagnostics = Diagnostics::new(&home);
        diagnostics
            .record_error("tts", "synthesis_or_playback", "합성 실패")
            .unwrap();
        let findings = diagnostics.doctor();
        assert!(findings
            .iter()
            .any(|f| f.code == "last_error.synthesis_or_playback" && !f.ok));
        let lines = diagnostics.doctor_problem_lines(8);
        assert!(!lines.is_empty());
        assert!(lines
            .iter()
            .any(|l| l.contains("synthesis_or_playback") || l.contains("합성")));
        let report = diagnostics.doctor_report_text();
        assert!(report.contains("vox 진단"));
        assert!(report.contains("synthesis_or_playback") || report.contains("합성"));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn last_error_atomically_replaces_and_bounds_non_content_message() {
        let home = temporary_home();
        let diagnostics = Diagnostics::new(&home);
        diagnostics
            .record_error("model", "download", &"x".repeat(400))
            .unwrap();
        let first = fs::read(VoxPaths::for_home(&home).last_error_url).unwrap();
        diagnostics
            .record_error("daemon", "socket", "socket unavailable\nretry")
            .unwrap();
        let second = fs::read(VoxPaths::for_home(&home).last_error_url).unwrap();
        assert_ne!(first, second);
        let value: CurrentError = serde_json::from_slice(&second).unwrap();
        assert_eq!(value.component, "daemon");
        assert_eq!(value.message, "socket unavailable retry");
        assert!(value.message.chars().count() <= CurrentError::MAXIMUM_MESSAGE_LENGTH);
        assert_eq!(diagnostics.current_error().unwrap().code, "socket");
        diagnostics.clear_current_error().unwrap();
        assert!(diagnostics.current_error().is_none());
        assert!(!VoxPaths::for_home(&home).last_error_url.exists());

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn folder_is_trusted_handles_trusted_at_other_sections_single_quotes_and_comments() {
        let home = temporary_home();
        let project = home.join("work/project");
        fs::create_dir_all(&project).unwrap();
        let trusted_toml = home.join("trusted_folders.toml");

        // trusted_at 키와 다른 섹션의 trusted = false가 있어도 현재 폴더의 trusted = true를 오판하지 않는다.
        fs::write(
            &trusted_toml,
            format!(
                "[folders.\"{}\"]\ntrusted = true # ok\ntrusted_at = \"2026-12-08\"\n\n[other]\ntrusted = false\n",
                project.display()
            ),
        )
        .unwrap();
        assert_eq!(folder_is_trusted(&trusted_toml, &project), Some(true));

        // 작은따옴표 경로도 정상 인식한다.
        fs::write(
            &trusted_toml,
            format!("[folders.'{}']\ntrusted = true\n", project.display()),
        )
        .unwrap();
        assert_eq!(folder_is_trusted(&trusted_toml, &project), Some(true));

        // 명시적으로 false면 false.
        fs::write(
            &trusted_toml,
            format!("[folders.\"{}\"]\ntrusted = false\n", project.display()),
        )
        .unwrap();
        assert_eq!(folder_is_trusted(&trusted_toml, &project), Some(false));

        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn doctor_checks_config_json_gemini_mcp_invalid_utf8_pid_skill_count_and_codex_hooks() {
        let home = temporary_home();
        let paths = VoxPaths::for_home(&home);

        // 1. 깨진 config.json은 config.invalid_json으로 보고된다.
        fs::create_dir_all(paths.config_url.parent().unwrap()).unwrap();
        fs::write(&paths.config_url, "{not-valid-json").unwrap();

        // 2. 비UTF-8 daemon.pid는 Missing이 아니라 Invalid다.
        fs::create_dir_all(paths.pid_url.parent().unwrap()).unwrap();
        fs::write(&paths.pid_url, [0xFFu8, 0xFE]).unwrap();

        // 3. Codex의 config.toml이 깨졌더라도 hooks.json JSON 오류(host.codex.invalid_json)를 숨기지 않는다.
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::write(home.join(".codex/config.toml"), [0xFFu8, 0xFE]).unwrap();
        fs::write(home.join(".codex/hooks.json"), "[]").unwrap();

        // 4. Gemini가 manifest.hooks에 있으면 Gemini MCP 상태를 점검한다.
        //    또한 synthetic "mcp:..." 항목은 owned_skill_count에서 제외한다.
        InstallManifest {
            hooks: vec![OwnedHook {
                host: HostSource::Gemini,
                event: crate::hook_event::HookEventName::SessionStart,
                sha256: "a".repeat(64),
            }],
            files: vec![
                OwnedInstalledFile {
                    host: HostSource::Gemini,
                    path: "mcp:gemini:vox".to_string(),
                    sha256: "b".repeat(64),
                },
                OwnedInstalledFile {
                    host: HostSource::Claude,
                    path: "/tmp/vox-speak/SKILL.md".to_string(),
                    sha256: "c".repeat(64),
                },
            ],
            runtime_files: Vec::new(),
        }
        .save(&paths.install_manifest_url)
        .unwrap();
        write_json(
            &serde_json::json!({"mcpServers": {}}),
            &home.join(".gemini/settings.json"),
        );

        let diagnostics = Diagnostics::with_checks(&home, |_| false, |_| false);
        let status = diagnostics.status();
        assert_eq!(status.process, DaemonProcessState::Invalid);
        assert_eq!(status.owned_skill_count, 1);

        let findings = diagnostics.doctor();
        assert!(findings
            .iter()
            .any(|f| f.code == "config.invalid_json" && !f.ok));
        assert!(findings
            .iter()
            .any(|f| f.code == "daemon.invalid_pid" && !f.ok));
        assert!(findings
            .iter()
            .any(|f| f.code == "mcp.codex.unreadable" && !f.ok));
        let codex_hooks = findings
            .iter()
            .find(|f| f.code == "host.codex.invalid_json")
            .expect("hooks.json 오류를 숨기지 않아야 한다");
        assert!(codex_hooks
            .recovery
            .as_deref()
            .unwrap()
            .ends_with("실행해 주세요."));
        assert!(findings
            .iter()
            .any(|f| f.code == "mcp.gemini.missing" && !f.ok));

        let report = diagnostics.doctor_report_text_from(&findings);
        assert!(report.contains("config.invalid_json"));
        assert!(report.contains("mcp.gemini.missing"));

        fs::remove_dir_all(&home).ok();
    }
}
