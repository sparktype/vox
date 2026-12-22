// `vox init`: uv 기반 MLX 워커 런타임(venv·워커·잠금·모델)을 준비하고 점검한다
use crate::install_manifest::{AtomicInstallerFile, InstallerDigest};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// 모델 저장소 기본값. 한 곳에서만 바꾼다.
pub const BASE_MODEL_REPO: &str = "Supertone/supertonic-3";
/// Supertonic 패키지와 같은 고정 리비전.
pub const BASE_MODEL_REVISION: &str = "724fb5abbf5502583fb520898d45929e62f02c0b";
pub const PYTHON_VERSION: &str = "3.12";
/// 내장 워커·잠금. `vox-tts/runtime`의 파일이 정본이다.
pub const WORKER_SOURCE: &str = include_str!("../../vox-tts/runtime/worker.py");
pub const LOCK_SOURCE: &str = include_str!("../../vox-tts/runtime/requirements.lock");
pub const WORKER_PROTOCOL: u64 = 2;
/// 단계별 필요 여유 공간.
pub const VENV_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MODEL_BYTES: u64 = 1024 * 1024 * 1024;
pub const REQUIRED_FREE_BYTES: u64 = VENV_BYTES + MODEL_BYTES;
pub const ALREADY_READY_MESSAGE: &str = "이미 준비되어 있습니다.";
pub const NOT_INITIALIZED_MESSAGE: &str = "먼저 `vox init`을 실행해 주세요.";

const MODEL_READY_MARKER: &str = ".vox-ready";

pub fn sha256_hex(text: &str) -> String {
    InstallerDigest::data(text.as_bytes())
}

/// 모델이 준비됐다는 표지의 내용. 저장소와 리비전이 모두 맞아야 준비된 것으로 본다.
fn model_marker() -> String {
    format!("{BASE_MODEL_REPO}@{BASE_MODEL_REVISION}")
}

#[derive(Debug, Clone)]
pub struct RuntimePaths {
    pub root: PathBuf,
    pub venv: PathBuf,
    pub python: PathBuf,
    pub worker: PathBuf,
    pub lock: PathBuf,
    pub manifest: PathBuf,
    pub model_directory: PathBuf,
}

impl RuntimePaths {
    pub fn for_home(home: &Path) -> Self {
        let settings = home.join(".vox");
        let root = settings.join("runtime");
        let venv = root.join("venv");
        RuntimePaths {
            python: venv.join("bin/python"),
            worker: root.join("worker.py"),
            lock: root.join("requirements.lock"),
            manifest: root.join("runtime.json"),
            model_directory: settings.join("models/supertonic-3"),
            venv,
            root,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeManifest {
    pub worker_sha256: String,
    pub lock_sha256: String,
    pub python: String,
    pub model_repo: String,
    pub model_revision: String,
}

impl RuntimeManifest {
    fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    fn current() -> Self {
        RuntimeManifest {
            worker_sha256: sha256_hex(WORKER_SOURCE),
            lock_sha256: sha256_hex(LOCK_SOURCE),
            python: PYTHON_VERSION.to_string(),
            model_repo: BASE_MODEL_REPO.to_string(),
            model_revision: BASE_MODEL_REVISION.to_string(),
        }
    }
}

/// 디스크 위 런타임 상태. 핸드셰이크 없이 파일·해시만 본다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeState {
    pub venv_python: bool,
    /// 매니페스트가 기록한 Python 버전이 지금 요구와 같은지. 다르면 venv를 다시 만든다.
    pub python_current: bool,
    pub worker_current: bool,
    /// 잠금 파일과 매니페스트의 잠금 해시만 본다.
    pub lock_current: bool,
    pub model_ready: bool,
}

impl RuntimeState {
    pub fn inspect(paths: &RuntimePaths) -> Self {
        let manifest = RuntimeManifest::load(&paths.manifest);
        let current = RuntimeManifest::current();
        let file_matches = |path: &Path, expected: &str| {
            fs::read_to_string(path).is_ok_and(|text| sha256_hex(&text) == expected)
        };
        RuntimeState {
            venv_python: paths.python.is_file(),
            python_current: manifest
                .as_ref()
                .is_some_and(|m| m.python == PYTHON_VERSION),
            worker_current: file_matches(&paths.worker, &current.worker_sha256)
                && manifest.as_ref().is_some_and(|m| {
                    m.worker_sha256 == current.worker_sha256
                        && m.model_repo == current.model_repo
                        && m.model_revision == current.model_revision
                }),
            lock_current: file_matches(&paths.lock, &current.lock_sha256)
                && manifest
                    .as_ref()
                    .is_some_and(|m| m.lock_sha256 == current.lock_sha256),
            model_ready: fs::read_to_string(paths.model_directory.join(MODEL_READY_MARKER))
                .is_ok_and(|marker| marker.trim() == model_marker())
                && paths.model_directory.join("config.json").is_file(),
        }
    }

    pub fn healthy(&self) -> bool {
        self.venv_python
            && self.python_current
            && self.worker_current
            && self.lock_current
            && self.model_ready
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeInitError {
    UvMissing,
    DiskSpace { free: u64, needed: u64 },
    InstallFailed(String),
    ModelDownloadFailed(String),
    HandshakeFailed(String),
}

impl RuntimeInitError {
    /// 화면과 `last-error.json`이 함께 쓰는 `runtime/<code>` 형식의 코드.
    pub fn code(&self) -> &'static str {
        match self {
            Self::UvMissing => "runtime/uv_missing",
            Self::DiskSpace { .. } => "runtime/disk_space",
            Self::InstallFailed(_) => "runtime/install_failed",
            Self::ModelDownloadFailed(_) => "runtime/model_download_failed",
            Self::HandshakeFailed(_) => "runtime/handshake_failed",
        }
    }

    /// 화면에 보이는 경어체 안내. 상세 원인은 포함하지 않는다.
    pub fn message(&self) -> String {
        match self {
            Self::UvMissing => format!(
                "uv를 찾을 수 없습니다. `brew install uv`로 설치한 뒤 다시 실행해 주세요. ({})",
                self.code()
            ),
            Self::DiskSpace { needed, .. } => format!(
                "디스크 여유 공간이 부족합니다. 약 {}GB를 확보한 뒤 다시 실행해 주세요. ({})",
                needed.div_ceil(1024 * 1024 * 1024),
                self.code()
            ),
            Self::InstallFailed(_) => format!(
                "런타임 설치에 실패했습니다. 잠시 뒤 `vox init --repair`로 다시 시도해 주세요. ({})",
                self.code()
            ),
            Self::ModelDownloadFailed(_) => format!(
                "모델을 내려받지 못했습니다. 네트워크를 확인하고 `vox init --repair`로 이어받아 주세요. ({})",
                self.code()
            ),
            Self::HandshakeFailed(_) => format!(
                "음성 워커가 시작되지 않았습니다. `vox init --repair`로 다시 시도해 주세요. ({})",
                self.code()
            ),
        }
    }

    /// `last-error.json`에만 남기는 상세(Debug) 원인.
    pub fn detail(&self) -> String {
        match self {
            Self::UvMissing => "uv not found on PATH or standard locations".to_string(),
            Self::DiskSpace { free, needed } => format!("free={free} needed={needed}"),
            Self::InstallFailed(cause)
            | Self::ModelDownloadFailed(cause)
            | Self::HandshakeFailed(cause) => cause.clone(),
        }
    }

    /// `Diagnostics::record_error(component, code, message)`의 앞 두 인자.
    pub fn record_parts(&self) -> (&'static str, &'static str) {
        ("runtime", self.code().trim_start_matches("runtime/"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeInitOutcome {
    AlreadyReady,
    Prepared,
}

/// 외부 프로세스·디스크 조회. 테스트는 가짜로 바꾼다.
pub trait RuntimeCommands {
    fn find_uv(&self) -> Option<PathBuf>;
    fn free_bytes(&self, path: &Path) -> Option<u64>;
    /// 프로그램을 끝까지 실행한다. 실패하면 종료 상태와 stderr 끝부분을 돌려준다.
    fn run(&self, program: &Path, arguments: &[String]) -> Result<(), String>;
    /// `worker.py serve`를 띄워 `ready` 이벤트를 기다린 뒤 종료한다.
    fn handshake(&self, python: &Path, worker: &Path, model_directory: &Path)
        -> Result<(), String>;
}

/// 이번 실행이 다시 해야 하는 단계.
#[derive(Debug, Clone, Copy)]
struct Needs {
    venv: bool,
    packages: bool,
    model: bool,
    /// 모델 파일이 디스크에 아직 없어 공간이 더 필요한지. 이어받기만 하면 false다.
    model_space: bool,
    /// 핸드셰이크 실패 뒤 복구에서는 캐시를 믿지 않고 모델을 다시 받는다.
    force_download: bool,
}

impl Needs {
    fn from_state(state: &RuntimeState) -> Self {
        let venv = !state.venv_python || !state.python_current;
        Needs {
            venv,
            packages: venv || !state.lock_current,
            model: !state.model_ready,
            model_space: !state.model_ready,
            force_download: false,
        }
    }

    /// 핸드셰이크가 실패한 뒤의 복구. 모델은 이미 있거나 방금 받았으니 이어받기만 한다.
    fn rebuild() -> Self {
        Needs {
            venv: true,
            packages: true,
            model: true,
            model_space: false,
            force_download: true,
        }
    }

    /// 남은 단계가 필요로 하는 디스크 여유만 센다.
    fn required_bytes(&self) -> u64 {
        let venv = if self.packages { VENV_BYTES } else { 0 };
        let model = if self.model_space { MODEL_BYTES } else { 0 };
        venv + model
    }
}

pub struct RuntimeInit<'a> {
    home: PathBuf,
    paths: RuntimePaths,
    commands: &'a dyn RuntimeCommands,
}

impl<'a> RuntimeInit<'a> {
    pub fn new(home: &Path, commands: &'a dyn RuntimeCommands) -> Self {
        RuntimeInit {
            home: home.to_path_buf(),
            paths: RuntimePaths::for_home(home),
            commands,
        }
    }

    /// 어긋나거나 빠진 단계만 다시 하고, 마지막에는 항상 핸드셰이크한다.
    /// `repair`면 핸드셰이크 실패 시 venv를 지우고 처음부터 다시 만든 뒤 한 번 더 확인한다(모델은 이어받기).
    pub fn run(
        &self,
        repair: bool,
        progress: &dyn Fn(&str),
    ) -> Result<RuntimeInitOutcome, RuntimeInitError> {
        use crate::tts_engine::TtsEngine;
        let outcome = self.run_base(repair, progress)?;
        let config =
            crate::VoxConfiguration::load(&crate::VoxPaths::for_home(&self.home).config_url);
        if config.english_engine == TtsEngine::Kokoro && !TtsEngine::Kokoro.model_ready(&self.home)
        {
            download_extra_model(
                &self.home,
                TtsEngine::Kokoro,
                &self.paths,
                self.commands,
                progress,
            )?;
            return Ok(RuntimeInitOutcome::Prepared);
        }
        Ok(outcome)
    }

    fn run_base(
        &self,
        repair: bool,
        progress: &dyn Fn(&str),
    ) -> Result<RuntimeInitOutcome, RuntimeInitError> {
        let state = RuntimeState::inspect(&self.paths);
        let needs = Needs::from_state(&state);

        progress("uv를 확인하고 있습니다.");
        // 할 일이 없으면 uv 없이도 핸드셰이크는 한다.
        let uv = || self.commands.find_uv().ok_or(RuntimeInitError::UvMissing);
        let mut prepared = false;
        if needs.packages || needs.model {
            self.prepare(&uv()?, needs, progress)?;
            prepared = true;
        } else if !state.worker_current {
            self.refresh_worker()
                .map_err(RuntimeInitError::InstallFailed)?;
            prepared = true;
        }

        progress("워커를 확인하고 있습니다. 처음에는 20초쯤 걸립니다.");
        match self.handshake() {
            Ok(()) => return Ok(Self::outcome(prepared)),
            Err(failure) if !repair => return Err(failure),
            Err(_) => {}
        }
        progress("워커가 시작되지 않아 환경을 다시 만들고 있습니다.");
        self.prepare(&uv()?, Needs::rebuild(), progress)?;
        self.handshake()?;
        Ok(RuntimeInitOutcome::Prepared)
    }

    fn outcome(prepared: bool) -> RuntimeInitOutcome {
        if prepared {
            RuntimeInitOutcome::Prepared
        } else {
            RuntimeInitOutcome::AlreadyReady
        }
    }

    fn handshake(&self) -> Result<(), RuntimeInitError> {
        let paths = &self.paths;
        self.commands
            .handshake(&paths.python, &paths.worker, &paths.model_directory)
            .map_err(RuntimeInitError::HandshakeFailed)
    }

    /// 워커 파일만 낡았을 때 다시 쓴다(패키지는 그대로다).
    fn refresh_worker(&self) -> Result<(), String> {
        refresh_worker_files(&self.paths)
    }

    fn prepare(
        &self,
        uv: &Path,
        needs: Needs,
        progress: &dyn Fn(&str),
    ) -> Result<(), RuntimeInitError> {
        let paths = &self.paths;
        self.check_disk_space(needs.required_bytes())?;

        let install_failed = RuntimeInitError::InstallFailed;
        let text = |path: &Path| path.to_string_lossy().to_string();
        fs::create_dir_all(&paths.root).map_err(|e| install_failed(e.to_string()))?;

        if needs.venv {
            progress("Python 3.12 환경을 만들고 있습니다.");
            // 반쯤 남은 디렉터리가 있으면 `uv venv`가 실패하거나 낡은 패키지가 남는다.
            if paths.venv.exists() {
                fs::remove_dir_all(&paths.venv).map_err(|e| install_failed(e.to_string()))?;
            }
            // 매니페스트는 설치 성공 뒤에만 다시 쓴다. 남겨 두면 설치가 실패해도 정상으로 보인다.
            if paths.manifest.exists() {
                fs::remove_file(&paths.manifest).map_err(|e| install_failed(e.to_string()))?;
            }
            self.commands
                .run(
                    uv,
                    &["python".into(), "install".into(), PYTHON_VERSION.into()],
                )
                .map_err(install_failed)?;
            self.commands
                .run(
                    uv,
                    &[
                        "venv".into(),
                        text(&paths.venv),
                        "--python".into(),
                        PYTHON_VERSION.into(),
                    ],
                )
                .map_err(install_failed)?;
        }

        if needs.packages {
            progress("패키지를 설치하고 있습니다.");
            write_file(&paths.lock, LOCK_SOURCE).map_err(install_failed)?;
            // sync는 잠금에 없는 패키지를 지워 잠금과 정확히 일치시킨다.
            self.commands
                .run(
                    uv,
                    &[
                        "pip".into(),
                        "sync".into(),
                        "--require-hashes".into(),
                        text(&paths.lock),
                        "--python".into(),
                        text(&paths.python),
                    ],
                )
                .map_err(install_failed)?;
        }

        self.refresh_worker().map_err(install_failed)?;

        if needs.model {
            progress("모델을 내려받고 있습니다. 몇 분 걸릴 수 있습니다.");
            let download_failed = RuntimeInitError::ModelDownloadFailed;
            fs::create_dir_all(&paths.model_directory)
                .map_err(|e| download_failed(e.to_string()))?;
            self.commands
                .run(
                    &paths.python,
                    &[
                        "-I".into(),
                        text(&paths.worker),
                        "download".into(),
                        BASE_MODEL_REPO.into(),
                        text(&paths.model_directory),
                        "--revision".into(),
                        BASE_MODEL_REVISION.into(),
                    ]
                    .into_iter()
                    .chain(needs.force_download.then(|| "--force".to_string()))
                    .collect::<Vec<String>>(),
                )
                .map_err(download_failed)?;
            write_file(
                &paths.model_directory.join(MODEL_READY_MARKER),
                &model_marker(),
            )
            .map_err(download_failed)?;
        }
        Ok(())
    }

    fn check_disk_space(&self, needed: u64) -> Result<(), RuntimeInitError> {
        let probe = nearest_existing(&self.paths.root);
        if let Some(free) = self.commands.free_bytes(&probe) {
            if free < needed {
                return Err(RuntimeInitError::DiskSpace { free, needed });
            }
        }
        Ok(())
    }
}

/// UI에서 고른 모델 하나만 준비한다. 추가 모델도 기본 Supertonic 런타임이 필요하다.
pub fn download_ui_model(
    home: &Path,
    engine: crate::tts_engine::TtsEngine,
    commands: &dyn RuntimeCommands,
    progress: &dyn Fn(&str),
) -> Result<(), RuntimeInitError> {
    let runtime = RuntimeInit::new(home, commands);
    if !RuntimeState::inspect(&runtime.paths).healthy() {
        runtime.run_base(false, progress)?;
    }
    if engine == crate::tts_engine::TtsEngine::Supertonic || engine.model_ready(home) {
        return Ok(());
    }
    download_extra_model(home, engine, &runtime.paths, commands, progress)
}

fn download_extra_model(
    home: &Path,
    engine: crate::tts_engine::TtsEngine,
    paths: &RuntimePaths,
    commands: &dyn RuntimeCommands,
    progress: &dyn Fn(&str),
) -> Result<(), RuntimeInitError> {
    let directory = engine.model_directory(home);
    let needed = engine.model_bytes();
    if let Some(free) = commands.free_bytes(&nearest_existing(&directory)) {
        if free < needed {
            return Err(RuntimeInitError::DiskSpace { free, needed });
        }
    }
    let failed = RuntimeInitError::ModelDownloadFailed;
    fs::create_dir_all(&directory).map_err(|e| failed(e.to_string()))?;
    progress(&format!(
        "{} 모델을 내려받고 있습니다. 몇 분 걸릴 수 있습니다.",
        engine.label()
    ));
    // A partial download can restore missing files before verification has completed.
    let marker = directory.join(MODEL_READY_MARKER);
    if marker.exists() {
        fs::remove_file(marker).map_err(|e| failed(e.to_string()))?;
    }
    let model = engine.model();
    let text = |path: &Path| path.to_string_lossy().to_string();
    commands
        .run(
            &paths.python,
            &[
                "-I".into(),
                text(&paths.worker),
                "download".into(),
                model.repo.into(),
                text(&directory),
                "--revision".into(),
                model.revision.into(),
            ],
        )
        .map_err(failed)?;
    engine
        .mark_model_ready(home)
        .map_err(|e| failed(e.to_string()))
}

/// `vox restart` 전에 설정에서 쓰는 supertonic 외 엔진 중 모델이 없는 것을 받는다. 엔진마다 결과를 돌려준다.
/// 런타임(venv)이 없으면 아무것도 하지 않는다(`vox init`이 먼저다). 데몬은 내려받지 않는다.
pub fn download_selected_models(
    home: &Path,
    configuration: &crate::VoxConfiguration,
    commands: &dyn RuntimeCommands,
    progress: &dyn Fn(&str),
) -> Vec<(crate::tts_engine::TtsEngine, Result<(), RuntimeInitError>)> {
    use crate::tts_engine::TtsEngine;
    let paths = RuntimePaths::for_home(home);
    if !paths.python.exists() {
        return Vec::new();
    }
    let mut wanted = vec![configuration.korean_engine, configuration.english_engine];
    wanted.dedup();
    wanted
        .into_iter()
        .filter(|engine| *engine != TtsEngine::Supertonic && !engine.model_ready(home))
        .map(|engine| {
            let result = download_extra_model(home, engine, &paths, commands, progress);
            (engine, result)
        })
        .collect()
}

/// 데몬이 소켓 없이 파킹할 때 남길 (component, code, message).
/// 런타임이 미준비면 `vox init`을, 정상인데도 시작하지 못했으면 재시작 안내를 준다.
pub fn parking_error(runtime_healthy: bool) -> (&'static str, &'static str, String) {
    if runtime_healthy {
        (
            "daemon",
            "start_failed",
            "음성 서비스를 시작하지 못했습니다. `vox restart`로 다시 시도하고, 계속되면 `vox doctor`로 확인해 주세요. (daemon/start_failed)".to_string(),
        )
    } else {
        (
            "runtime",
            "not_initialized",
            NOT_INITIALIZED_MESSAGE.to_string(),
        )
    }
}

fn refresh_worker_files(paths: &RuntimePaths) -> Result<(), String> {
    let manifest =
        serde_json::to_string_pretty(&RuntimeManifest::current()).expect("manifest serializes");
    write_file(&paths.worker, WORKER_SOURCE)?;
    write_file(&paths.manifest, &manifest)
}

/// 데몬 시작 시 호출한다. venv·Python·잠금·모델은 정상이고 `worker.py`만 내장본과 다르면
/// 내장본을 다시 쓰고 매니페스트를 갱신한다(네트워크 없음). 고쳤으면 `Ok(true)`.
pub fn repair_stale_worker(home: &Path) -> Result<bool, String> {
    let paths = RuntimePaths::for_home(home);
    let state = RuntimeState::inspect(&paths);
    let only_worker_stale = state.venv_python
        && state.python_current
        && state.lock_current
        && state.model_ready
        && !state.worker_current;
    if !only_worker_stale {
        return Ok(false);
    }
    refresh_worker_files(&paths)?;
    Ok(true)
}

/// 다른 모듈의 테스트가 정상 런타임을 디스크에 만들 때 쓴다.
#[cfg(test)]
pub(crate) fn write_healthy_runtime_for_test(home: &Path) {
    let paths = RuntimePaths::for_home(home);
    fs::create_dir_all(paths.python.parent().unwrap()).unwrap();
    fs::write(&paths.python, "").unwrap();
    fs::create_dir_all(&paths.model_directory).unwrap();
    fs::write(paths.model_directory.join("config.json"), "{}").unwrap();
    fs::write(
        paths.model_directory.join(MODEL_READY_MARKER),
        model_marker(),
    )
    .unwrap();
    fs::write(&paths.worker, WORKER_SOURCE).unwrap();
    fs::write(&paths.lock, LOCK_SOURCE).unwrap();
    let manifest = serde_json::to_string(&RuntimeManifest::current()).unwrap();
    fs::write(&paths.manifest, manifest).unwrap();
}

fn write_file(path: &Path, content: &str) -> Result<(), String> {
    AtomicInstallerFile::write(content.as_bytes(), path, 0o644).map_err(|e| e.to_string())
}

fn nearest_existing(path: &Path) -> PathBuf {
    path.ancestors()
        .find(|p| p.exists())
        .unwrap_or(Path::new("/"))
        .to_path_buf()
}

/// 실제 프로세스·디스크를 쓰는 구현.
pub struct LiveRuntimeCommands;

impl LiveRuntimeCommands {
    const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(120);
    const STDERR_TAIL_BYTES: usize = 600;

    fn tail(bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes);
        let start = text.len().saturating_sub(Self::STDERR_TAIL_BYTES);
        text[text.ceil_char_boundary(start)..].trim().to_string()
    }
}

/// PATH와 Homebrew·사용자 표준 위치에서 uv를 찾는다.
pub fn find_uv_executable() -> Option<PathBuf> {
    let from_path = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut candidates = from_path;
    candidates.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(Path::new(&home).join(".local/bin"));
    }
    candidates
        .into_iter()
        .map(|dir| dir.join("uv"))
        .find(|path| path.is_file())
}

impl RuntimeCommands for LiveRuntimeCommands {
    fn find_uv(&self) -> Option<PathBuf> {
        find_uv_executable()
    }

    fn free_bytes(&self, path: &Path) -> Option<u64> {
        use std::os::unix::ffi::OsStrExt;
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: c_path는 NUL 종료 문자열이고 stats는 쓰기 가능한 구조체다.
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) };
        (rc == 0).then(|| stats.f_bavail as u64 * stats.f_frsize)
    }

    fn run(&self, program: &Path, arguments: &[String]) -> Result<(), String> {
        let output = Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("{}: {e}", program.display()))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "{} {} -> {}: {}",
                program.display(),
                arguments.first().map(String::as_str).unwrap_or(""),
                output.status,
                Self::tail(&output.stderr)
            ))
        }
    }

    fn handshake(
        &self,
        python: &Path,
        worker: &Path,
        model_directory: &Path,
    ) -> Result<(), String> {
        use std::io::{BufRead, BufReader, Read};
        use std::sync::{Arc, Mutex};
        let mut child = Command::new(python)
            .args(["-I"])
            .arg(worker)
            .arg("serve")
            .arg(model_directory)
            .env("HF_HUB_OFFLINE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", python.display()))?;
        let stdout = child.stdout.take().expect("stdout piped");
        let mut stderr = child.stderr.take().expect("stderr piped");

        // stderr를 계속 비우지 않으면 파이프(약 64KB)가 차서 워커가 멈춘다. 꼬리만 남긴다.
        let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
        let tail_writer = tail.clone();
        let stderr_thread = std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(read) = stderr.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                let mut kept = tail_writer.lock().unwrap();
                kept.extend_from_slice(&buffer[..read]);
                let excess = kept.len().saturating_sub(Self::STDERR_TAIL_BYTES * 4);
                kept.drain(..excess);
            }
        });

        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
                    continue;
                };
                if value["event"] == "ready" {
                    let _ = sender.send(value["protocol"].as_u64());
                    return;
                }
            }
        });
        let ready = receiver.recv_timeout(Self::HANDSHAKE_TIMEOUT);
        // stdin을 닫으면(EOF) 워커가 스스로 끝난다. 늦으면 강제 종료한다.
        drop(child.stdin.take());
        let outcome = match ready {
            Ok(Some(WORKER_PROTOCOL)) => Ok(()),
            Ok(other) => Err(format!("지원하지 않는 protocol: {other:?}")),
            Err(_) => Err("ready 이벤트 없음".to_string()),
        };
        if outcome.is_ok() {
            for _ in 0..50 {
                if child.try_wait().ok().flatten().is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let _ = child.kill();
        let status = child.wait().map_err(|e| e.to_string())?;
        let _ = stderr_thread.join();
        outcome.map_err(|reason| {
            let tail = Self::tail(&tail.lock().unwrap());
            format!("{reason} ({status}): {tail}")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tts_engine::TtsEngine;
    use std::cell::RefCell;

    const GIB: u64 = 1024 * 1024 * 1024;

    struct Fake {
        uv: Option<PathBuf>,
        free: Option<u64>,
        fail_on: Option<&'static str>,
        /// 호출 순서대로 쓰는 핸드셰이크 결과. 비면 성공이다.
        handshakes: RefCell<Vec<bool>>,
        /// (라벨, 프로그램 이름 + 인자 전체)
        calls: RefCell<Vec<(String, Vec<String>)>>,
        venv_existed_at_venv_call: RefCell<Option<bool>>,
    }

    impl Fake {
        fn ok() -> Self {
            Fake {
                uv: Some(PathBuf::from("/fake/uv")),
                free: Some(REQUIRED_FREE_BYTES * 2),
                fail_on: None,
                handshakes: RefCell::new(Vec::new()),
                calls: RefCell::new(Vec::new()),
                venv_existed_at_venv_call: RefCell::new(None),
            }
        }
        fn handshake_results(self, results: &[bool]) -> Self {
            *self.handshakes.borrow_mut() = results.to_vec();
            self
        }
        fn labels(&self) -> Vec<String> {
            self.calls.borrow().iter().map(|(l, _)| l.clone()).collect()
        }
        fn args_of(&self, label: &str) -> Vec<String> {
            self.calls
                .borrow()
                .iter()
                .find(|(l, _)| l == label)
                .unwrap_or_else(|| panic!("호출 없음: {label}"))
                .1
                .clone()
        }
    }

    impl RuntimeCommands for Fake {
        fn find_uv(&self) -> Option<PathBuf> {
            self.uv.clone()
        }
        fn free_bytes(&self, _: &Path) -> Option<u64> {
            self.free
        }
        fn run(&self, program: &Path, arguments: &[String]) -> Result<(), String> {
            let is_uv = program.ends_with("uv");
            let label = if is_uv {
                let n = if arguments[0] == "venv" { 1 } else { 2 };
                format!("uv {}", arguments[..n].join(" "))
            } else {
                format!("py {}", arguments.get(2).cloned().unwrap_or_default())
            };
            let mut full = vec![program.file_name().unwrap().to_string_lossy().to_string()];
            full.extend(arguments.iter().cloned());
            self.calls.borrow_mut().push((label.clone(), full));
            if self.fail_on.is_some_and(|f| label.starts_with(f)) {
                return Err("secret detail".to_string());
            }
            if label == "uv venv" {
                let venv = Path::new(&arguments[1]);
                *self.venv_existed_at_venv_call.borrow_mut() = Some(venv.exists());
                fs::create_dir_all(venv.join("bin")).unwrap();
                fs::write(venv.join("bin/python"), "").unwrap();
            }
            if label == "py download" {
                let dir = Path::new(&arguments[4]);
                fs::write(dir.join("config.json"), "{}").unwrap();
            }
            Ok(())
        }
        fn handshake(&self, _: &Path, _: &Path, _: &Path) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(("handshake".to_string(), vec![]));
            let mut queue = self.handshakes.borrow_mut();
            let ok = if queue.is_empty() {
                true
            } else {
                queue.remove(0)
            };
            ok.then_some(()).ok_or("no ready".to_string())
        }
    }

    fn home() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn init(home: &Path, fake: &Fake) -> Result<RuntimeInitOutcome, RuntimeInitError> {
        RuntimeInit::new(home, fake).run_base(false, &|_| {})
    }

    fn repair(home: &Path, fake: &Fake) -> Result<RuntimeInitOutcome, RuntimeInitError> {
        RuntimeInit::new(home, fake).run_base(true, &|_| {})
    }

    /// 한 번 완전히 준비한 홈.
    fn prepared_home() -> (tempfile::TempDir, RuntimePaths) {
        let dir = home();
        init(dir.path(), &Fake::ok()).unwrap();
        let paths = RuntimePaths::for_home(dir.path());
        (dir, paths)
    }

    fn edit_manifest(paths: &RuntimePaths, edit: impl FnOnce(&mut RuntimeManifest)) {
        let mut manifest = RuntimeManifest::load(&paths.manifest).unwrap();
        edit(&mut manifest);
        fs::write(&paths.manifest, serde_json::to_string(&manifest).unwrap()).unwrap();
    }

    fn engines(korean: TtsEngine, english: TtsEngine) -> crate::VoxConfiguration {
        crate::VoxConfiguration {
            korean_engine: korean,
            english_engine: english,
            ..Default::default()
        }
    }

    #[test]
    fn fresh_init_downloads_default_english_and_rejects_invalid_snapshot() {
        let dir = home();
        let fake = Fake::ok();
        let result = RuntimeInit::new(dir.path(), &fake).run(false, &|_| {});
        assert!(
            matches!(result, Err(RuntimeInitError::ModelDownloadFailed(error)) if error.contains("checksum mismatch"))
        );
        let model = TtsEngine::Kokoro.model();
        let calls = fake.calls.borrow();
        let (_, args) = calls.last().unwrap();
        assert!(args.iter().any(|arg| arg == model.repo));
        assert!(args.iter().any(|arg| arg == model.revision));
        assert!(!TtsEngine::Kokoro.model_ready(dir.path()));
    }

    #[test]
    fn upgrade_reuses_downloaded_models_and_updates_the_base_manifest() {
        let (dir, paths) = prepared_home();
        crate::tts_engine::fixture_ready_kokoro(dir.path());
        edit_manifest(&paths, |m| {
            m.model_repo = "legacy".into();
            m.model_revision = "old".into();
        });
        let fake = Fake::ok();
        let init = RuntimeInit::new(dir.path(), &fake);
        assert_eq!(init.run(false, &|_| {}), Ok(RuntimeInitOutcome::Prepared));
        assert_eq!(
            init.run(false, &|_| {}),
            Ok(RuntimeInitOutcome::AlreadyReady)
        );
        assert_eq!(fake.labels(), ["handshake", "handshake"]);
        assert_eq!(
            RuntimeManifest::load(&paths.manifest).unwrap().model_repo,
            BASE_MODEL_REPO
        );
    }

    #[test]
    fn init_respects_explicit_english_engine() {
        let dir = home();
        let config = crate::VoxPaths::for_home(dir.path()).config_url;
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(config, r#"{"englishEngine":"supertonic"}"#).unwrap();
        let fake = Fake::ok();
        RuntimeInit::new(dir.path(), &fake)
            .run(false, &|_| {})
            .unwrap();
        assert_eq!(
            fake.labels().iter().filter(|s| *s == "py download").count(),
            1
        );
    }

    #[test]
    fn ui_prepares_supertonic_once_and_skips_a_healthy_runtime() {
        let dir = home();
        let fake = Fake::ok();
        download_ui_model(dir.path(), TtsEngine::Supertonic, &fake, &|_| {}).unwrap();
        assert!(RuntimeState::inspect(&RuntimePaths::for_home(dir.path())).healthy());
        assert_eq!(
            fake.labels()
                .iter()
                .filter(|label| *label == "py download")
                .count(),
            1
        );
        let second = Fake::ok();
        download_ui_model(dir.path(), TtsEngine::Supertonic, &second, &|_| {}).unwrap();
        assert!(second.labels().is_empty());
    }

    #[test]
    fn ui_rejects_an_incomplete_extra_model_and_keeps_the_base_ready() {
        let (dir, _) = prepared_home();
        let fake = Fake::ok();
        assert!(download_ui_model(dir.path(), TtsEngine::Kokoro, &fake, &|_| {}).is_err());
        assert_eq!(fake.labels(), ["py download"]);
        assert!(!TtsEngine::Kokoro.model_ready(dir.path()));
        assert!(TtsEngine::Supertonic.model_ready(dir.path()));
    }

    #[test]
    fn ui_requires_a_working_base_runtime_before_downloading_extra_models() {
        let dir = home();
        let fake = Fake::ok().handshake_results(&[false]);
        let result = download_ui_model(dir.path(), TtsEngine::Kokoro, &fake, &|_| {});
        assert!(matches!(result, Err(RuntimeInitError::HandshakeFailed(_))));
        assert!(!TtsEngine::Kokoro.model_ready(dir.path()));
    }

    #[test]
    fn restart_downloads_only_selected_engines_without_a_ready_model() {
        let (dir, _) = prepared_home();
        let fake = Fake::ok();
        let results = download_selected_models(
            dir.path(),
            &engines(TtsEngine::Supertonic, TtsEngine::Kokoro),
            &fake,
            &|_| {},
        );
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0, TtsEngine::Kokoro);
        assert!(results[0].1.is_err()); // Fake only writes a placeholder config.
        let args = fake.args_of("py download");
        assert!(args.contains(&TtsEngine::Kokoro.model().repo.to_string()));
        assert!(args.contains(&TtsEngine::Kokoro.model().revision.to_string()));
        assert!(TtsEngine::Supertonic.model_ready(dir.path()));
    }

    #[test]
    fn restart_downloads_nothing_for_supertonic_or_without_a_runtime() {
        let (dir, _) = prepared_home();
        let fake = Fake::ok();
        let supertonic = engines(TtsEngine::Supertonic, TtsEngine::Supertonic);
        assert!(download_selected_models(dir.path(), &supertonic, &fake, &|_| {}).is_empty());
        let bare = home();
        let kokoro = engines(TtsEngine::Kokoro, TtsEngine::Supertonic);
        assert!(download_selected_models(bare.path(), &kokoro, &fake, &|_| {}).is_empty());
        assert!(fake.labels().is_empty());
    }

    #[test]
    fn failed_or_cramped_download_leaves_the_engine_unready() {
        let (dir, _) = prepared_home();
        let mut fake = Fake::ok();
        fake.fail_on = Some("py download");
        let kokoro = engines(TtsEngine::Kokoro, TtsEngine::Supertonic);
        let results = download_selected_models(dir.path(), &kokoro, &fake, &|_| {});
        assert!(matches!(
            results[0].1,
            Err(RuntimeInitError::ModelDownloadFailed(_))
        ));
        assert!(!TtsEngine::Kokoro.model_ready(dir.path()));
        let mut cramped = Fake::ok();
        cramped.free = Some(1);
        let results = download_selected_models(dir.path(), &kokoro, &cramped, &|_| {});
        assert!(matches!(
            results[0].1,
            Err(RuntimeInitError::DiskSpace { .. })
        ));
        assert!(cramped.labels().is_empty());
    }

    #[test]
    fn model_revision_is_pinned_to_a_commit_hash() {
        assert_eq!(
            BASE_MODEL_REVISION,
            "724fb5abbf5502583fb520898d45929e62f02c0b"
        );
    }

    #[test]
    fn fresh_init_runs_every_step_with_the_exact_arguments() {
        let dir = home();
        let fake = Fake::ok();
        assert_eq!(init(dir.path(), &fake), Ok(RuntimeInitOutcome::Prepared));
        assert_eq!(
            fake.labels(),
            [
                "uv python install",
                "uv venv",
                "uv pip sync",
                "py download",
                "handshake"
            ]
        );
        let paths = RuntimePaths::for_home(dir.path());
        let text = |p: &Path| p.to_string_lossy().to_string();
        assert_eq!(
            fake.args_of("uv python install"),
            ["uv", "python", "install", "3.12"]
        );
        assert_eq!(
            fake.args_of("uv venv"),
            ["uv", "venv", &text(&paths.venv), "--python", "3.12"]
        );
        assert_eq!(
            fake.args_of("uv pip sync"),
            [
                "uv",
                "pip",
                "sync",
                "--require-hashes",
                &text(&paths.lock),
                "--python",
                &text(&paths.python)
            ]
        );
        assert_eq!(
            fake.args_of("py download"),
            [
                "python",
                "-I",
                &text(&paths.worker),
                "download",
                BASE_MODEL_REPO,
                &text(&paths.model_directory),
                "--revision",
                BASE_MODEL_REVISION
            ]
        );
        assert_eq!(fs::read_to_string(&paths.worker).unwrap(), WORKER_SOURCE);
        assert_eq!(fs::read_to_string(&paths.lock).unwrap(), LOCK_SOURCE);
        let manifest = RuntimeManifest::load(&paths.manifest).unwrap();
        assert_eq!(manifest.model_repo, BASE_MODEL_REPO);
        assert_eq!(manifest.model_revision, BASE_MODEL_REVISION);
        assert_eq!(manifest.worker_sha256, sha256_hex(WORKER_SOURCE));
        let marker = fs::read_to_string(paths.model_directory.join(MODEL_READY_MARKER)).unwrap();
        assert!(marker.contains(BASE_MODEL_REVISION), "{marker}");
        assert!(RuntimeState::inspect(&paths).healthy());
    }

    #[test]
    fn healthy_runtime_still_handshakes_and_reports_already_ready() {
        let (dir, _) = prepared_home();
        let fake = Fake::ok();
        assert_eq!(
            init(dir.path(), &fake),
            Ok(RuntimeInitOutcome::AlreadyReady)
        );
        assert_eq!(fake.labels(), ["handshake"]);
    }

    #[test]
    fn handshake_failure_without_repair_changes_nothing_and_suggests_repair() {
        let (dir, paths) = prepared_home();
        let fake = Fake::ok().handshake_results(&[false]);
        let error = init(dir.path(), &fake).unwrap_err();
        assert_eq!(error.code(), "runtime/handshake_failed");
        assert!(error.message().contains("vox init --repair"));
        assert_eq!(fake.labels(), ["handshake"]);
        assert!(paths.python.is_file());
    }

    #[test]
    fn repair_rebuilds_venv_and_redownloads_after_a_failed_handshake() {
        let (dir, paths) = prepared_home();
        fs::write(paths.venv.join("stale-package"), "old").unwrap();
        let fake = Fake::ok().handshake_results(&[false, true]);
        assert_eq!(repair(dir.path(), &fake), Ok(RuntimeInitOutcome::Prepared));
        assert_eq!(
            fake.labels(),
            [
                "handshake",
                "uv python install",
                "uv venv",
                "uv pip sync",
                "py download",
                "handshake"
            ]
        );
        assert!(!paths.venv.join("stale-package").exists());
        assert!(paths.python.is_file());
        let download = fake.args_of("py download");
        assert_eq!(download.last().map(String::as_str), Some("--force"));
    }

    #[test]
    fn failed_sync_during_repair_does_not_leave_a_runtime_that_looks_healthy() {
        let (dir, paths) = prepared_home();
        let mut fake = Fake::ok().handshake_results(&[false]);
        fake.fail_on = Some("uv pip");
        assert!(repair(dir.path(), &fake).is_err());
        assert!(
            !RuntimeState::inspect(&paths).healthy(),
            "지운 venv 위에 설치가 실패하면 정상으로 보이면 안 된다"
        );
    }

    #[test]
    fn plain_init_never_forces_the_download() {
        let dir = home();
        let fake = Fake::ok();
        init(dir.path(), &fake).unwrap();
        assert!(!fake.args_of("py download").contains(&"--force".to_string()));
    }

    #[test]
    fn repair_gives_up_after_one_rebuild() {
        let (dir, _) = prepared_home();
        let fake = Fake::ok().handshake_results(&[false, false]);
        let error = repair(dir.path(), &fake).unwrap_err();
        assert_eq!(error.code(), "runtime/handshake_failed");
        assert_eq!(
            fake.labels().iter().filter(|l| *l == "handshake").count(),
            2
        );
    }

    #[test]
    fn repair_on_a_healthy_runtime_does_nothing_extra_when_the_handshake_passes() {
        let (dir, _) = prepared_home();
        let fake = Fake::ok();
        assert_eq!(
            repair(dir.path(), &fake),
            Ok(RuntimeInitOutcome::AlreadyReady)
        );
        assert_eq!(fake.labels(), ["handshake"]);
    }

    #[test]
    fn mismatched_lock_resyncs_packages_but_keeps_venv_and_model() {
        let (dir, paths) = prepared_home();
        edit_manifest(&paths, |m| m.lock_sha256 = "stale".to_string());
        let fake = Fake::ok();
        assert_eq!(init(dir.path(), &fake), Ok(RuntimeInitOutcome::Prepared));
        assert_eq!(fake.labels(), ["uv pip sync", "handshake"]);
        assert_eq!(
            RuntimeManifest::load(&paths.manifest).unwrap().lock_sha256,
            sha256_hex(LOCK_SOURCE)
        );
    }

    #[test]
    fn lock_only_change_does_not_require_model_disk_space() {
        let (dir, paths) = prepared_home();
        edit_manifest(&paths, |m| m.lock_sha256 = "stale".to_string());
        let fake = Fake {
            free: Some(VENV_BYTES + GIB / 2),
            ..Fake::ok()
        };
        assert_eq!(init(dir.path(), &fake), Ok(RuntimeInitOutcome::Prepared));

        let fresh = home();
        let fake = Fake {
            free: Some(VENV_BYTES + GIB / 2),
            ..Fake::ok()
        };
        let error = init(fresh.path(), &fake).unwrap_err();
        assert_eq!(error.code(), "runtime/disk_space");
        assert!(fake.labels().is_empty());
    }

    #[test]
    fn model_only_change_does_not_require_venv_disk_space() {
        let (dir, paths) = prepared_home();
        fs::remove_file(paths.model_directory.join(MODEL_READY_MARKER)).unwrap();
        let fake = Fake {
            free: Some(MODEL_BYTES + GIB / 2),
            ..Fake::ok()
        };
        init(dir.path(), &fake).unwrap();
        assert_eq!(fake.labels(), ["py download", "handshake"]);
    }

    #[test]
    fn marker_with_another_revision_downloads_the_model_again() {
        let (dir, paths) = prepared_home();
        fs::write(
            paths.model_directory.join(MODEL_READY_MARKER),
            format!("{BASE_MODEL_REPO}@main"),
        )
        .unwrap();
        assert!(!RuntimeState::inspect(&paths).model_ready);
        let fake = Fake::ok();
        init(dir.path(), &fake).unwrap();
        assert_eq!(fake.labels(), ["py download", "handshake"]);
        assert!(RuntimeState::inspect(&paths).model_ready);
    }

    #[test]
    fn manifest_with_another_python_recreates_the_venv_and_keeps_the_model() {
        let (dir, paths) = prepared_home();
        edit_manifest(&paths, |m| m.python = "3.11".to_string());
        assert!(!RuntimeState::inspect(&paths).healthy());
        let fake = Fake::ok();
        init(dir.path(), &fake).unwrap();
        assert_eq!(
            fake.labels(),
            ["uv python install", "uv venv", "uv pip sync", "handshake"]
        );
        assert!(RuntimeState::inspect(&paths).healthy());
    }

    #[test]
    fn half_made_venv_directory_is_removed_before_uv_venv() {
        let dir = home();
        let paths = RuntimePaths::for_home(dir.path());
        fs::create_dir_all(paths.venv.join("lib")).unwrap();
        fs::write(paths.venv.join("lib/leftover"), "x").unwrap();
        let fake = Fake::ok();
        init(dir.path(), &fake).unwrap();
        assert_eq!(*fake.venv_existed_at_venv_call.borrow(), Some(false));
        assert!(!paths.venv.join("lib/leftover").exists());
    }

    #[test]
    fn stale_worker_is_rewritten_without_touching_packages() {
        let (dir, paths) = prepared_home();
        fs::write(&paths.worker, "old worker").unwrap();
        let fake = Fake::ok();
        assert_eq!(init(dir.path(), &fake), Ok(RuntimeInitOutcome::Prepared));
        assert_eq!(fake.labels(), ["handshake"]);
        assert_eq!(fs::read_to_string(&paths.worker).unwrap(), WORKER_SOURCE);
    }

    #[test]
    fn parking_error_points_to_init_only_when_the_runtime_is_not_ready() {
        let (component, code, message) = parking_error(false);
        assert_eq!((component, code), ("runtime", "not_initialized"));
        assert_eq!(message, NOT_INITIALIZED_MESSAGE);

        let (component, code, message) = parking_error(true);
        assert_eq!((component, code), ("daemon", "start_failed"));
        assert!(message.contains("vox restart") && !message.contains("vox init"));
    }

    #[test]
    fn daemon_start_repairs_only_a_stale_worker_without_network() {
        let (dir, paths) = prepared_home();
        assert_eq!(
            repair_stale_worker(dir.path()),
            Ok(false),
            "정상이면 손대지 않는다"
        );

        fs::write(&paths.worker, "old worker").unwrap();
        assert_eq!(repair_stale_worker(dir.path()), Ok(true));
        assert_eq!(fs::read_to_string(&paths.worker).unwrap(), WORKER_SOURCE);
        assert_eq!(
            RuntimeManifest::load(&paths.manifest)
                .unwrap()
                .worker_sha256,
            sha256_hex(WORKER_SOURCE)
        );
        assert!(RuntimeState::inspect(&paths).healthy());
    }

    #[test]
    fn daemon_start_does_not_paper_over_other_missing_pieces() {
        let (dir, paths) = prepared_home();
        fs::write(&paths.worker, "old worker").unwrap();
        fs::remove_file(paths.model_directory.join(MODEL_READY_MARKER)).unwrap();
        assert_eq!(repair_stale_worker(dir.path()), Ok(false));
        assert_eq!(fs::read_to_string(&paths.worker).unwrap(), "old worker");

        let fresh = home();
        assert_eq!(repair_stale_worker(fresh.path()), Ok(false));
        assert!(!RuntimePaths::for_home(fresh.path()).worker.exists());
    }

    #[test]
    fn lock_state_ignores_the_worker_hash() {
        let (_dir, paths) = prepared_home();
        fs::write(&paths.worker, "old worker").unwrap();
        let state = RuntimeState::inspect(&paths);
        assert!(state.lock_current);
        assert!(!state.worker_current);
        assert!(!state.healthy());
    }

    #[test]
    fn each_failure_maps_to_its_code_and_keeps_detail_out_of_the_message() {
        let cases: Vec<(Fake, &str)> = vec![
            (
                Fake {
                    uv: None,
                    ..Fake::ok()
                },
                "runtime/uv_missing",
            ),
            (
                Fake {
                    free: Some(1024),
                    ..Fake::ok()
                },
                "runtime/disk_space",
            ),
            (
                Fake {
                    fail_on: Some("uv pip"),
                    ..Fake::ok()
                },
                "runtime/install_failed",
            ),
            (
                Fake {
                    fail_on: Some("uv venv"),
                    ..Fake::ok()
                },
                "runtime/install_failed",
            ),
            (
                Fake {
                    fail_on: Some("py download"),
                    ..Fake::ok()
                },
                "runtime/model_download_failed",
            ),
            (
                Fake::ok().handshake_results(&[false]),
                "runtime/handshake_failed",
            ),
        ];
        for (fake, code) in cases {
            let dir = home();
            let error = init(dir.path(), &fake).unwrap_err();
            assert_eq!(error.code(), code);
            assert!(error.message().contains(code));
            let causes = ["secret detail", "no ready"];
            let carries_cause = !matches!(
                error,
                RuntimeInitError::UvMissing | RuntimeInitError::DiskSpace { .. }
            );
            for cause in causes {
                assert!(!error.message().contains(cause));
            }
            // 상세에는 원인이 들어 있어 last-error.json으로 갈 수 있어야 한다.
            assert_eq!(
                carries_cause,
                causes.iter().any(|c| error.detail().contains(c)),
                "{code}: {}",
                error.detail()
            );
        }
    }

    #[test]
    fn disk_space_message_names_the_needed_gigabytes() {
        let message = RuntimeInitError::DiskSpace {
            free: 1,
            needed: 5 * GIB,
        }
        .message();
        assert!(message.contains("5GB"), "{message}");
    }

    #[test]
    fn uv_missing_message_points_to_brew() {
        assert!(RuntimeInitError::UvMissing
            .message()
            .contains("brew install uv"));
        assert_eq!(
            RuntimeInitError::UvMissing.record_parts(),
            ("runtime", "uv_missing")
        );
    }

    fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("fake-python");
        fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn live_handshake(dir: &Path, body: &str) -> Result<(), String> {
        LiveRuntimeCommands.handshake(&script(dir, body), Path::new("worker.py"), dir)
    }

    #[test]
    fn live_handshake_accepts_the_embedded_worker() {
        let dir = home();
        let worker = dir.path().join("worker.py");
        fs::write(&worker, WORKER_SOURCE).unwrap();
        let python = script(dir.path(), "VOX_WORKER_FAKE=1 exec python3 \"$@\"\n");
        LiveRuntimeCommands
            .handshake(&python, &worker, dir.path())
            .unwrap();
    }

    #[test]
    fn live_handshake_failure_carries_the_stderr_tail() {
        let dir = home();
        let error = live_handshake(
            dir.path(),
            "echo first-line >&2\nhead -c 5000 /dev/zero | tr '\\0' x >&2\necho boom >&2\n",
        )
        .unwrap_err();
        assert!(error.contains("boom"), "{error}");
        assert!(!error.contains("first-line"), "꼬리만 남겨야 한다: {error}");
    }

    #[test]
    fn live_handshake_does_not_deadlock_on_chatty_stderr() {
        // 파이프 버퍼(약 64KB)보다 많이 써도 읽어 주지 않으면 워커가 멈춘다.
        let dir = home();
        live_handshake(
            dir.path(),
            "head -c 400000 /dev/zero | tr '\\0' x >&2\necho '{\"event\":\"ready\",\"protocol\":2}'\ncat >/dev/null\n",
        )
        .unwrap();
    }

    #[test]
    fn live_handshake_rejects_an_unknown_protocol() {
        let dir = home();
        for protocol in [1, 3] {
            let ready = serde_json::json!({"event":"ready", "protocol":protocol});
            let error = live_handshake(dir.path(), &format!("echo '{ready}'\ncat >/dev/null\n"))
                .unwrap_err();
            assert!(error.contains("protocol"), "{error}");
        }
    }
}
