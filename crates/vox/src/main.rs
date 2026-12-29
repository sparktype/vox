// vox CLI 진입점 — 서브커맨드 파싱과 실행을 연결한다
use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use vox_core::{
    current_executable_url, session_mute::SessionMuteStore, CliMessages, Control, Diagnostics,
    HookCommandRunner, HostSource, LiveMcpInstallRunner, McpServer, PermissionRelay,
    PermissionRelayError, ProcessLaunchctlRunner, ResidentService, ResidentServiceError,
    RuntimeInstaller, RuntimeInstallerError, ServiceStartResult, UnixSocketClient, UnixSocketError,
    VoxCommand, VoxPaths,
};
mod ui;

use vox_tts::{AudioPlayer, MlxBackend, MlxWorkerCommand};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let command = match VoxCommand::parse(&arguments) {
        Ok(command) => command,
        Err(vox_core::CommandError::Usage(reason)) => {
            eprintln!(
                "명령 형식이 올바르지 않습니다: {reason}\n\n{}",
                VoxCommand::usage_text()
            );
            std::process::exit(64);
        }
    };

    let home = std::env::var("VOX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dirs_home());

    match command {
        VoxCommand::Daemon => run_daemon(&home),
        other => std::process::exit(run_command(other, &home, Output::Cli)),
    }
}

/// 상주형 헤드리스 데몬. 신호(SIGTERM/SIGINT)는 서비스를 멈추고 소켓·pid를 지운 뒤 0으로 종료한다.
fn run_daemon(home: &std::path::Path) -> ! {
    if vox_core::is_foreign_host_running(
        home,
        &|pid| unsafe { libc::kill(pid, 0) == 0 } && Diagnostics::is_vox_process(pid),
    ) {
        println!("{}", CliMessages::ALREADY_RUNNING);
        std::process::exit(0);
    }

    // venv·모델·잠금은 정상이고 워커 파일만 낡았으면 네트워크 없이 내장본으로 다시 쓴다.
    let _ = vox_core::runtime_init::repair_stale_worker(home);
    let runtime = vox_core::runtime_init::RuntimePaths::for_home(home);
    let provider_runtime = runtime.clone();
    let log_home = home.to_path_buf();
    let service: Arc<ResidentService<MlxBackend, AudioPlayer>> = Arc::new(ResidentService::new(
        home.to_path_buf(),
        Box::new(move |_paths| {
            // 런타임·모델이 준비되지 않았으면 `vox init`을 안내하며 파킹한다.
            if vox_core::runtime_init::RuntimeState::inspect(&provider_runtime).healthy() {
                Ok(provider_runtime.model_directory.clone())
            } else {
                Err(vox_core::ProvisioningFailed)
            }
        }),
        Box::new(move |model_directory| {
            let mut command = MlxWorkerCommand::new(
                runtime.python.clone(),
                runtime.worker.clone(),
                model_directory.to_path_buf(),
            );
            command.log_path = Some(VoxPaths::for_home(&log_home).worker_log_url);
            let backend = MlxBackend::new(command);
            backend.warm_up_in_background();
            Ok(backend)
        }),
        Box::new(AudioPlayer::new),
        None,
        None,
    ));

    match service.start() {
        Ok(()) => {}
        Err(ResidentServiceError::AlreadyRunning) => {
            println!("{}", CliMessages::ALREADY_RUNNING);
            std::process::exit(0);
        }
        Err(ResidentServiceError::ModelUnavailable) => {
            // 런타임이 준비됐는데도 시작하지 못했다면 미준비로 기록하지 않는다.
            let runtime_ready = vox_core::runtime_init::RuntimeState::inspect(
                &vox_core::runtime_init::RuntimePaths::for_home(home),
            )
            .healthy();
            let (component, code, message) = vox_core::runtime_init::parking_error(runtime_ready);
            match service.park_without_socket(component, code, &message) {
                Ok(()) => {}
                Err(ResidentServiceError::AlreadyRunning) => {
                    println!("{}", CliMessages::ALREADY_RUNNING);
                    std::process::exit(0);
                }
                Err(error) => {
                    let message = format!("{error:?}");
                    let _ = live_diagnostics(home).record_error("daemon", "start_failed", &message);
                    eprintln!("{}", CliMessages::start_failed("daemon/start_failed"));
                    std::process::exit(1);
                }
            }
        }
        Err(error) => {
            let message = format!("{error:?}");
            let _ = live_diagnostics(home).record_error("daemon", "start_failed", &message);
            eprintln!("{}", CliMessages::start_failed("daemon/start_failed"));
            std::process::exit(1);
        }
    }

    install_termination_handler();
    let watcher_service = service.clone();
    std::thread::spawn(move || loop {
        if TERMINATION_REQUESTED.load(Ordering::SeqCst) {
            watcher_service.stop(true);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    });

    service.wait_until_stopped();
    if let Some(failure) = service.consume_run_failure() {
        let message = format!("{failure:?}");
        let _ = live_diagnostics(home).record_error("daemon", "run_failed", &message);
        eprintln!("{}", CliMessages::daemon_run_failed("daemon/run_failed"));
    }
    std::process::exit(0);
}

static TERMINATION_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_termination_signal(_signal: libc::c_int) {
    TERMINATION_REQUESTED.store(true, Ordering::SeqCst);
}

/// SIGTERM/SIGINT를 신호 안전한 플래그로만 받고, 실제 정리(소켓 종료, pid 제거)는 별도 와처
/// 스레드에서 수행한다 — 시그널 핸들러 안에서 락을 잡지 않기 위함이다.
fn install_termination_handler() {
    // SAFETY: `handle_termination_signal` has the `extern "C" fn(c_int)` signature `signal`
    // expects, and only stores to an `AtomicBool` — safe to call from a signal handler context.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            handle_termination_signal as *const () as usize,
        );
        libc::signal(
            libc::SIGINT,
            handle_termination_signal as *const () as usize,
        );
    }
}

fn dirs_home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"))
}

/// 플래그가 없으면 Codex·Claude·Grok에 더해, `gemini_by_default`면 Gemini도 고른다(Gemini는 옵트인).
fn selected_hosts(
    codex: bool,
    claude: bool,
    grok: bool,
    gemini: bool,
    gemini_by_default: bool,
) -> HashSet<HostSource> {
    if !codex && !claude && !grok && !gemini {
        let mut hosts: HashSet<HostSource> =
            [HostSource::Codex, HostSource::Claude, HostSource::Grok]
                .into_iter()
                .collect();
        if gemini_by_default {
            hosts.insert(HostSource::Gemini);
        }
        return hosts;
    }
    let mut hosts = HashSet::new();
    if gemini {
        hosts.insert(HostSource::Gemini);
    }
    if codex {
        hosts.insert(HostSource::Codex);
    }
    if claude {
        hosts.insert(HostSource::Claude);
    }
    if grok {
        hosts.insert(HostSource::Grok);
    }
    hosts
}

fn make_runtime<'a>(
    home: &std::path::Path,
    source_executable: PathBuf,
    launchctl: &'a ProcessLaunchctlRunner,
) -> RuntimeInstaller<'a> {
    // SAFETY: getuid() takes no arguments and cannot fail.
    let user_id = unsafe { libc::getuid() };
    RuntimeInstaller::new(home.to_path_buf(), source_executable, launchctl, user_id)
        .with_codex_paths(vox_core::CodexPaths::from_environment(home))
}

fn live_diagnostics(home: &std::path::Path) -> Diagnostics<'static> {
    Diagnostics::new(home).with_codex_paths(vox_core::CodexPaths::from_environment(home))
}

fn print_preserved_files(paths: &[String]) {
    for path in paths {
        println!("preserved modified file: {path}");
    }
}

/// `vox init [--repair]`. 항상 핸드셰이크하고, `--repair`는 실패 시 venv를 다시 만든다.
/// 성공하면 LaunchAgent가 있을 때 데몬을 다시 띄워 파킹을 푼다(실패해도 init은 성공이다).
fn run_init(home: &std::path::Path, repair: bool) -> i32 {
    let commands = vox_core::LiveRuntimeCommands;
    let progress = |step: &str| println!("{step}");
    let outcome = match vox_core::RuntimeInit::new(home, &commands).run(repair, &progress) {
        Ok(outcome) => outcome,
        Err(error) => {
            let (component, code) = error.record_parts();
            let _ = live_diagnostics(home).record_error(component, code, &error.detail());
            eprintln!("{}", error.message());
            return 1;
        }
    };
    let diagnostics = live_diagnostics(home);
    match outcome {
        vox_core::RuntimeInitOutcome::AlreadyReady => {
            println!("{}", vox_core::runtime_init::ALREADY_READY_MESSAGE);
            let _ = diagnostics.clear_parking_error();
        }
        vox_core::RuntimeInitOutcome::Prepared => {
            let _ = diagnostics.clear_current_error();
            println!("음성 런타임 준비를 마쳤습니다.");
        }
    }
    // 이미 준비돼 있던 경우에는 데몬이 응답하지 않을 때만(파킹됐을 수 있다) 다시 띄운다.
    let daemon_reachable =
        UnixSocketClient::new(VoxPaths::for_home(home).socket_url).is_reachable();
    if outcome == vox_core::RuntimeInitOutcome::Prepared || !daemon_reachable {
        let launchctl = ProcessLaunchctlRunner::new();
        match make_runtime(home, current_executable_url(), &launchctl).restart() {
            Ok(()) => {
                wait_for_daemon(home);
                println!("{}", CliMessages::RESTARTED);
            }
            Err(RuntimeInstallerError::LaunchAgentMissing) => {}
            Err(error) => {
                let _ = diagnostics.record_error("daemon", "start_failed", &format!("{error:?}"));
                eprintln!("{}", CliMessages::INIT_RESTART_FAILED);
            }
        }
    }
    0
}

#[derive(Clone, Copy)]
enum Output {
    Cli,
    Ui,
}

impl Output {
    fn message<'a>(self, cli: &'a str, ui: &'a str) -> &'a str {
        match self {
            Self::Cli => cli,
            Self::Ui => ui,
        }
    }
}

fn run_command(command: VoxCommand, home: &std::path::Path, output: Output) -> i32 {
    match command {
        VoxCommand::Help => {
            println!("{}", VoxCommand::usage_text());
            0
        }
        VoxCommand::Version => {
            println!("vox {}", vox_core::VoxVersion::CURRENT);
            0
        }
        VoxCommand::Install {
            codex,
            claude,
            grok,
            gemini,
            repair: _, // 설치는 늘 멱등이라 따로 하는 일이 없다. 옛 스크립트 호환을 위해 받기만 한다.
        } => {
            let paths = VoxPaths::for_home(home);
            // 이미 Gemini를 배선했다면 플래그 없는 `install --repair`도 함께 고친다.
            let gemini_installed = vox_core::InstallManifest::load(&paths.install_manifest_url)
                .is_ok_and(|manifest| {
                    manifest
                        .hooks
                        .iter()
                        .any(|owned| owned.host == HostSource::Gemini)
                });
            let hosts = selected_hosts(codex, claude, grok, gemini, gemini_installed);
            let source_executable = current_executable_url();
            let launchctl = ProcessLaunchctlRunner::new();
            let runtime = make_runtime(home, source_executable, &launchctl);
            match runtime.install(&hosts) {
                Ok(result) => {
                    let _ = live_diagnostics(home).clear_current_error_keeping_runtime_parking();
                    let mut names: Vec<&str> = hosts.iter().map(|h| h.as_str()).collect();
                    names.sort();
                    println!("installed: {}", names.join(","));
                    println!("binary: {}", paths.executable_url.display());
                    if result.codex_review_required {
                        println!(
                            "{}",
                            output.message(
                                "Codex에서 /hooks를 열어 vox hook을 검토하고 신뢰하세요.",
                                "Open /hooks in Codex to review and trust the vox hook."
                            )
                        );
                    }
                    print_preserved_files(&result.preserved_modified_files);
                    if let Some(next) =
                        vox_core::install_chime::InstallChime::play_or_next_step(home)
                    {
                        println!(
                            "{}",
                            output.message(next, "Run 'vox init' to prepare the voice runtime.")
                        );
                    }
                    0
                }
                Err(RuntimeInstallerError::ExecutablePathIsDirectory) => {
                    let _ = live_diagnostics(home).record_error(
                        "app",
                        "command_failed",
                        &RuntimeInstallerError::ExecutablePathIsDirectory.description(),
                    );
                    eprintln!(
                        "{}",
                        output.message(
                            CliMessages::EXECUTABLE_PATH_IS_DIRECTORY,
                            "The executable path is a directory."
                        )
                    );
                    1
                }
                Err(error) => {
                    let detail = error.description();
                    let _ = live_diagnostics(home).record_error("app", "command_failed", &detail);
                    eprintln!(
                        "{}",
                        output.message(
                            &CliMessages::command_failed("app/command_failed"),
                            "Installation failed. Run 'vox doctor' (app/command_failed)."
                        )
                    );
                    1
                }
            }
        }
        VoxCommand::Init { repair } => run_init(home, repair),
        VoxCommand::Uninstall {
            codex,
            claude,
            grok,
            gemini,
        } => {
            let hosts = selected_hosts(codex, claude, grok, gemini, true);
            let source_executable = current_executable_url();
            let launchctl = ProcessLaunchctlRunner::new();
            let runtime = make_runtime(home, source_executable, &launchctl);
            match runtime.uninstall(&hosts) {
                Ok(result) => {
                    let mut names: Vec<&str> = hosts.iter().map(|h| h.as_str()).collect();
                    names.sort();
                    println!("uninstalled: {}", names.join(","));
                    print_preserved_files(&result.preserved_modified_files);
                    0
                }
                Err(error) => {
                    let detail = error.description();
                    let _ = live_diagnostics(home).record_error("app", "command_failed", &detail);
                    eprintln!("{}", CliMessages::command_failed("app/command_failed"));
                    1
                }
            }
        }
        VoxCommand::Allow(id) => run_permission_verdict(home, id.as_deref(), true),
        VoxCommand::Deny(id) => run_permission_verdict(home, id.as_deref(), false),
        VoxCommand::Skip { all } => {
            run_control(home, if all { Control::SkipAll } else { Control::Skip })
        }
        VoxCommand::Replay(count) => run_control(home, Control::Replay(count)),
        VoxCommand::Start => run_start(home, output),
        VoxCommand::Stop => run_stop(home, output),
        VoxCommand::Restart => run_restart(home, output),
        VoxCommand::Status { line: false } => {
            println!("{}", live_diagnostics(home).status_text());
            0
        }
        VoxCommand::Status { line: true } => {
            let reachable =
                UnixSocketClient::new(VoxPaths::for_home(home).socket_url).is_reachable();
            println!("{}", live_diagnostics(home).status_line(reachable));
            0
        }
        VoxCommand::Doctor => {
            let diagnostics = live_diagnostics(home);
            let findings = diagnostics.doctor();
            println!("{}", diagnostics.doctor_report_text_from(&findings));
            if findings.iter().any(|f| !f.ok) {
                1
            } else {
                0
            }
        }
        VoxCommand::Session(action) => run_session(home, &action),
        VoxCommand::MovedToUi => {
            eprintln!("{}", CliMessages::MOVED_TO_UI);
            64
        }
        VoxCommand::Hook { source } => {
            let Some(host) = (match source.as_str() {
                "codex" => Some(HostSource::Codex),
                "claude" => Some(HostSource::Claude),
                "grok" => Some(HostSource::Grok),
                "gemini" => Some(HostSource::Gemini),
                _ => None,
            }) else {
                eprintln!("--source는 codex, claude, grok, gemini 중 하나여야 합니다.");
                return 64;
            };
            const MAX_HOOK_INPUT_BYTES: u64 = 1024 * 1024;
            let mut input = Vec::new();
            let read_result = std::io::Read::read_to_end(
                &mut std::io::Read::take(std::io::stdin(), MAX_HOOK_INPUT_BYTES),
                &mut input,
            );
            if read_result.is_err() {
                let _ = std::io::stdout().write_all(b"{}");
                return 0;
            }
            let running_inside_grok = std::env::var_os("GROK_HOOK_EVENT").is_some();
            let output = HookCommandRunner::run_with(&input, host, home, running_inside_grok);
            let _ = std::io::stdout().write_all(&output);
            0
        }
        VoxCommand::Mcp => {
            let paths = VoxPaths::for_home(home);
            let sink = UnixSocketClient::new(paths.socket_url);
            let install_runner =
                LiveMcpInstallRunner::new(home.to_path_buf(), current_executable_url());
            let server = McpServer::new(home.to_path_buf(), sink, install_runner);
            server.run_with_permission_relay(std::io::stdin(), std::io::stdout());
            0
        }
        VoxCommand::Ui => ui::run(
            home,
            |active| live_diagnostics(home).service_state_and_rows(active),
            request_voice_preview,
            ui::Commands {
                start: |home| run_start(home, Output::Ui),
                restart: |home| run_restart(home, Output::Ui),
                stop: |home| run_stop(home, Output::Ui),
                install: |home| {
                    run_command(
                        VoxCommand::Install {
                            codex: false,
                            claude: false,
                            grok: false,
                            gemini: false,
                            repair: false,
                        },
                        home,
                        Output::Ui,
                    )
                },
            },
        ),
        VoxCommand::Daemon => unreachable!("handled in main() before run_command"),
    }
}

fn request_voice_preview(
    home: &std::path::Path,
    voice: String,
    english: bool,
) -> Result<(), &'static str> {
    let paths = VoxPaths::for_home(home);
    let config = vox_core::VoxConfiguration::load(&paths.config_url);
    if config.muted {
        return Err("Audio is muted.");
    }
    let request = vox_core::install_chime::InstallChime::preview(english, voice);
    UnixSocketClient::new(paths.socket_url)
        .submit(&request)
        .map_err(|_| "Preview failed. Check the connection with 'vox doctor'.")
}

fn run_start(home: &std::path::Path, output: Output) -> i32 {
    let source_executable = current_executable_url();
    let launchctl = ProcessLaunchctlRunner::new();
    let runtime = make_runtime(home, source_executable, &launchctl);
    match runtime.start() {
        Ok(ServiceStartResult::AlreadyRunning) => {
            println!(
                "{}",
                output.message(CliMessages::ALREADY_RUNNING, "Daemon is already running.")
            );
            0
        }
        Ok(ServiceStartResult::Started) => {
            wait_for_daemon(home);
            println!(
                "{}",
                output.message(CliMessages::STARTED, "Daemon started.")
            );
            0
        }
        Err(RuntimeInstallerError::LaunchAgentMissing) => {
            eprintln!(
                "{}",
                output.message(
                    CliMessages::LAUNCH_AGENT_MISSING,
                    "LaunchAgent missing. Run 'vox install'."
                )
            );
            1
        }
        Err(error) => {
            let _ = live_diagnostics(home).record_error(
                "daemon",
                "start_failed",
                &format!("{error:?}"),
            );
            eprintln!(
                "{}",
                output.message(
                    &CliMessages::start_failed("daemon/start_failed"),
                    "Failed to start the daemon. Run 'vox doctor' (daemon/start_failed)."
                )
            );
            1
        }
    }
}

/// launchctl은 bootstrap 직후 돌아오지만 데몬은 1초 안팎 뒤에 소켓을 연다. 바로 이어지는 doctor·speak가 실패하지 않도록 기다린다.
fn wait_for_daemon(home: &std::path::Path) {
    let socket = vox_core::VoxPaths::for_home(home).socket_url;
    let _ = vox_core::UnixSocketClient::new(socket)
        .wait_until_reachable(vox_core::UnixSocketClient::STARTUP_WAIT);
}

fn run_restart(home: &std::path::Path, output: Output) -> i32 {
    download_selected_models(home, output);
    let launchctl = ProcessLaunchctlRunner::new();
    let runtime = make_runtime(home, current_executable_url(), &launchctl);
    match runtime.restart() {
        Ok(()) => {
            wait_for_daemon(home);
            println!(
                "{}",
                output.message(CliMessages::RESTARTED, "Daemon restarted.")
            );
            0
        }
        Err(RuntimeInstallerError::LaunchAgentMissing) => {
            eprintln!(
                "{}",
                output.message(
                    CliMessages::LAUNCH_AGENT_MISSING,
                    "LaunchAgent missing. Run 'vox install'."
                )
            );
            1
        }
        Err(error) => {
            let _ = live_diagnostics(home).record_error(
                "daemon",
                "start_failed",
                &format!("{error:?}"),
            );
            eprintln!(
                "{}",
                output.message(
                    &CliMessages::start_failed("daemon/start_failed"),
                    "Failed to start the daemon. Run 'vox doctor' (daemon/start_failed)."
                )
            );
            1
        }
    }
}

/// 설정에서 고른 엔진 모델 중 없는 것을 재시작 전에 받는다.
fn download_selected_models(home: &std::path::Path, output: Output) {
    let configuration = vox_core::VoxConfiguration::load(&VoxPaths::for_home(home).config_url);
    let progress = |step: &str| {
        println!(
            "{}",
            output.message(
                step,
                "Downloading a voice model. This may take a few minutes."
            )
        )
    };
    let results = vox_core::runtime_init::download_selected_models(
        home,
        &configuration,
        &vox_core::LiveRuntimeCommands,
        &progress,
    );
    for (engine, result) in results {
        match result {
            Ok(()) => println!(
                "{} {}",
                engine.label(),
                output.message("모델을 준비했습니다.", "model is ready.")
            ),
            Err(error) => {
                let (component, code) = error.record_parts();
                let _ = live_diagnostics(home).record_error(component, code, &error.detail());
                if let Output::Ui = output {
                    eprintln!(
                        "Could not prepare {}. Run 'vox doctor' ({component}/{code}).",
                        engine.label()
                    );
                    continue;
                }
                eprintln!(
                    "{} 모델을 준비하지 못했습니다. {}",
                    engine.label(),
                    error.message()
                );
            }
        }
    }
}

fn run_stop(home: &std::path::Path, output: Output) -> i32 {
    let source_executable = current_executable_url();
    let launchctl = ProcessLaunchctlRunner::new();
    let runtime = make_runtime(home, source_executable, &launchctl);
    match runtime.stop() {
        Ok(()) => {
            println!(
                "{}",
                output.message(CliMessages::STOPPED, "Daemon stopped.")
            );
            0
        }
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("daemon", "stop_failed", &format!("{error:?}"));
            eprintln!(
                "{}",
                output.message(
                    &CliMessages::stop_failed("daemon/stop_failed"),
                    "Failed to stop the daemon. Run 'vox doctor' (daemon/stop_failed)."
                )
            );
            1
        }
    }
}

fn run_session(home: &std::path::Path, action: &str) -> i32 {
    let store = SessionMuteStore::new(VoxPaths::for_home(home).session_mute_url);
    let now = vox_core::session_state::now_seconds();
    let result = match action {
        "off" => store
            .update(|mutes| mutes.request(true, now))
            .map(|_| println!("{}", CliMessages::SESSION_OFF_PENDING)),
        "on" => store
            .update(|mutes| mutes.request(false, now))
            .map(|_| println!("{}", CliMessages::SESSION_ON_PENDING)),
        "clear" => store
            .update(|mutes| *mutes = Default::default())
            .map(|_| println!("{}", CliMessages::SESSION_CLEARED)),
        _ => {
            let mutes = store.load();
            println!(
                "muted sessions: {}",
                if mutes.muted.is_empty() {
                    "none".to_string()
                } else {
                    mutes.muted.join(", ")
                }
            );
            match mutes.pending {
                Some(pending) => println!(
                    "pending: {} (requested {}s ago)",
                    if pending.mute { "off" } else { "on" },
                    now.saturating_sub(pending.at)
                ),
                None => println!("pending: none"),
            }
            Ok(())
        }
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("app", "command_failed", &format!("{error:?}"));
            eprintln!("{}", CliMessages::command_failed("app/command_failed"));
            1
        }
    }
}

fn run_control(home: &std::path::Path, control: Control) -> i32 {
    match UnixSocketClient::new(VoxPaths::for_home(home).socket_url).send_control(&control) {
        Ok(()) => 0,
        // 구버전 데몬은 제어 프레임을 발화로 읽다 실패해 NAK를 돌려준다.
        Err(UnixSocketError::Rejected) => {
            eprintln!("{}", CliMessages::DAEMON_OUTDATED);
            1
        }
        Err(_) => {
            eprintln!("{}", CliMessages::DAEMON_NOT_RUNNING);
            1
        }
    }
}

fn run_permission_verdict(home: &std::path::Path, request_id: Option<&str>, allow: bool) -> i32 {
    use vox_core::permission_relay::sanitize_terminal_text;
    let relay = PermissionRelay::new(VoxPaths::for_home(home).permissions_directory);
    let now = vox_core::session_state::now_seconds();
    let command = if allow { "allow" } else { "deny" };
    let request = match relay.target(request_id, now) {
        Ok((request, false)) => request,
        Ok((request, true)) => {
            // id 없이 골랐으면 무엇을 판정하는지 보여 주고 한 번 더 묻는다.
            let tool = sanitize_terminal_text(&request.tool_name);
            let description = sanitize_terminal_text(&request.description);
            println!("{}", CliMessages::permission_summary(&tool, &description));
            if !request.input_preview.is_empty() {
                println!("{}", sanitize_terminal_text(&request.input_preview));
            }
            print!("{}", CliMessages::confirm_permission(allow));
            let _ = std::io::stdout().flush();
            let mut answer = String::new();
            let _ = std::io::stdin().read_line(&mut answer);
            if !matches!(answer.trim(), "y" | "Y" | "yes") {
                println!("{}", CliMessages::CANCELLED);
                return 1;
            }
            request
        }
        Err(PermissionRelayError::Ambiguous(pending)) => {
            for request in pending {
                let tool = sanitize_terminal_text(&request.tool_name);
                let description = sanitize_terminal_text(&request.description);
                println!(
                    "  {}  {}",
                    request.request_id,
                    CliMessages::permission_summary(&tool, &description)
                );
            }
            eprintln!("{}", CliMessages::choose_permission(command));
            return 1;
        }
        Err(PermissionRelayError::NotPending) => {
            eprintln!("{}", CliMessages::NO_PENDING_PERMISSION);
            return 1;
        }
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("app", "command_failed", &format!("{error:?}"));
            eprintln!("{}", CliMessages::command_failed("app/command_failed"));
            return 1;
        }
    };
    let decision_now = vox_core::session_state::now_seconds();
    match relay.decide(&request.request_id, allow, decision_now) {
        Ok(_) => {
            println!(
                "{}",
                if allow {
                    CliMessages::PERMISSION_ALLOWED
                } else {
                    CliMessages::PERMISSION_DENIED
                }
            );
            0
        }
        Err(PermissionRelayError::NotPending) => {
            eprintln!("{}", CliMessages::NO_PENDING_PERMISSION);
            1
        }
        Err(error) => {
            let _ =
                live_diagnostics(home).record_error("app", "command_failed", &format!("{error:?}"));
            eprintln!("{}", CliMessages::command_failed("app/command_failed"));
            1
        }
    }
}
