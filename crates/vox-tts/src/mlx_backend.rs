// VoxCPM2 MLX 추론 워커(worker.py)를 자식 프로세스로 띄워 48kHz 스트리밍 합성하는 TtsBackend
use crate::text_prep::{clean_chunk, detect_language, normalize_for_tts};
use crate::text_splitter::TextSplitter;
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vox_core::runtime_init::WORKER_PROTOCOL;
use vox_core::tts_backend::SynthesisOptions;
use vox_core::tts_engine::TtsEngine;
use vox_core::{PcmBuffer, TtsBackend, TtsBackendError};

/// 문장 사이 기본 무음(0.35초 — VoxCPM2 0.3~0.5초 권장 범위).
const INTER_SENTENCE_SILENCE_SECONDS: f64 = 0.35;
static ANCHOR_COUNTER: AtomicU64 = AtomicU64::new(1);
/// 연속 실패가 이만큼 쌓이면 백오프에 들어간다.
const MAX_CONSECUTIVE_FAILURES: u32 = 2;
const BACKOFF: Duration = Duration::from_secs(60);
/// 워커 로그가 이 크기를 넘으면 뒤쪽 `LOG_KEEP_BYTES`만 남긴다.
const LOG_MAX_BYTES: usize = 64 * 1024;
const LOG_KEEP_BYTES: usize = 32 * 1024;

/// 워커 실행 방법. 테스트는 `python`·`worker`에 가짜 워커를 넣는다.
#[derive(Debug, Clone)]
pub struct MlxWorkerCommand {
    pub python: PathBuf,
    pub worker: PathBuf,
    pub model_dir: PathBuf,
    /// 기본 `HF_HUB_OFFLINE=1`에 더할 환경변수.
    pub envs: Vec<(String, String)>,
    pub ready_timeout: Duration,
    /// 요청을 보낸 뒤 첫 이벤트까지 최대 대기. 멈춘 워커가 대기열을 오래 붙잡지 않게 한다.
    pub first_event_timeout: Duration,
    /// 이벤트 사이 최대 대기. 넘으면 워커가 멎은 것으로 본다.
    pub event_timeout: Duration,
    /// 요청 하나(문장 하나)의 전체 처리 시간 상한. `done`이 오지 않는 스트림을 막는다.
    pub request_timeout: Duration,
    /// 워커 stderr를 이어 쓸 파일. `None`이면 읽어서 버린다.
    pub log_path: Option<PathBuf>,
}

impl MlxWorkerCommand {
    pub fn new(python: PathBuf, worker: PathBuf, model_dir: PathBuf) -> Self {
        Self {
            python,
            worker,
            model_dir,
            envs: Vec::new(),
            ready_timeout: Duration::from_secs(120),
            first_event_timeout: Duration::from_secs(30),
            event_timeout: Duration::from_secs(120),
            request_timeout: Duration::from_secs(300),
            log_path: None,
        }
    }
}

/// stderr 파이프를 항상 비우며 `log_path`에 이어 쓴다(교착 방지).
fn drain_stderr(stderr: impl std::io::Read, log_path: Option<PathBuf>) {
    let mut file = log_path.as_ref().and_then(|path| {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        OpenOptions::new().create(true).append(true).open(path).ok()
    });
    let mut size = log_path
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or(0, |m| m.len() as usize);
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let (Some(f), Some(path)) = (file.as_mut(), log_path.as_ref()) else {
            continue;
        };
        if f.write_all(&line).is_err() {
            file = None;
            continue;
        }
        size += line.len();
        if size > LOG_MAX_BYTES {
            if let Ok(bytes) = std::fs::read(path) {
                let tail = &bytes[bytes.len().saturating_sub(LOG_KEEP_BYTES)..];
                let _ = std::fs::write(path, tail);
                size = tail.len();
            }
        }
    }
}

/// 샘플 정화: 비유한 값은 0, 나머지는 [-1, 1]로 자른다.
fn sanitize(samples: &mut [f32]) {
    for s in samples {
        *s = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
}

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    sample_rate: f64,
    next_id: u64,
}

impl Worker {
    fn spawn(cmd: &MlxWorkerCommand) -> Option<Worker> {
        let mut command = Command::new(&cmd.python);
        command
            .arg("-I")
            .arg(&cmd.worker)
            .arg("serve")
            .arg(&cmd.model_dir)
            .env("HF_HUB_OFFLINE", "1")
            .envs(cmd.envs.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().ok()?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take()?;
        if let Some(stderr) = child.stderr.take() {
            let log_path = cmd.log_path.clone();
            std::thread::spawn(move || drain_stderr(stderr, log_path));
        }
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if line.is_err() || tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut worker = Worker {
            child,
            stdin,
            lines,
            sample_rate: 0.0,
            next_id: 0,
        };
        let deadline = Instant::now() + cmd.ready_timeout;
        // 실패하면 worker가 drop되며 자식이 정리된다.
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = worker.lines.recv_timeout(left).ok()?;
            let value: Value = serde_json::from_str(&line).ok()?;
            if value["event"] == "ready" {
                if value["protocol"].as_u64() != Some(WORKER_PROTOCOL) {
                    return None;
                }
                worker.sample_rate = value["sample_rate"]
                    .as_f64()
                    .filter(|rate| rate.is_finite() && *rate > 0.0)?;
                return Some(worker);
            }
        }
    }

    fn send(&mut self, value: &Value) -> bool {
        match self.stdin.as_mut() {
            Some(stdin) => writeln!(stdin, "{value}")
                .and_then(|_| stdin.flush())
                .is_ok(),
            None => false,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.send(&json!({"op": "shutdown"}));
        self.stdin = None; // EOF로도 종료된다
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

enum Fail {
    /// 워커가 죽었거나 프로토콜이 깨졌다. 워커를 버린다.
    Dead,
    /// 워커가 `error` 이벤트로 알렸다. 워커는 살아 있다.
    Reported,
}

type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// 연속 실패 횟수(요청 성공 때만 비운다)와 spawn 금지 시각.
#[derive(Default)]
struct Backoff {
    failures: u32,
    blocked_until: Option<Instant>,
}

pub struct MlxBackend {
    cmd: Arc<MlxWorkerCommand>,
    worker: Arc<Mutex<Option<Worker>>>,
    backoff: Arc<Mutex<Backoff>>,
    clock: Clock,
}

impl MlxBackend {
    pub fn new(cmd: MlxWorkerCommand) -> Self {
        Self::with_clock(cmd, Arc::new(Instant::now))
    }

    /// 백오프 시각 판정에 쓸 시계를 주입한다(테스트용).
    pub fn with_clock(cmd: MlxWorkerCommand, clock: Clock) -> Self {
        Self {
            cmd: Arc::new(cmd),
            worker: Arc::new(Mutex::new(None)),
            backoff: Arc::new(Mutex::new(Backoff::default())),
            clock,
        }
    }

    /// 백오프 중이면 spawn하지 않고 `None`. 실패는 센다.
    fn spawn_checked(
        cmd: &MlxWorkerCommand,
        backoff: &Mutex<Backoff>,
        clock: &Clock,
    ) -> Option<Worker> {
        {
            let mut state = backoff.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(until) = state.blocked_until {
                if clock() < until {
                    return None;
                }
                *state = Backoff::default();
            }
        }
        let worker = Worker::spawn(cmd);
        let mut state = backoff.lock().unwrap_or_else(|e| e.into_inner());
        if worker.is_none() {
            Self::record_failure(&mut state, clock);
        }
        worker
    }

    fn record_failure(state: &mut Backoff, clock: &Clock) {
        state.failures += 1;
        if state.failures >= MAX_CONSECUTIVE_FAILURES {
            state.blocked_until = Some(clock() + BACKOFF);
        }
    }

    /// 데몬 시작을 막지 않고 백그라운드에서 워커를 `ready`까지 띄운다(콜드 로드 약 18초).
    /// 그동안 들어온 발화는 같은 잠금을 기다리므로 준비되면 이어서 합성된다.
    pub fn warm_up_in_background(&self) {
        let (cmd, worker, backoff, clock) = (
            self.cmd.clone(),
            self.worker.clone(),
            self.backoff.clone(),
            self.clock.clone(),
        );
        std::thread::spawn(move || {
            let mut slot = worker.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_none() {
                *slot = Self::spawn_checked(&cmd, &backoff, &clock);
            }
        });
    }

    /// 워커를 미리 띄워 `ready`까지 기다린다. 데몬 시작 시 백그라운드에서 부른다.
    pub fn warm_up(&self) -> Result<(), TtsBackendError> {
        let mut slot = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(
                Self::spawn_checked(&self.cmd, &self.backoff, &self.clock)
                    .ok_or(TtsBackendError::SynthesisFailed)?,
            );
        }
        Ok(())
    }

    /// 요청 하나를 끝까지 처리한다. `Ok(false)`는 sink가 중단을 요청한 것.
    fn run(
        &self,
        worker: &mut Worker,
        request: &Value,
        id: u64,
        continues_first: bool,
        emitted: &mut bool,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<bool, Fail> {
        if !worker.send(request) {
            return Err(Fail::Dead);
        }
        let deadline = Instant::now() + self.cmd.request_timeout;
        let mut cancelled = false;
        let mut first = true;
        let mut got_event = false;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Fail::Dead);
            }
            let gap = if got_event {
                self.cmd.event_timeout
            } else {
                self.cmd.first_event_timeout
            };
            let line = match worker.lines.recv_timeout(left.min(gap)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                    return Err(Fail::Dead)
                }
            };
            got_event = true;
            let value: Value = serde_json::from_str(&line).map_err(|_| Fail::Dead)?;
            if value["id"].as_u64() != Some(id) {
                continue;
            }
            match value["event"].as_str() {
                Some("chunk") if !cancelled => {
                    let mut samples = value["pcm"]
                        .as_str()
                        .and_then(decode_f32_le)
                        .ok_or(Fail::Dead)?;
                    if samples.is_empty() {
                        continue;
                    }
                    sanitize(&mut samples);
                    *emitted = true;
                    // 엔진마다 샘플레이트가 달라 청크에 실려 오면 그것을 쓴다.
                    let sample_rate = value["sample_rate"]
                        .as_f64()
                        .filter(|rate| rate.is_finite() && *rate > 0.0)
                        .unwrap_or(worker.sample_rate);
                    let buffer = PcmBuffer {
                        sample_rate,
                        channels: 1,
                        samples,
                        continues_sentence: continues_first || !first,
                    };
                    first = false;
                    if !sink(buffer) {
                        cancelled = true;
                        if !worker.send(&json!({"op": "cancel", "id": id})) {
                            return Err(Fail::Dead);
                        }
                    }
                }
                Some("done") => return Ok(!cancelled),
                Some("error") => return Err(Fail::Reported),
                _ => {}
            }
        }
    }
}

impl TtsBackend for MlxBackend {
    fn synthesize(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
    ) -> Result<PcmBuffer, TtsBackendError> {
        self.synthesize_with_style(text, voice, speed, None)
    }

    fn synthesize_with_style(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        instruct: Option<&str>,
    ) -> Result<PcmBuffer, TtsBackendError> {
        let mut merged = PcmBuffer {
            sample_rate: 0.0,
            channels: 1,
            samples: Vec::new(),
            continues_sentence: false,
        };
        self.synthesize_sentences_with_style(text, voice, speed, instruct, &mut |buffer| {
            merged.sample_rate = buffer.sample_rate;
            merged.channels = buffer.channels;
            if !buffer.continues_sentence && !merged.samples.is_empty() {
                let gap = (buffer.sample_rate * INTER_SENTENCE_SILENCE_SECONDS).round() as usize
                    * buffer.channels;
                merged.samples.resize(merged.samples.len() + gap, 0.0);
            }
            merged.samples.extend(buffer.samples);
            true
        })?;
        if merged.samples.is_empty() {
            return Err(TtsBackendError::SynthesisFailed);
        }
        Ok(merged)
    }

    fn synthesize_sentences(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
        self.synthesize_sentences_with_style(text, voice, speed, None, sink)
    }

    fn synthesize_sentences_with_style(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        instruct: Option<&str>,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
        let options = SynthesisOptions {
            instruct,
            ..SynthesisOptions::default()
        };
        self.synthesize_sentences_with_options(text, voice, speed, &options, sink)
    }

    fn synthesize_sentences_on(
        &self,
        _requested: TtsEngine,
        text: &str,
        voice: &str,
        speed: f64,
        instruct: Option<&str>,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
        let options = SynthesisOptions {
            instruct,
            ..SynthesisOptions::default()
        };
        self.synthesize_sentences_with_options(text, voice, speed, &options, sink)
    }

    fn synthesize_sentences_with_options(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        options: &SynthesisOptions<'_>,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
        if !vox_core::VoiceCatalog::is_allowed_voice(voice) {
            return Err(TtsBackendError::SynthesisFailed);
        }
        let normalized = normalize_for_tts(text);
        let Some(cleaned) = clean_chunk(&normalized) else {
            return Ok(());
        };
        let speaker = if vox_core::tts_engine::is_valid_custom_voice_id(voice) {
            voice
        } else {
            TtsEngine::VoxCpm2.resolve_voice(voice)
        };
        let lang = detect_language(&cleaned);
        let instruct = options.instruct.map(str::trim).filter(|v| !v.is_empty());
        // 정규화된 줄바꿈·문장 경계에서 120자 이하 청크로 나눈다.
        let sentences: Vec<(String, bool)> =
            TextSplitter::split_sentences_marked(&normalized, TextSplitter::DEFAULT_MAX_CHARS)
                .iter()
                .filter_map(|(s, starts)| clean_chunk(s).map(|c| (c, *starts)))
                .collect();
        if sentences.is_empty() {
            return Ok(());
        }

        // 명시적 참조 음성이 없고 다문장일 때, 같은 발화의 첫 문장 음색을 2번째 문장부터 고정 앵커로 쓴다.
        let anchor_id = (options.reference_audio.is_none() && sentences.len() > 1)
            .then(|| format!("u{}", ANCHOR_COUNTER.fetch_add(1, Ordering::Relaxed)));
        let ref_audio = options
            .reference_audio
            .map(|path| path.to_string_lossy().to_string());
        let cfg_value = options.cfg_value.clamp(1.0, 3.5);
        let inference_timesteps = options.inference_timesteps.clamp(4, 20);

        let mut slot = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        for (sentence, starts_sentence) in &sentences {
            // 죽은 워커는 문장마다 한 번만 다시 띄운다. 그 문장의 소리가 이미 나갔다면 중복 재생을 피하려 재시도하지 않는다.
            let mut emitted = false;
            let mut finished = None;
            for attempt in 0..2 {
                if slot.is_none() {
                    match Self::spawn_checked(&self.cmd, &self.backoff, &self.clock) {
                        Some(worker) => *slot = Some(worker),
                        None => continue,
                    }
                }
                let worker = slot.as_mut().expect("worker ensured above");
                worker.next_id += 1;
                let id = worker.next_id;
                let mut request = json!({
                    "op": "synthesize",
                    "id": id,
                    "text": sentence,
                    "voice": speaker,
                    "instruct": instruct,
                    "speed": speed,
                    "lang": lang,
                    "engine": TtsEngine::VoxCpm2.as_str(),
                    "cfg_value": cfg_value,
                    "inference_timesteps": inference_timesteps,
                });
                if let Some(ref_path) = &ref_audio {
                    request["ref_audio"] = json!(ref_path);
                }
                if let Some(anchor) = &anchor_id {
                    request["anchor_id"] = json!(anchor);
                }
                let outcome = self.run(worker, &request, id, !starts_sentence, &mut emitted, sink);
                match outcome {
                    Ok(keep_going) => {
                        finished = Some(keep_going);
                        break;
                    }
                    Err(Fail::Reported) => return Err(TtsBackendError::SynthesisFailed),
                    Err(Fail::Dead) => {
                        *slot = None;
                        let mut state = self.backoff.lock().unwrap_or_else(|e| e.into_inner());
                        Self::record_failure(&mut state, &self.clock);
                        if emitted || attempt == 1 {
                            break;
                        }
                    }
                }
            }
            match finished {
                Some(true) => {
                    self.backoff
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .failures = 0;
                }
                Some(false) => return Ok(()),
                None => return Err(TtsBackendError::SynthesisFailed),
            }
        }
        Ok(())
    }
}

/// base64(표준, 패딩 선택) → f32 little-endian 샘플. 형식이 틀리면 `None`.
fn decode_f32_le(text: &str) -> Option<Vec<f32>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bytes.len() % 4 != 0 {
        return None;
    }
    Some(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const FAKE: &str = r#"
import sys, os, json, base64, struct, time, threading, queue
mode = os.environ.get("MODE", "normal")
state = os.environ.get("STATE", "")
def out(o):
    sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def pcm(v):
    return base64.b64encode(struct.pack("<4f", v, v, v, v)).decode()
sl = os.environ.get("START_LOG")
if sl:
    open(sl, "a").write("x\n")
if mode == "stderr_flood":
    for _ in range(600):
        sys.stderr.write("E" * 8000 + "\n")
    sys.stderr.write("LAST-MARKER\n"); sys.stderr.flush()
if mode == "no_ready":
    time.sleep(30)
out({"event": "ready", "protocol": 3 if mode == "bad_protocol" else 2, "sample_rate": 48000, "model": "fake"})
q = queue.Queue()
def reader():
    for line in sys.stdin:
        q.put(json.loads(line))
    q.put(None)
threading.Thread(target=reader, daemon=True).start()
while True:
    req = q.get()
    if req is None or req["op"] == "shutdown":
        break
    if req["op"] != "synthesize":
        continue
    i = req["id"]
    log = os.environ.get("REQ_LOG")
    if log:
        open(log, "a").write(json.dumps(req) + "\n")
    if mode in ("crash_1_3", "die_on_second"):
        cf = state + ".count"
        n = (int(open(cf).read()) if os.path.exists(cf) else 0) + 1
        open(cf, "w").write(str(n))
        if n in ((1, 3) if mode == "crash_1_3" else (2,)):
            os._exit(1)
    if mode == "silent":
        continue
    if mode == "crash_always":
        os._exit(1)
    if mode == "crash_once" and not os.path.exists(state):
        open(state, "w").write("x")
        os._exit(1)
    if mode == "error":
        out({"event": "error", "id": i, "code": "boom", "message": "x"})
        continue
    if mode == "rate44":
        out({"event": "chunk", "id": i, "seq": 0, "pcm": pcm(0.5), "sample_rate": 44100})
        out({"event": "done", "id": i, "cancelled": False})
        continue
    if mode == "bad_json":
        sys.stdout.write("not json\n"); sys.stdout.flush()
        continue
    if mode == "die_after_chunk":
        out({"event": "chunk", "id": i, "seq": 0, "pcm": pcm(1)})
        os._exit(1)
    if mode == "endless":
        k = 0
        while True:
            out({"event": "chunk", "id": i, "seq": k, "pcm": pcm(0.5)})
            k += 1
            time.sleep(0.005)
    if mode == "other_id":
        while True:
            out({"event": "chunk", "id": i + 1000, "seq": 0, "pcm": pcm(0.5)})
            time.sleep(0.005)
    if mode == "dirty":
        out({"event": "chunk", "id": i, "seq": 0, "pcm": base64.b64encode(struct.pack("<4f", float("nan"), 3.0, -3.0, 0.25)).decode()})
        out({"event": "chunk", "id": i, "seq": 1, "pcm": ""})
        out({"event": "chunk", "id": i, "seq": 2, "pcm": pcm(float("inf"))})
        out({"event": "done", "id": i, "cancelled": False})
        continue
    if mode == "slow":
        cancelled = False
        for k in range(200):
            try:
                r = q.get(timeout=0.02)
                if r and r["op"] == "cancel":
                    cancelled = True
                    break
            except queue.Empty:
                pass
            out({"event": "chunk", "id": i, "seq": k, "pcm": pcm(0.5)})
        out({"event": "done", "id": i, "cancelled": cancelled})
        continue
    for k in range(3):
        out({"event": "chunk", "id": i, "seq": k, "pcm": pcm((k + 1) / 4)})
    out({"event": "done", "id": i, "cancelled": False})
"#;

    fn backend(name: &str, mode: &str, extra: &[(&str, &Path)]) -> (MlxBackend, PathBuf) {
        let dir = std::env::temp_dir().join(format!("vox-mlx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake_worker.py");
        std::fs::write(&script, FAKE).unwrap();
        let mut cmd = MlxWorkerCommand::new("python3".into(), script, dir.clone());
        cmd.envs.push(("MODE".into(), mode.into()));
        cmd.envs
            .push(("STATE".into(), dir.join("state").display().to_string()));
        for (k, v) in extra {
            cmd.envs.push((k.to_string(), v.display().to_string()));
        }
        cmd.ready_timeout = Duration::from_secs(5);
        cmd.event_timeout = Duration::from_secs(5);
        (MlxBackend::new(cmd), dir)
    }

    fn clocked(
        name: &str,
        mode: &str,
        extra: &[(&str, &Path)],
    ) -> (MlxBackend, PathBuf, Arc<Mutex<Duration>>) {
        let (b, d) = backend(name, mode, extra);
        let offset = Arc::new(Mutex::new(Duration::ZERO));
        let base = Instant::now();
        let o = offset.clone();
        let b = MlxBackend::with_clock(
            Arc::try_unwrap(b.cmd).unwrap(),
            Arc::new(move || base + *o.lock().unwrap()),
        );
        (b, d, offset)
    }

    fn lines(p: &Path) -> usize {
        std::fs::read_to_string(p)
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }

    fn collect(b: &MlxBackend) -> (Result<(), TtsBackendError>, Vec<PcmBuffer>) {
        let mut got = Vec::new();
        let r = b.synthesize_sentences("안녕하세요.", "sohee", 0.93, &mut |p| {
            got.push(p);
            true
        });
        (r, got)
    }

    #[test]
    fn sentences_become_one_request_each_with_continues_flags() {
        let log = std::env::temp_dir().join(format!("vox-mlx-sent-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (b, _d) = backend("sent", "normal", &[("REQ_LOG", &log)]);
        let mut flags = Vec::new();
        b.synthesize_sentences(
            "첫째 문장입니다. 둘째 문장입니다.",
            "sohee",
            1.0,
            &mut |p| {
                flags.push(p.continues_sentence);
                true
            },
        )
        .unwrap();
        assert_eq!(flags, vec![false, true, true, false, true, true]);
        assert_eq!(lines(&log), 2);
    }

    #[test]
    fn merged_synthesis_puts_silence_between_sentences() {
        let (b, _d) = backend("merge", "normal", &[]);
        let merged = b.synthesize("첫째. 둘째.", "announcer", 1.0).unwrap();
        let gap = (48_000.0 * INTER_SENTENCE_SILENCE_SECONDS).round() as usize;
        assert_eq!(merged.samples.len(), 4 * 3 * 2 + gap);
    }

    #[test]
    fn sanitizes_nan_out_of_range_and_skips_empty_chunks() {
        let (b, _d) = backend("dirty", "dirty", &[]);
        let mut got = Vec::new();
        b.synthesize_sentences("안녕하세요.", "sohee", 1.0, &mut |p| {
            got.push(p);
            true
        })
        .unwrap();
        assert_eq!(got.len(), 2, "빈 청크는 건너뛴다");
        assert_eq!(got[0].samples, vec![0.0, 1.0, -1.0, 0.25]);
        assert_eq!(got[1].samples, vec![0.0; 4]);
        assert!(got[1].continues_sentence);
    }

    #[test]
    fn backoff_after_two_failures_then_retries_after_cooldown() {
        let log = std::env::temp_dir().join(format!("vox-mlx-bo-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (b, _d, offset) = clocked("backoff", "crash_always", &[("REQ_LOG", &log)]);
        assert_eq!(collect(&b).0, Err(TtsBackendError::SynthesisFailed));
        assert_eq!(lines(&log), 2);
        assert_eq!(collect(&b).0, Err(TtsBackendError::SynthesisFailed));
        assert_eq!(lines(&log), 2, "백오프 중에는 spawn하지 않는다");
        *offset.lock().unwrap() += Duration::from_secs(61);
        assert_eq!(collect(&b).0, Err(TtsBackendError::SynthesisFailed));
        assert_eq!(lines(&log), 4);
    }

    #[test]
    fn warm_up_failures_count_toward_backoff() {
        let log = std::env::temp_dir().join(format!("vox-mlx-wu-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (b, _d, _o) = clocked("warmbo", "bad_protocol", &[("START_LOG", &log)]);
        assert!(b.warm_up().is_err());
        assert!(b.warm_up().is_err());
        assert!(b.warm_up().is_err());
        assert_eq!(lines(&log), 2);
    }

    #[test]
    fn success_resets_failure_counter() {
        // 요청 1·3번째에서 죽는 워커: 실패 1 → 성공(리셋) → 실패 1이므로 백오프 없이 다시 spawn해야 한다.
        let (b, _d) = backend("reset", "crash_1_3", &[]);
        assert_eq!(collect(&b).0, Ok(()));
        assert_eq!(collect(&b).0, Ok(()));
    }

    #[test]
    fn silent_worker_fails_at_first_event_timeout() {
        let (mut b, _d) = backend("silent", "silent", &[]);
        Arc::get_mut(&mut b.cmd).unwrap().first_event_timeout = Duration::from_millis(300);
        let started = Instant::now();
        assert_eq!(collect(&b).0, Err(TtsBackendError::SynthesisFailed));
        // 이벤트 간격 상한(5초)이 쓰였다면 두 번 시도에 10초가 걸린다.
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn retries_next_sentence_when_worker_dies_between_sentences() {
        let log = std::env::temp_dir().join(format!("vox-mlx-between-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (b, _d) = backend("between", "die_on_second", &[("REQ_LOG", &log)]);
        let mut got = Vec::new();
        let r = b.synthesize_sentences(
            "첫째 문장입니다. 둘째 문장입니다.",
            "sohee",
            1.0,
            &mut |p| {
                got.push(p);
                true
            },
        );
        assert_eq!(r, Ok(()));
        assert_eq!(got.len(), 6, "두 문장 모두 재생된다");
        assert_eq!(lines(&log), 3, "둘째 문장만 한 번 재시도");
    }

    #[test]
    fn first_chunk_of_overlong_or_wrapped_piece_continues_sentence() {
        let flags = |text: &str| {
            let (b, _d) = backend("flags", "normal", &[]);
            let mut f = Vec::new();
            b.synthesize_sentences(text, "sohee", 1.0, &mut |p| {
                f.push(p.continues_sentence);
                true
            })
            .unwrap();
            f
        };
        // 160자 초과로 잘린 둘째 조각은 문장 중간이다.
        assert_eq!(
            flags(&"가".repeat(200)),
            vec![false, true, true, true, true, true]
        );
        // 종결부호 없이 끝난 줄 뒤 줄바꿈은 문장 경계가 아니다.
        assert_eq!(
            flags("끝나지 않은 줄\n이어지는 줄입니다."),
            vec![false, true, true, true, true, true]
        );
        // 종결부호로 끝난 줄 뒤는 진짜 경계다.
        assert_eq!(
            flags("끝난 줄입니다.\n다음 줄입니다."),
            vec![false, true, true, false, true, true]
        );
    }

    #[test]
    fn protocol_mismatch_fails() {
        let (b, _d) = backend("proto", "bad_protocol", &[]);
        assert_eq!(b.warm_up(), Err(TtsBackendError::SynthesisFailed));
    }

    #[test]
    fn no_retry_after_audio_was_emitted() {
        let log = std::env::temp_dir().join(format!("vox-mlx-emit-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (b, _d) = backend("emit", "die_after_chunk", &[("REQ_LOG", &log)]);
        let (r, got) = collect(&b);
        assert_eq!(r, Err(TtsBackendError::SynthesisFailed));
        assert_eq!(got.len(), 1);
        assert_eq!(lines(&log), 1);
    }

    #[test]
    fn endless_stream_is_bounded_by_request_timeout() {
        for mode in ["endless", "other_id"] {
            let (mut b, _d) = backend(mode, mode, &[]);
            Arc::get_mut(&mut b.cmd).unwrap().request_timeout = Duration::from_millis(400);
            let started = Instant::now();
            assert_eq!(
                collect(&b).0,
                Err(TtsBackendError::SynthesisFailed),
                "{mode}"
            );
            assert!(started.elapsed() < Duration::from_secs(15), "{mode}");
        }
    }

    #[test]
    fn heavy_stderr_does_not_deadlock_and_log_is_trimmed() {
        let (b, _d) = backend("flood0", "stderr_flood", &[]);
        assert_eq!(collect(&b).0, Ok(()));

        let log = std::env::temp_dir().join(format!("vox-mlx-flood-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (mut b, _d) = backend("flood1", "stderr_flood", &[]);
        Arc::get_mut(&mut b.cmd).unwrap().log_path = Some(log.clone());
        assert_eq!(collect(&b).0, Ok(()));
        std::thread::sleep(Duration::from_millis(300));
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.len() <= LOG_MAX_BYTES, "len={}", text.len());
        assert!(text.contains("LAST-MARKER"));
    }

    #[test]
    fn default_timeouts() {
        let c = MlxWorkerCommand::new("p".into(), "w".into(), "m".into());
        assert_eq!(c.ready_timeout, Duration::from_secs(120));
        assert_eq!(c.request_timeout, Duration::from_secs(300));
        assert_eq!(c.log_path, None);
    }

    #[test]
    fn decodes_base64_f32() {
        // base64 of f32 LE [1.0, -2.0]
        assert_eq!(decode_f32_le("AACAPwAAAMA="), Some(vec![1.0, -2.0]));
        assert_eq!(decode_f32_le("AAC"), None);
        assert_eq!(decode_f32_le("!!!!"), None);
    }

    #[test]
    fn streams_chunks_in_order_with_ready_sample_rate() {
        let (b, _d) = backend("ok", "normal", &[]);
        let (r, got) = collect(&b);
        assert_eq!(r, Ok(()));
        let firsts: Vec<f32> = got.iter().map(|p| p.samples[0]).collect();
        assert_eq!(firsts, vec![0.25, 0.5, 0.75]);
        assert!(got
            .iter()
            .all(|p| p.sample_rate == 48000.0 && p.channels == 1));
        // 같은 워커로 두 번째 요청도 된다.
        assert_eq!(collect(&b).1.len(), 3);
    }

    #[test]
    fn passes_voxcpm2_options_anchor_and_normalized_text_through() {
        let dir0 = std::env::temp_dir().join(format!("vox-mlx-req-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&dir0);
        let (b, _d) = backend("req", "normal", &[("REQ_LOG", &dir0)]);
        let options = SynthesisOptions {
            instruct: Some(" warm studio voice "),
            reference_audio: None,
            cfg_value: 2.3,
            inference_timesteps: 12,
        };
        b.synthesize_sentences_with_options(
            "**첫째** (10GB). 둘째입니다.",
            "F1",
            1.2,
            &options,
            &mut |_| true,
        )
        .unwrap();
        let requests = first_requests(&dir0);
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0]["engine"], "voxcpm2");
        assert_eq!(requests[0]["voice"], "announcer");
        assert_eq!(requests[0]["text"], "첫째, 10 기가바이트.");
        assert_eq!(requests[0]["instruct"], "warm studio voice");
        assert_eq!(requests[0]["cfg_value"], 2.3);
        assert_eq!(requests[0]["inference_timesteps"], 12);
        assert!(requests[0]["anchor_id"].is_string());
        assert_eq!(requests[0]["anchor_id"], requests[1]["anchor_id"]);
        assert!(requests[0].get("ref_audio").is_none());
    }

    fn first_requests(log: &Path) -> Vec<Value> {
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn passes_reference_audio_without_self_anchor_when_cloning() {
        let log = std::env::temp_dir().join(format!("vox-mlx-clone-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let (b, dir) = backend("clone", "normal", &[("REQ_LOG", &log)]);
        let ref_wav = dir.join("announcer.wav");
        std::fs::write(&ref_wav, b"RIFF").unwrap();
        let options = SynthesisOptions {
            instruct: Some("calm tone"),
            reference_audio: Some(&ref_wav),
            cfg_value: 2.0,
            inference_timesteps: 10,
        };
        b.synthesize_sentences_with_options(
            "첫째 문장. 둘째 문장.",
            "custom:announcer",
            1.0,
            &options,
            &mut |_| true,
        )
        .unwrap();
        let requests = first_requests(&log);
        assert_eq!(requests.len(), 2);
        for req in &requests {
            assert_eq!(req["engine"], "voxcpm2");
            assert_eq!(req["voice"], "custom:announcer");
            assert_eq!(req["ref_audio"], ref_wav.to_string_lossy().as_ref());
            assert!(req.get("anchor_id").is_none());
        }
    }

    #[test]
    fn chunk_sample_rate_overrides_the_ready_rate() {
        let (b, _d) = backend("rate44", "rate44", &[]);
        let (r, got) = collect(&b);
        r.unwrap();
        assert!(got.iter().all(|p| p.sample_rate == 44_100.0));
    }

    #[test]
    fn sink_false_cancels_and_worker_stays_usable() {
        let (b, _d) = backend("cancel", "slow", &[]);
        let mut n = 0;
        let started = Instant::now();
        let r = b.synthesize_sentences("안녕하세요.", "sohee", 1.0, &mut |_| {
            n += 1;
            n < 2
        });
        assert_eq!(r, Ok(()));
        assert_eq!(n, 2, "취소 뒤에는 sink를 부르지 않는다");
        assert!(started.elapsed() < Duration::from_secs(3));
        let mut m = 0;
        b.synthesize_sentences("다시.", "sohee", 1.0, &mut |_| {
            m += 1;
            false
        })
        .unwrap();
        assert_eq!(m, 1);
    }

    #[test]
    fn restarts_once_after_worker_death() {
        let (b, _d) = backend("once", "crash_once", &[]);
        let (r, got) = collect(&b);
        assert_eq!(r, Ok(()));
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn two_consecutive_failures_are_reported() {
        let (b, _d) = backend("always", "crash_always", &[]);
        assert_eq!(collect(&b).0, Err(TtsBackendError::SynthesisFailed));
    }

    #[test]
    fn error_event_is_synthesis_failure() {
        let (b, _d) = backend("err", "error", &[]);
        assert_eq!(collect(&b).0, Err(TtsBackendError::SynthesisFailed));
    }

    #[test]
    fn invalid_json_line_is_failure() {
        let (b, _d) = backend("badjson", "bad_json", &[]);
        assert_eq!(collect(&b).0, Err(TtsBackendError::SynthesisFailed));
    }

    #[test]
    fn ready_timeout_is_failure() {
        let (mut b, _d) = backend("noready", "no_ready", &[]);
        Arc::get_mut(&mut b.cmd).unwrap().ready_timeout = Duration::from_millis(300);
        let started = Instant::now();
        assert_eq!(b.warm_up(), Err(TtsBackendError::SynthesisFailed));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn unspeakable_text_and_bad_voice() {
        let (b, _d) = backend("misc", "normal", &[]);
        assert_eq!(
            b.synthesize_sentences("🙂", "sohee", 1.0, &mut |_| true),
            Ok(())
        );
        assert_eq!(
            b.synthesize_sentences("hi", "nobody", 1.0, &mut |_| true),
            Err(TtsBackendError::SynthesisFailed)
        );
    }

    /// 실제 worker.py의 가짜 모드(`VOX_WORKER_FAKE=1`)와 MlxBackend가 프로토콜로 맞물리는지 확인한다.
    fn real_worker_backend() -> MlxBackend {
        let worker = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("runtime/worker.py");
        let mut cmd = MlxWorkerCommand::new(
            std::path::PathBuf::from("python3"),
            worker,
            std::path::PathBuf::from("/nonexistent"),
        );
        cmd.envs.push(("VOX_WORKER_FAKE".into(), "1".into()));
        MlxBackend::new(cmd)
    }

    #[test]
    fn real_worker_fake_mode_streams_48khz_chunks() {
        let backend = real_worker_backend();
        let mut chunks = Vec::new();
        backend
            .synthesize_sentences("가나다라마바사아자차", "announcer", 0.93, &mut |b| {
                chunks.push(b);
                true
            })
            .unwrap();
        assert!(!chunks.is_empty());
        assert!(chunks
            .iter()
            .all(|b| b.sample_rate == 48_000.0 && b.channels == 1));
        let seconds: f64 = chunks
            .iter()
            .map(|b| b.samples.len() as f64 / b.sample_rate)
            .sum();
        assert!((seconds - 1.0).abs() < 0.2, "seconds={seconds}");
        assert!(chunks
            .iter()
            .flat_map(|b| &b.samples)
            .any(|s| s.abs() > 0.01));
    }

    #[test]
    fn real_worker_fake_mode_cancels_and_stays_usable() {
        let backend = real_worker_backend();
        let long = "가".repeat(400);
        let mut seen = 0;
        backend
            .synthesize_sentences(&long, "sohee", 0.93, &mut |_| {
                seen += 1;
                false
            })
            .unwrap();
        assert_eq!(seen, 1);
        let mut again = 0;
        backend
            .synthesize_sentences("다시 말합니다", "sohee", 0.93, &mut |_| {
                again += 1;
                true
            })
            .unwrap();
        assert!(again >= 1);
    }
}
