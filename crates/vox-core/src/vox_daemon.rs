// 발화 요청 수신→큐→합성→재생을 묶는 상주 데몬 루프
use crate::audio_player::AudioPlaying;
use crate::configuration::{EmotionMode, VoxConfiguration, VoxMode};
use crate::daemon_control::{Control, DaemonReply, Inbound};
use crate::latency_log::{LatencyEntry, LatencyLog};
use crate::mode_policy::{ModePolicy, SpeechSuppression};
use crate::pronunciation::Pronunciation;
use crate::speech_emotion::{EmotionProsody, SpeechEmotion};
use crate::speech_lane::SpeechLane;
use crate::speech_queue::{QueueDecision, SpeechQueue};
use crate::speech_request::SpeechRequest;
use crate::tts_backend::{PcmBuffer, SynthesisOptions, TtsBackend};
use crate::tts_engine::{resolve_reference_audio, TtsEngine};
use crate::unix_socket::{is_recoverable_accept_error, UnixSocketError};
use crate::voice_catalog::VoiceCatalog;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, PartialEq, Eq)]
pub enum VoxDaemonError {
    MissingRequestSource,
    Accept(UnixSocketError),
}

pub trait SpeechRequestSource: Send + Sync {
    fn accept(&self) -> Result<Inbound, UnixSocketError>;
    fn dispatch(
        &self,
        handler: &mut dyn FnMut(Inbound) -> DaemonReply,
    ) -> Result<(), UnixSocketError> {
        handler(self.accept()?);
        Ok(())
    }
    fn close(&self);
}

/// `(component, code, message)` — 메뉴 진단을 위한 유계 에러 기록.
pub type ErrorRecorder = dyn Fn(&str, &str, &str) + Send + Sync;

struct DaemonState {
    active: Option<SpeechRequest>,
    discard_active: bool,
    shutting_down: bool,
    worker: Option<std::thread::JoinHandle<()>>,
}

pub struct VoxDaemon<B: TtsBackend, A: AudioPlaying> {
    source: Option<Box<dyn SpeechRequestSource>>,
    queue: Arc<SpeechQueue>,
    backend: Arc<B>,
    audio: Arc<A>,
    configuration: Arc<dyn Fn() -> VoxConfiguration + Send + Sync>,
    record_error: Option<Arc<ErrorRecorder>>,
    state: Arc<Mutex<DaemonState>>,
    history: Arc<Mutex<std::collections::VecDeque<SpeechRequest>>>,
    latency_url: Option<std::path::PathBuf>,
    home: Option<std::path::PathBuf>,
}

impl<B: TtsBackend + 'static, A: AudioPlaying + 'static> VoxDaemon<B, A> {
    pub fn new(
        source: Option<Box<dyn SpeechRequestSource>>,
        queue: SpeechQueue,
        backend: B,
        audio: A,
        configuration: impl Fn() -> VoxConfiguration + Send + Sync + 'static,
        record_error: Option<Arc<ErrorRecorder>>,
    ) -> Self {
        VoxDaemon {
            source,
            queue: Arc::new(queue),
            backend: Arc::new(backend),
            audio: Arc::new(audio),
            configuration: Arc::new(configuration),
            record_error,
            state: Arc::new(Mutex::new(DaemonState {
                active: None,
                discard_active: false,
                shutting_down: false,
                worker: None,
            })),
            history: Arc::new(Mutex::new(std::collections::VecDeque::new())),
            latency_url: None,
            home: None,
        }
    }

    /// 재생된 발화마다 지연을 이 JSONL 파일에 남긴다.
    pub fn with_latency_log(mut self, url: std::path::PathBuf) -> Self {
        self.latency_url = Some(url);
        self
    }

    /// 사용자 커스텀 참조 음성(`~/.vox/voices/`)을 해석할 홈 경로를 지정한다.
    pub fn with_home(mut self, home: std::path::PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    pub const HISTORY_CAPACITY: usize = 10;
    const CUE_GAIN_RATIO: f64 = 0.6;

    /// 다시 듣기 기록의 텍스트(오래된 순).
    pub fn history_texts(&self) -> Vec<String> {
        self.history
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.envelope.text.clone())
            .collect()
    }

    /// 현재 합성/재생 중인 요청의 보이스 id (예: `F1`, `M3`).
    pub fn active_voice(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .active
            .as_ref()
            .map(|r| r.envelope.voice.clone())
    }

    pub fn run(&self) -> Result<(), VoxDaemonError> {
        let Some(source) = &self.source else {
            return Err(VoxDaemonError::MissingRequestSource);
        };
        loop {
            if self.state.lock().unwrap().shutting_down {
                break;
            }
            match source.dispatch(&mut |inbound| match inbound {
                Inbound::Speech(request) | Inbound::SpeechWithResult(request) => {
                    self.submit_with_result(request)
                }
                Inbound::Control(Control::ReplaySession { session, count }) => {
                    self.replay(count, Some(&session))
                }
                Inbound::Control(control) => {
                    self.control(control);
                    DaemonReply::Received
                }
            }) {
                Ok(()) => {}
                Err(error) => {
                    if self.state.lock().unwrap().shutting_down {
                        break;
                    }
                    // 깨지거나 일부만 온 클라이언트 프레임이 상주 accept 루프를 무너뜨리면 안 된다.
                    if is_recoverable_accept_error(&error) {
                        continue;
                    }
                    self.shutdown();
                    return Err(VoxDaemonError::Accept(error));
                }
            }
        }
        self.shutdown();
        Ok(())
    }

    pub fn submit(&self, request: SpeechRequest) -> Option<QueueDecision> {
        match self.submit_with_result(request) {
            DaemonReply::Queued => Some(QueueDecision::Accepted),
            DaemonReply::Duplicate => Some(QueueDecision::RejectedDuplicate),
            DaemonReply::QueueFull => Some(QueueDecision::RejectedCapacity),
            _ => None,
        }
    }

    fn submit_with_result(&self, request: SpeechRequest) -> DaemonReply {
        {
            let state = self.state.lock().unwrap();
            if state.shutting_down {
                return DaemonReply::Suppressed(SpeechSuppression::DaemonStopping);
            }
        }
        // 텍스트도 효과음도 없는 요청은 재생할 것이 없다.
        if request.envelope.text.is_empty() && request.cue.is_none() {
            return DaemonReply::Suppressed(SpeechSuppression::Invalid);
        }
        let configuration = (self.configuration)();
        if let Err(reason) = ModePolicy::admit_request_with_reason(&request, &configuration) {
            return DaemonReply::Suppressed(reason);
        }

        self.queue.set_english(configuration.english);
        let incoming_is_main = request.is_main();
        let decision = self.queue.enqueue(request);
        let mut should_stop = false;
        if decision == QueueDecision::Accepted {
            let mut state = self.state.lock().unwrap();
            if incoming_is_main
                && state
                    .active
                    .as_ref()
                    .is_some_and(|active| !active.is_main())
            {
                state.discard_active = true;
                should_stop = true;
            }
            self.ensure_worker(&mut state);
        }
        if should_stop {
            self.audio.stop();
        }
        // 중복은 정상 동작이라 응답으로만 알린다. 오류로 남기면 doctor가 계속 실패한다.
        if let (QueueDecision::RejectedCapacity, Some(record_error)) =
            (decision, &self.record_error)
        {
            record_error(
                "queue",
                "capacity",
                "발화 대기열이 가득 차 요청을 건너뛰었습니다",
            );
        }
        match decision {
            QueueDecision::Accepted => DaemonReply::Queued,
            QueueDecision::RejectedDuplicate => DaemonReply::Duplicate,
            QueueDecision::RejectedCapacity => DaemonReply::QueueFull,
        }
    }

    pub fn control(&self, control: Control) {
        if self.state.lock().unwrap().shutting_down {
            return;
        }
        match control {
            Control::Skip => self.stop_active(),
            Control::SkipAll => {
                self.queue.clear();
                self.stop_active();
            }
            Control::SkipSession(session) => {
                self.queue
                    .remove_where(|pending| pending.is_stale_briefing_of(&session));
                let should_stop = {
                    let mut state = self.state.lock().unwrap();
                    if state
                        .active
                        .as_ref()
                        .is_some_and(|active| active.is_stale_briefing_of(&session))
                    {
                        state.discard_active = true;
                        true
                    } else {
                        false
                    }
                };
                if should_stop {
                    self.audio.stop();
                }
            }
            Control::Replay(count) => {
                self.replay(count, None);
            }
            Control::ReplaySession { session, count } => {
                self.replay(count, Some(&session));
            }
        }
    }

    fn replay(&self, count: u8, session: Option<&str>) -> DaemonReply {
        if self.state.lock().unwrap().shutting_down {
            return DaemonReply::Suppressed(SpeechSuppression::DaemonStopping);
        }
        let items: Vec<_> = self
            .history
            .lock()
            .unwrap()
            .iter()
            .rev()
            .filter(|item| {
                session.is_none_or(|id| {
                    item.session.as_deref() == Some(id)
                        && item.lane == SpeechLane::Companion
                        && item.is_main()
                        && !item.decision
                })
            })
            .take(count.min(Control::MAXIMUM_REPLAY) as usize)
            .cloned()
            .collect();
        if let (Some(_), Some(item)) = (session, items.first()) {
            if let Err(reason) =
                ModePolicy::admit_request_with_reason(item, &(self.configuration)())
            {
                return DaemonReply::Suppressed(reason);
            }
        }
        let mut queued = 0;
        for item in items.into_iter().rev() {
            if self.queue.enqueue_replay(item) == QueueDecision::Accepted {
                queued += 1;
                let mut state = self.state.lock().unwrap();
                self.ensure_worker(&mut state);
            }
        }
        DaemonReply::Replayed(queued)
    }

    fn stop_active(&self) {
        let should_stop = {
            let mut state = self.state.lock().unwrap();
            if state.active.is_some() {
                state.discard_active = true;
                true
            } else {
                false
            }
        };
        if should_stop {
            self.audio.stop();
        }
    }

    fn ensure_worker(&self, state: &mut DaemonState) {
        if state.shutting_down || state.worker.is_some() {
            return;
        }
        let queue = self.queue.clone();
        let backend = self.backend.clone();
        let audio = self.audio.clone();
        let configuration = self.configuration.clone();
        let record_error = self.record_error.clone();
        let shared_state = self.state.clone();
        let history = self.history.clone();
        let latency_url = self.latency_url.clone();
        let home = self.home.clone();
        state.worker = Some(std::thread::spawn(move || {
            Self::consume(
                queue,
                backend,
                audio,
                configuration,
                record_error,
                shared_state,
                history,
                latency_url,
                home,
            );
        }));
    }

    pub fn shutdown(&self) {
        {
            let mut state = self.state.lock().unwrap();
            if state.shutting_down {
                return;
            }
            state.shutting_down = true;
            state.discard_active = true;
            state.active = None;
            // Swift 원본처럼 워커를 detach한다: `queue.next()`에서 블로킹 중이던 소비 스레드가
            // 다음 enqueue 전까지 끝나지 않을 수 있으므로 완료를 기다리지 않는다(fire-and-forget).
            state.worker = None;
        }
        if let Some(source) = &self.source {
            source.close();
        }
        self.audio.stop();
    }

    #[allow(clippy::too_many_arguments)]
    fn consume(
        queue: Arc<SpeechQueue>,
        backend: Arc<B>,
        audio: Arc<A>,
        configuration: Arc<dyn Fn() -> VoxConfiguration + Send + Sync>,
        record_error: Option<Arc<ErrorRecorder>>,
        state: Arc<Mutex<DaemonState>>,
        history: Arc<Mutex<std::collections::VecDeque<SpeechRequest>>>,
        latency_url: Option<std::path::PathBuf>,
        home: Option<std::path::PathBuf>,
    ) {
        loop {
            if state.lock().unwrap().shutting_down {
                break;
            }
            let (request, queue_wait) = queue.next_timed();
            let dequeued_at = std::time::Instant::now();
            {
                let mut guard = state.lock().unwrap();
                if guard.shutting_down {
                    break;
                }
                guard.active = Some(request.clone());
                guard.discard_active = false;
            }

            let mut current = configuration();
            if let Some(english) = crate::install_chime::InstallChime::preview_language(&request) {
                current.english = english;
            }
            let report_playback_error = |err: crate::audio_player::AudioPlayerError| {
                if let Some(record_error) = &record_error {
                    let detail: String = format!("{err:?}").chars().take(80).collect();
                    record_error(
                        "daemon",
                        "synthesis_or_playback",
                        &format!("재생에 실패했습니다: {detail}"),
                    );
                }
            };
            // `if let` 조건에 락을 두면 재생 내내 잡혀 skip이 교착된다 — 매번 짧게 잡고 놓는다.
            let discarded = || state.lock().unwrap().discard_active;
            // 효과음 도중 skip되면 발화도 버린다.
            let admit_and_cue = || -> Option<f64> {
                let gain =
                    ModePolicy::admit_request(&request, &current).filter(|_| !discarded())?;
                if let (Some(cue), true) = (request.cue, current.earcons) {
                    if let Err(err) = audio.play(&cue.buffer(), gain * Self::CUE_GAIN_RATIO) {
                        report_playback_error(err);
                        return None;
                    }
                }
                (!discarded()).then_some(gain)
            };

            if request.is_cue_only() {
                admit_and_cue();
            } else if ModePolicy::admit_request(&request, &current).is_some() {
                // 대기 중에 mute·mode가 바뀌어 이미 거부될 발화는 합성하지 않는다.
                // 영어 모드는 한글 기본 발음 사전이 영어 줄을 한국어로 오인시키므로 적용하지 않고, 속도도 english_speed를 쓴다.
                let (pronounced, effective_speed) = if current.english {
                    (request.envelope.text.clone(), current.english_speed)
                } else {
                    (
                        Pronunciation::apply(&request.envelope.text, &current.pronunciations),
                        request.envelope.speed,
                    )
                };
                let effective_emotion = match request.lane {
                    SpeechLane::Work if current.english && !request.decision => request.emotion,
                    SpeechLane::Work => {
                        if request.decision {
                            SpeechEmotion::Urgent
                        } else {
                            SpeechEmotion::Neutral
                        }
                    }
                    SpeechLane::Companion => request.emotion,
                };
                let effective_tone = match request.lane {
                    SpeechLane::Work => None,
                    SpeechLane::Companion => request.tone.as_deref(),
                };
                let whisper = current.night_whisper && current.mode == VoxMode::Night;
                let learning = current.english
                    && request.is_main()
                    && request.lane == SpeechLane::Companion
                    && !request.decision;
                let spoken = EmotionProsody::sanitize_text(&pronounced);
                // 한 요청에 영어 원문과 한국어 풀이를 담아 취소와 재생 순서를 함께 관리한다.
                let (original, translation) = spoken
                    .split_once('\n')
                    .filter(|(_, rest)| {
                        learning
                            && current.english_bilingual
                            && EmotionProsody::contains_hangul(rest)
                    })
                    .map_or((spoken.as_str(), None), |(first, rest)| {
                        (first, Some(rest.trim()))
                    });
                let mut pause_seconds = EmotionProsody::pause_seconds(effective_emotion);
                if learning {
                    pause_seconds =
                        pause_seconds.max(current.shadowing_ms.min(5000) as f64 / 1000.0);
                }
                // 첫 문장 합성 완료·첫 소리 시작 시각(dequeue 기준 µs). u64::MAX는 아직 없음.
                let (synth_first_us, first_sound_us) =
                    (AtomicU64::new(u64::MAX), AtomicU64::new(u64::MAX));
                let micros = || dequeued_at.elapsed().as_micros() as u64;
                let (sender, receiver) = std::sync::mpsc::channel::<PcmBuffer>();
                // 재생 스레드가 앞 문장을 트는 동안 이 스레드는 다음 문장을 합성한다.
                let (result, played) = std::thread::scope(|scope| {
                    let player = scope.spawn(|| {
                        let (mut gain, mut played) = (None, false);
                        for (index, mut buffer) in receiver.into_iter().enumerate() {
                            if index == 0 {
                                gain = admit_and_cue();
                            } else if !discarded() && !buffer.continues_sentence {
                                let silence = (pause_seconds * buffer.sample_rate).round() as usize
                                    * buffer.channels;
                                if silence > 0 {
                                    let mut padded =
                                        Vec::with_capacity(silence + buffer.samples.len());
                                    padded.resize(silence, 0.0);
                                    padded.extend_from_slice(&buffer.samples);
                                    buffer.samples = padded;
                                }
                            }
                            let Some(gain) = gain.filter(|_| !discarded()) else {
                                break;
                            };
                            if index == 0 {
                                first_sound_us.store(micros(), Ordering::Relaxed);
                            }
                            if let Err(err) = audio.play(&buffer, gain) {
                                report_playback_error(err);
                                played = false;
                                break;
                            }
                            played = true;
                        }
                        played
                    });
                    let send = |buffer| {
                        let _ = synth_first_us.compare_exchange(
                            u64::MAX,
                            micros(),
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        );
                        !discarded() && sender.send(buffer).is_ok()
                    };
                    let result = std::iter::once((original, current.english))
                        .chain(translation.map(|text| (text, false)))
                        .try_for_each(|(text, english)| {
                            if discarded() {
                                return Ok(());
                            }
                            let speed = if english {
                                effective_speed
                            } else {
                                (request.envelope.speed * current.valid_speech_speed())
                                    .clamp(0.7, 2.0)
                            };
                            let voice = if english && request.lane == SpeechLane::Companion {
                                VoiceCatalog::english_companion_voice(
                                    &current.english_voice,
                                    &request.envelope.voice,
                                )
                            } else {
                                &request.envelope.voice
                            };
                            // 명시한 감정·말투, 결정 요청, 조용한 모드, calm 감정 모드를 기본 활기보다 우선한다.
                            let lively = english
                                && request.lane == SpeechLane::Companion
                                && !request.decision
                                && current.emotion_mode != EmotionMode::Calm
                                && matches!(current.mode, VoxMode::Normal | VoxMode::Verbose)
                                && effective_tone.is_none()
                                && effective_emotion == SpeechEmotion::Neutral;
                            let resolved_emotion = if lively {
                                SpeechEmotion::Excited
                            } else {
                                effective_emotion
                            };
                            let ref_audio = home.as_deref().and_then(|h| {
                                resolve_reference_audio(
                                    h,
                                    voice,
                                    current.reference_audio.as_deref(),
                                )
                            });
                            let voice_prompt = if ref_audio.is_some() {
                                None
                            } else {
                                Some(TtsEngine::preset(voice).design_prompt)
                            };
                            let instruct = EmotionProsody::build_voxcpm2_instruct(
                                voice_prompt,
                                resolved_emotion,
                                current.emotion_mode,
                                effective_tone,
                                speed,
                                whisper,
                            );
                            let options = SynthesisOptions {
                                instruct: Some(&instruct),
                                reference_audio: ref_audio.as_deref(),
                                cfg_value: current.emotion_mode.cfg_value(),
                                inference_timesteps: current.valid_synthesis_steps(),
                            };
                            // 재합성하지 않고 문장 하나의 PCM만 보관한다. 스트리밍 조각은 함께 반복한다.
                            let mut sentence = Vec::new();
                            backend.synthesize_sentences_with_options(
                                text,
                                voice,
                                speed,
                                &options,
                                &mut |buffer| {
                                    if learning && english && current.english_repeat {
                                        if !buffer.continues_sentence
                                            && !sentence.drain(..).all(send)
                                        {
                                            return false;
                                        }
                                        sentence.push(buffer.clone());
                                    }
                                    send(buffer)
                                },
                            )?;
                            for buffer in sentence {
                                if !send(buffer) {
                                    break;
                                }
                            }
                            Ok::<_, crate::tts_backend::TtsBackendError>(())
                        });
                    drop(sender);
                    (result, player.join().unwrap_or(false))
                });
                if let Err(error) = result {
                    // 실패한 항목은 버리고 계속한다; 메뉴 진단을 위해 표면화한다.
                    if let Some(record_error) = &record_error {
                        let detail: String = format!("{error:?}").chars().take(80).collect();
                        record_error(
                            "tts",
                            "synthesis_or_playback",
                            &format!("합성 또는 재생에 실패했습니다: {detail}"),
                        );
                    }
                }
                let first_sound_us = first_sound_us.load(Ordering::Relaxed);
                if let (true, Some(url)) = (played && first_sound_us != u64::MAX, &latency_url) {
                    let queue_ms = queue_wait.as_millis() as u64;
                    let entry = LatencyEntry {
                        ts: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs(),
                        lane: if matches!(request.lane, SpeechLane::Companion) {
                            "companion"
                        } else {
                            "work"
                        }
                        .to_string(),
                        chars: request.envelope.text.chars().count(),
                        queue_ms,
                        synth_first_ms: synth_first_us.load(Ordering::Relaxed) / 1000,
                        first_sound_ms: queue_ms + first_sound_us / 1000,
                    };
                    let _ = LatencyLog::append(url, &entry);
                }
                if played && !request.replayed {
                    let mut history = history.lock().unwrap();
                    history.push_back(request.clone());
                    while history.len() > Self::HISTORY_CAPACITY {
                        history.pop_front();
                    }
                }
            }
            let mut guard = state.lock().unwrap();
            guard.active = None;
            guard.discard_active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech_envelope::SpeechEnvelope;
    use crate::speech_lane::SpeechLane;
    use crate::speech_request::SpeechPriority;
    use std::collections::HashMap;
    use std::sync::Condvar;
    use std::time::Duration;

    struct RecordingBackend {
        failing_text: Option<String>,
        texts: Mutex<Vec<String>>,
        speeds: Mutex<Vec<f64>>,
        instructs: Mutex<Vec<Option<String>>>,
        voices: Mutex<Vec<String>>,
        engines: Mutex<Vec<crate::tts_engine::TtsEngine>>,
        ref_audios: Mutex<Vec<Option<std::path::PathBuf>>>,
        cfgs: Mutex<Vec<f64>>,
    }
    impl RecordingBackend {
        fn new(failing_text: Option<&str>) -> Self {
            RecordingBackend {
                failing_text: failing_text.map(|s| s.to_string()),
                texts: Mutex::new(Vec::new()),
                speeds: Mutex::new(Vec::new()),
                instructs: Mutex::new(Vec::new()),
                voices: Mutex::new(Vec::new()),
                engines: Mutex::new(Vec::new()),
                ref_audios: Mutex::new(Vec::new()),
                cfgs: Mutex::new(Vec::new()),
            }
        }
        fn engines(&self) -> Vec<crate::tts_engine::TtsEngine> {
            self.engines.lock().unwrap().clone()
        }
        fn speeds(&self) -> Vec<f64> {
            self.speeds.lock().unwrap().clone()
        }
        fn texts(&self) -> Vec<String> {
            self.texts.lock().unwrap().clone()
        }
        fn instructs(&self) -> Vec<Option<String>> {
            self.instructs.lock().unwrap().clone()
        }
        fn wait_until_count(&self, count: usize) {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while self.texts.lock().unwrap().len() < count && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    impl TtsBackend for RecordingBackend {
        fn synthesize(
            &self,
            text: &str,
            _voice: &str,
            speed: f64,
        ) -> Result<crate::tts_backend::PcmBuffer, crate::tts_backend::TtsBackendError> {
            self.texts.lock().unwrap().push(text.to_string());
            self.speeds.lock().unwrap().push(speed);
            if self.failing_text.as_deref() == Some(text) {
                return Err(crate::tts_backend::TtsBackendError::SynthesisFailed);
            }
            Ok(crate::tts_backend::PcmBuffer {
                sample_rate: 44_100.0,
                channels: 1,
                samples: vec![text.len() as f32],
                continues_sentence: false,
            })
        }
        fn synthesize_with_style(
            &self,
            text: &str,
            voice: &str,
            speed: f64,
            instruct: Option<&str>,
        ) -> Result<crate::tts_backend::PcmBuffer, crate::tts_backend::TtsBackendError> {
            self.instructs
                .lock()
                .unwrap()
                .push(instruct.map(str::to_string));
            self.voices.lock().unwrap().push(voice.into());
            self.synthesize(text, voice, speed)
        }
        fn synthesize_sentences_on(
            &self,
            engine: crate::tts_engine::TtsEngine,
            text: &str,
            voice: &str,
            speed: f64,
            instruct: Option<&str>,
            sink: &mut dyn FnMut(crate::tts_backend::PcmBuffer) -> bool,
        ) -> Result<(), crate::tts_backend::TtsBackendError> {
            self.engines.lock().unwrap().push(engine);
            self.synthesize_sentences_with_style(text, voice, speed, instruct, sink)
        }
        fn synthesize_sentences_with_options(
            &self,
            text: &str,
            voice: &str,
            speed: f64,
            options: &crate::tts_backend::SynthesisOptions<'_>,
            sink: &mut dyn FnMut(crate::tts_backend::PcmBuffer) -> bool,
        ) -> Result<(), crate::tts_backend::TtsBackendError> {
            self.ref_audios
                .lock()
                .unwrap()
                .push(options.reference_audio.map(std::path::Path::to_path_buf));
            self.cfgs.lock().unwrap().push(options.cfg_value);
            self.synthesize_sentences_on(
                crate::tts_engine::TtsEngine::VoxCpm2,
                text,
                voice,
                speed,
                options.instruct,
                sink,
            )
        }
    }

    struct RecordingAudio {
        blocking_marker: Option<i64>,
        markers: Mutex<Vec<i64>>,
        buffers: Mutex<Vec<Vec<f32>>>,
        gains: Mutex<Vec<f64>>,
        stop_count: Mutex<usize>,
        blocked: Mutex<Option<i64>>,
        condvar: Condvar,
    }
    impl RecordingAudio {
        fn new(blocking_marker: Option<i64>) -> Self {
            RecordingAudio {
                blocking_marker,
                markers: Mutex::new(Vec::new()),
                buffers: Mutex::new(Vec::new()),
                gains: Mutex::new(Vec::new()),
                stop_count: Mutex::new(0),
                blocked: Mutex::new(None),
                condvar: Condvar::new(),
            }
        }
        fn markers(&self) -> Vec<i64> {
            self.markers.lock().unwrap().clone()
        }
        fn gains(&self) -> Vec<f64> {
            self.gains.lock().unwrap().clone()
        }
        fn stop_count(&self) -> usize {
            *self.stop_count.lock().unwrap()
        }
        fn wait_until_started(&self, marker: i64) {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !self.markers.lock().unwrap().contains(&marker)
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn wait_until_count(&self, count: usize) {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while self.markers.lock().unwrap().len() < count && std::time::Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    impl AudioPlaying for RecordingAudio {
        fn play(
            &self,
            buffer: &crate::tts_backend::PcmBuffer,
            gain: f64,
        ) -> Result<(), crate::audio_player::AudioPlayerError> {
            let marker = buffer.samples.first().map(|s| *s as i64).unwrap_or(0);
            self.markers.lock().unwrap().push(marker);
            self.buffers.lock().unwrap().push(buffer.samples.clone());
            self.gains.lock().unwrap().push(gain);
            if Some(marker) == self.blocking_marker {
                let mut blocked = self.blocked.lock().unwrap();
                *blocked = Some(marker);
                while blocked.is_some() {
                    blocked = self.condvar.wait(blocked).unwrap();
                }
            }
            Ok(())
        }
        fn stop(&self) {
            *self.stop_count.lock().unwrap() += 1;
            let mut blocked = self.blocked.lock().unwrap();
            *blocked = None;
            self.condvar.notify_all();
        }
    }

    fn request(priority: SpeechPriority, text: &str, volume: f64) -> SpeechRequest {
        SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: text.to_string(),
                voice: "F1".to_string(),
                speed: 0.93,
                volume,
            },
            priority,
            lane: SpeechLane::Companion,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: if matches!(priority, SpeechPriority::Subagent) {
                Some("explore".to_string())
            } else {
                None
            },
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        }
    }

    /// 문장 두 개를 내되, 두 번째 문장은 첫 문장이 재생을 시작한 뒤에만 합성한다(겹치기 검증).
    struct SentenceBackend {
        audio: Arc<RecordingAudio>,
        texts: Mutex<Vec<String>>,
        instructs: Mutex<Vec<Option<String>>>,
        saw_first_playing: Mutex<Option<bool>>,
    }
    impl SentenceBackend {
        fn new(audio: Arc<RecordingAudio>) -> Self {
            SentenceBackend {
                audio,
                texts: Mutex::new(Vec::new()),
                instructs: Mutex::new(Vec::new()),
                saw_first_playing: Mutex::new(None),
            }
        }
    }
    impl TtsBackend for SentenceBackend {
        fn synthesize(
            &self,
            _text: &str,
            _voice: &str,
            _speed: f64,
        ) -> Result<crate::tts_backend::PcmBuffer, crate::tts_backend::TtsBackendError> {
            unreachable!("daemon must use synthesize_sentences_with_style")
        }
        fn synthesize_sentences_with_style(
            &self,
            text: &str,
            _voice: &str,
            _speed: f64,
            instruct: Option<&str>,
            sink: &mut dyn FnMut(crate::tts_backend::PcmBuffer) -> bool,
        ) -> Result<(), crate::tts_backend::TtsBackendError> {
            self.texts.lock().unwrap().push(text.to_string());
            self.instructs
                .lock()
                .unwrap()
                .push(instruct.map(str::to_string));
            let pcm = |value: f32| crate::tts_backend::PcmBuffer {
                sample_rate: 44_100.0,
                channels: 1,
                samples: vec![value],
                continues_sentence: false,
            };
            if !sink(pcm(1.0)) {
                return Ok(());
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !self.audio.markers().contains(&1) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            *self.saw_first_playing.lock().unwrap() = Some(self.audio.markers().contains(&1));
            sink(pcm(2.0));
            Ok(())
        }
    }

    struct SharedAudio(Arc<RecordingAudio>);
    impl AudioPlaying for SharedAudio {
        fn play(
            &self,
            buffer: &crate::tts_backend::PcmBuffer,
            gain: f64,
        ) -> Result<(), crate::audio_player::AudioPlayerError> {
            self.0.play(buffer, gain)
        }
        fn stop(&self) {
            self.0.stop()
        }
    }

    fn sentence_daemon() -> (VoxDaemon<SentenceBackend, SharedAudio>, Arc<RecordingAudio>) {
        let audio = Arc::new(RecordingAudio::new(None));
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            SentenceBackend::new(audio.clone()),
            SharedAudio(audio.clone()),
            || VoxConfiguration {
                english: false,
                ..Default::default()
            },
            None,
        );
        (daemon, audio)
    }

    /// 기록은 재생 스레드가 끝난 뒤에 남으므로, 재생 횟수만 기다리면 검사가 먼저 실행될 수 있다.
    fn wait_for_history<B: TtsBackend + 'static, A: AudioPlaying + 'static>(
        daemon: &VoxDaemon<B, A>,
        count: usize,
    ) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while daemon.history_texts().len() < count && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn plays_the_first_sentence_while_the_next_is_still_synthesizing() {
        let (daemon, audio) = sentence_daemon();
        daemon.submit(request(SpeechPriority::Main, "첫 문장. 둘째 문장.", 0.8));
        audio.wait_until_count(2);

        assert_eq!(
            *daemon.backend.saw_first_playing.lock().unwrap(),
            Some(true)
        );
        assert_eq!(
            audio
                .buffers
                .lock()
                .unwrap()
                .iter()
                .map(|b| *b.last().unwrap())
                .collect::<Vec<_>>(),
            vec![1.0, 2.0]
        );
        wait_for_history(&daemon, 1);
        assert_eq!(
            daemon.history_texts(),
            vec!["첫 문장. 둘째 문장.".to_string()]
        );
        daemon.shutdown();
    }

    /// 값 1·2·3인 세 버퍼를 `continues_sentence` false·true·false로 낸다.
    struct ContinuationBackend;
    impl TtsBackend for ContinuationBackend {
        fn synthesize(
            &self,
            _text: &str,
            _voice: &str,
            _speed: f64,
        ) -> Result<crate::tts_backend::PcmBuffer, crate::tts_backend::TtsBackendError> {
            unreachable!("daemon must use synthesize_sentences_with_style")
        }
        fn synthesize_sentences_with_style(
            &self,
            _text: &str,
            _voice: &str,
            _speed: f64,
            _instruct: Option<&str>,
            sink: &mut dyn FnMut(crate::tts_backend::PcmBuffer) -> bool,
        ) -> Result<(), crate::tts_backend::TtsBackendError> {
            for (value, continues_sentence) in [(1.0, false), (2.0, true), (3.0, false)] {
                let buffer = crate::tts_backend::PcmBuffer {
                    sample_rate: 44_100.0,
                    channels: 1,
                    samples: vec![value],
                    continues_sentence,
                };
                if !sink(buffer) {
                    break;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn pause_goes_only_before_a_new_sentence_not_a_continuing_chunk() {
        let audio = Arc::new(RecordingAudio::new(None));
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            ContinuationBackend,
            SharedAudio(audio.clone()),
            || VoxConfiguration {
                english: false,
                ..Default::default()
            },
            None,
        );
        let mut tired = request(SpeechPriority::Main, "a. b.", 0.8);
        tired.emotion = SpeechEmotion::Tired;
        daemon.submit(tired);
        audio.wait_until_count(3);

        let pause = (crate::speech_emotion::EmotionProsody::pause_seconds(SpeechEmotion::Tired)
            * 44_100.0)
            .round() as usize;
        assert!(pause > 0);
        let buffers = audio.buffers.lock().unwrap().clone();
        assert_eq!(buffers[0], vec![1.0]);
        assert_eq!(buffers[1], vec![2.0], "이어지는 청크 앞에는 쉼이 없다");
        assert_eq!(buffers[2].len(), pause + 1, "새 문장 앞에는 쉼이 있다");
        assert!(buffers[2][..pause].iter().all(|s| *s == 0.0));
        daemon.shutdown();
    }

    #[test]
    fn later_sentences_start_with_the_emotion_pause() {
        let (daemon, audio) = sentence_daemon();
        let mut tired = request(SpeechPriority::Main, "a. b.", 0.8);
        tired.emotion = SpeechEmotion::Tired;
        daemon.submit(tired);
        audio.wait_until_count(2);

        let buffers = audio.buffers.lock().unwrap().clone();
        assert_eq!(buffers[0], vec![1.0]);
        let pause = (crate::speech_emotion::EmotionProsody::pause_seconds(SpeechEmotion::Tired)
            * 44_100.0)
            .round() as usize;
        assert_eq!(buffers[1].len(), pause + 1);
        assert!(buffers[1][..pause].iter().all(|s| *s == 0.0));
        daemon.shutdown();
    }

    #[test]
    fn sanitizes_angle_brackets_and_passes_emotion_via_instruct_without_tags() {
        let (daemon, audio) = sentence_daemon();
        let mut relieved = request(SpeechPriority::Main, "끝<났>습니다.", 0.8);
        relieved.emotion = SpeechEmotion::Relieved;
        relieved.tone = Some("환하게 웃으며".to_string());
        daemon.submit(relieved);
        audio.wait_until_count(2);

        assert_eq!(
            daemon.backend.texts.lock().unwrap().clone(),
            vec!["끝났습니다.".to_string()]
        );
        let instruct = daemon.backend.instructs.lock().unwrap()[0]
            .clone()
            .expect("instruct must be passed");
        assert!(instruct.contains("relieved"), "{instruct}");
        assert!(instruct.contains("환하게 웃으며"), "{instruct}");
        assert!(!instruct.contains('<'), "{instruct}");
        assert!(!instruct.contains('(') && !instruct.contains(')'), "{instruct}");
        wait_for_history(&daemon, 1);
        assert_eq!(daemon.history_texts(), vec!["끝<났>습니다.".to_string()]);
        daemon.shutdown();
    }

    #[test]
    fn style_instruct_reflects_lane_emotion_tone_speed_and_night_whisper() {
        let configuration = || VoxConfiguration {
            english: false,
            night_whisper: true,
            mode: VoxMode::Night,
            ..VoxConfiguration::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            configuration,
            None,
        );

        // 1. Companion 레인: emotion + custom tone + speed + night whisper 모두 instruct에 반영되고 텍스트에 태그는 없다.
        let mut companion = request(SpeechPriority::Main, "끝났습니다.", 0.8);
        companion.emotion = SpeechEmotion::Excited;
        companion.tone = Some("활기차게".to_string());
        companion.envelope.speed = 1.25;
        daemon.submit(companion);

        // 2. Work 레인 일반: emotion은 Neutral로 고정되고 custom tone은 무시된다.
        let mut work = request(SpeechPriority::Main, "작업 완료.", 0.8);
        work.lane = SpeechLane::Work;
        work.emotion = SpeechEmotion::Excited;
        work.tone = Some("장난스럽게".to_string());
        work.envelope.speed = 0.80;
        daemon.submit(work);

        // 3. Work 레인 결정 대기: emotion은 Urgent로 올라가고 영어 본문이면 영어 instruct가 생성된다.
        let mut decision = request(SpeechPriority::Main, "Approve deploy?", 0.8);
        decision.lane = SpeechLane::Work;
        decision.decision = true;
        decision.emotion = SpeechEmotion::Warm;
        decision.tone = Some("ignored".to_string());
        daemon.submit(decision);

        daemon.backend.wait_until_count(3);
        let texts = daemon.backend.texts();
        let instructs = daemon.backend.instructs();
        let by_text: HashMap<_, _> = texts
            .iter()
            .zip(&instructs)
            .map(|(text, instruct)| (text.as_str(), instruct))
            .collect();
        assert_eq!(by_text.len(), 3);

        let i0 = by_text["끝났습니다."].as_deref().unwrap();
        assert!(
            i0.contains("quiet whisper")
                && i0.contains("excited")
                && i0.contains("slightly faster")
                && i0.contains("활기차게"),
            "{i0}"
        );

        let i1 = by_text["작업 완료."].as_deref().unwrap();
        assert!(
            i1.contains("quiet whisper")
                && i1.contains("natural, clear, balanced")
                && i1.contains("very slowly"),
            "{i1}"
        );
        assert!(!i1.contains("장난스럽게"), "{i1}");

        let i2 = by_text["Approve deploy?"].as_deref().unwrap();
        assert!(i2.contains("whisper") && i2.contains("urgent"), "{i2}");
        assert!(!i2.contains("ignored"), "{i2}");

        daemon.shutdown();
    }

    #[test]
    fn synthesizes_with_the_pronunciation_lexicon_but_keeps_history_text() {
        let configuration = || VoxConfiguration {
            english: false,
            pronunciations: HashMap::from([("MCP".to_string(), "엠씨피".to_string())]),
            ..VoxConfiguration::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            configuration,
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "MCP를 고쳤습니다.", 0.5));
        daemon.backend.wait_until_count(1);
        assert_eq!(
            daemon.backend.texts(),
            vec!["엠씨피를 고쳤습니다.".to_string()]
        );
        wait_for_history(&daemon, 1);
        assert_eq!(
            daemon.history_texts(),
            vec!["MCP를 고쳤습니다.".to_string()]
        );
        daemon.shutdown();
    }

    #[test]
    fn preserves_order_clamps_gain_and_continues_after_synthesis_failure() {
        let backend = RecordingBackend::new(Some("bad"));
        let audio = RecordingAudio::new(None);
        let mut ceilings = HashMap::new();
        ceilings.insert("normal".to_string(), 0.4);
        let configuration = VoxConfiguration {
            mode: VoxMode::Normal,
            muted: false,
            volume_ceilings: ceilings,
            ..Default::default()
        };
        let entries: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let entries_clone = entries.clone();
        let record_error: Arc<ErrorRecorder> = Arc::new(move |component, code, message| {
            entries_clone.lock().unwrap().push((
                component.to_string(),
                code.to_string(),
                message.to_string(),
            ))
        });
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            backend,
            audio,
            move || configuration.clone(),
            Some(record_error),
        );

        daemon.submit(request(SpeechPriority::Main, "one", 0.9));
        daemon.submit(request(SpeechPriority::Main, "bad", 0.8));
        daemon.submit(request(SpeechPriority::Main, "three", 0.7));
        daemon.backend.wait_until_count(3);
        daemon.audio.wait_until_count(2);

        assert_eq!(
            daemon.backend.texts(),
            vec!["one".to_string(), "bad".to_string(), "three".to_string()]
        );
        assert_eq!(daemon.audio.markers(), vec![3, 5]);
        assert_eq!(daemon.audio.gains(), vec![0.4, 0.4]);
        assert!(entries
            .lock()
            .unwrap()
            .iter()
            .any(|(c, code, _)| c == "tts" && code == "synthesis_or_playback"));
        daemon.shutdown();
    }

    #[test]
    fn played_utterance_appends_one_latency_line() {
        let url = std::env::temp_dir().join(format!(
            "vox-daemon-latency-{}/latency.jsonl",
            std::process::id()
        ));
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        )
        .with_latency_log(url.clone());
        daemon.submit(request(SpeechPriority::Main, "hello", 0.9));
        wait_for_history(&daemon, 1);

        let entry: LatencyEntry =
            serde_json::from_str(std::fs::read_to_string(&url).unwrap().trim()).unwrap();
        assert_eq!(entry.chars, 5);
        assert!(entry.first_sound_ms >= entry.synth_first_ms.min(entry.queue_ms));
        daemon.shutdown();
        std::fs::remove_dir_all(url.parent().unwrap()).ok();
    }

    #[test]
    fn english_mode_keeps_learning_and_emotion() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            || VoxConfiguration {
                english: true,
                english_voice: "vivian".into(),
                english_bilingual: true,
                english_repeat: true,
                english_speed: 1.0,
                ..Default::default()
            },
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "Ready.\n준비됐어요.", 0.5));
        daemon.audio.wait_until_count(3);
        let mut warning = request(SpeechPriority::Main, "Build failed.", 0.5);
        warning.emotion = SpeechEmotion::Concerned;
        daemon.submit(warning);
        daemon.audio.wait_until_count(5);
        daemon.shutdown();
        assert_eq!(
            *daemon.backend.voices.lock().unwrap(),
            ["vivian", "F1", "vivian"]
        );
        assert_eq!(daemon.backend.speeds(), [1.0, 0.93, 1.0]);
        let prompts = daemon.backend.instructs();
        assert!(prompts[0].as_ref().unwrap().contains("energetic"));
        assert!(prompts[2].as_ref().unwrap().contains("concern"));
        assert_eq!(daemon.audio.buffers.lock().unwrap().len(), 5);
    }

    #[test]
    fn korean_preview_does_not_change_the_next_english_briefing() {
        use crate::tts_engine::TtsEngine;
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        daemon.submit(crate::install_chime::InstallChime::preview(
            false,
            "F1".into(),
        ));
        daemon.backend.wait_until_count(1);
        daemon.submit(request(SpeechPriority::Main, "Ready.", 0.5));
        daemon.backend.wait_until_count(2);
        daemon.shutdown();
        assert_eq!(
            daemon.backend.engines(),
            [TtsEngine::VoxCpm2, TtsEngine::VoxCpm2]
        );
    }

    #[test]
    fn bilingual_mode_synthesizes_english_and_korean_on_voxcpm2() {
        use crate::tts_engine::TtsEngine;
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            || VoxConfiguration {
                english: true,
                english_bilingual: true,
                ..Default::default()
            },
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "Ready.\n준비됐어요.", 0.5));
        daemon.backend.wait_until_count(2);
        daemon.shutdown();
        assert_eq!(
            daemon.backend.engines(),
            [TtsEngine::VoxCpm2, TtsEngine::VoxCpm2]
        );
    }

    #[test]
    fn controllable_cloning_resolves_custom_voice_and_omits_persona_prompt() {
        let home = tempfile::tempdir().unwrap();
        let voices_dir = crate::paths::VoxPaths::for_home(home.path()).voices_directory;
        std::fs::create_dir_all(&voices_dir).unwrap();
        let clip = voices_dir.join("anchor.wav");
        std::fs::write(&clip, b"RIFF").unwrap();

        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            || VoxConfiguration {
                english: false,
                emotion_mode: EmotionMode::Expressive,
                ..Default::default()
            },
            None,
        )
        .with_home(home.path().to_path_buf());
        let mut req = request(SpeechPriority::Main, "테스트 완료.", 0.5);
        req.envelope.voice = "custom:anchor".into();
        req.emotion = SpeechEmotion::Warm;
        daemon.submit(req);
        daemon.backend.wait_until_count(1);
        daemon.shutdown();

        assert_eq!(daemon.backend.ref_audios.lock().unwrap()[0], Some(clip));
        assert_eq!(daemon.backend.cfgs.lock().unwrap()[0], 2.3);
        let instruct = daemon.backend.instructs()[0].clone().unwrap();
        assert!(instruct.contains("warm, gentle, friendly"), "{instruct}");
        assert!(instruct.contains("vivid emotional expression"), "{instruct}");
        assert!(!instruct.contains("broadcast announcer"), "{instruct}");
    }

    #[test]
    fn english_rotation_follows_session_and_invalid_config_falls_back() {
        assert_eq!(
            VoiceCatalog::english_companion_voice("rotate", "F1"),
            "announcer"
        );
        assert_eq!(
            VoiceCatalog::english_companion_voice("rotate", "F2"),
            "bright_female"
        );
        assert_eq!(
            VoiceCatalog::english_companion_voice("rotate", "M2"),
            "warm_male"
        );
        assert_eq!(
            VoiceCatalog::english_companion_voice("invalid", "F1"),
            "announcer"
        );
        assert_eq!(VoiceCatalog::english_companion_voice("ryan", "F1"), "ryan");
    }

    #[test]
    fn english_mode_uses_english_speed_and_skips_pronunciation() {
        let config = VoxConfiguration {
            english: true,
            english_speed: 0.8,
            pronunciations: HashMap::from([("MCP".to_string(), "엠씨피".to_string())]),
            ..Default::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            move || config.clone(),
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "MCP ready", 0.5));
        daemon.backend.wait_until_count(1);
        assert_eq!(daemon.backend.texts(), vec!["MCP ready".to_string()]);
        assert_eq!(daemon.backend.speeds(), vec![0.8]);
        daemon.shutdown();
    }

    #[test]
    fn learning_repeats_english_pcm_then_routes_translation_to_korean() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            || VoxConfiguration {
                english: true,
                english_repeat: true,
                shadowing_ms: 1000,
                english_bilingual: true,
                ..Default::default()
            },
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "Ready.\n준비됐어요.", 0.5));
        daemon.audio.wait_until_count(3);
        daemon.shutdown();
        assert_eq!(daemon.backend.texts(), ["Ready.", "준비됐어요."]);
        let buffers = daemon.audio.buffers.lock().unwrap();
        assert_eq!(buffers.len(), 3);
        assert_eq!(buffers[0], vec![6.0]);
        assert_eq!(buffers[1].len(), 44101);
        assert_eq!(buffers[1].last(), Some(&6.0));
        assert_eq!(buffers[2].len(), 44101);
    }

    #[test]
    fn learning_repeats_sentences_without_separating_streamed_chunks() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            ContinuationBackend,
            RecordingAudio::new(None),
            || VoxConfiguration {
                english: true,
                english_repeat: true,
                shadowing_ms: 500,
                ..Default::default()
            },
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "A. B.", 0.5));
        daemon.audio.wait_until_count(6);
        daemon.shutdown();
        let buffers = daemon.audio.buffers.lock().unwrap();
        assert_eq!(
            buffers
                .iter()
                .map(|b| *b.last().unwrap())
                .collect::<Vec<_>>(),
            [1., 2., 1., 2., 3., 3.]
        );
        assert_eq!(
            buffers.iter().map(Vec::len).collect::<Vec<_>>(),
            [1, 1, 22051, 1, 22051, 22051]
        );
    }

    #[test]
    fn learning_never_repeats_a_decision_request() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            || VoxConfiguration {
                english: true,
                english_repeat: true,
                ..Default::default()
            },
            None,
        );
        let mut decision = request(SpeechPriority::Main, "Ready?", 0.5);
        decision.decision = true;
        daemon.submit(decision);
        daemon.audio.wait_until_count(1);
        daemon.shutdown();
        assert_eq!(daemon.audio.markers(), [6]);
    }

    #[test]
    fn non_english_mode_keeps_request_speed_and_pronunciation() {
        let config = VoxConfiguration {
            english: false,
            english_speed: 0.8,
            pronunciations: HashMap::from([("MCP".to_string(), "엠씨피".to_string())]),
            ..Default::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            move || config.clone(),
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "MCP ready", 0.5));
        daemon.backend.wait_until_count(1);
        assert_eq!(daemon.backend.texts(), vec!["엠씨피 ready".to_string()]);
        assert_eq!(daemon.backend.speeds(), vec![0.93]);
        daemon.shutdown();
    }

    #[test]
    fn focus_mode_rejects_subagent_priority() {
        let backend = RecordingBackend::new(None);
        let audio = RecordingAudio::new(None);
        let config = VoxConfiguration {
            mode: VoxMode::Focus,
            muted: false,
            ..Default::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            backend,
            audio,
            move || config.clone(),
            None,
        );

        let decision = daemon.submit(request(SpeechPriority::Subagent, "skip-me", 0.5));
        assert_eq!(decision, None);
        daemon.submit(request(SpeechPriority::Main, "keep", 0.5));
        daemon.backend.wait_until_count(1);
        assert_eq!(daemon.backend.texts(), vec!["keep".to_string()]);
        daemon.shutdown();
    }

    #[test]
    fn companion_disabled_rejects_companion_lane() {
        let backend = RecordingBackend::new(None);
        let audio = RecordingAudio::new(None);
        let config = VoxConfiguration {
            mode: VoxMode::Normal,
            muted: false,
            companion_enabled: false,
            ..Default::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            backend,
            audio,
            move || config.clone(),
            None,
        );

        let companion = SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: "hi".to_string(),
                voice: "F1".to_string(),
                speed: 1.0,
                volume: 0.5,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Companion,
            emotion: SpeechEmotion::Warm,
            tone: None,
            agent_type: None,
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        };
        let work = SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: "work".to_string(),
                voice: "M1".to_string(),
                speed: 1.0,
                volume: 0.5,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Work,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision: false,
            cue: None,
            replayed: false,
            session: None,
        };
        assert_eq!(daemon.submit(companion), None);
        daemon.submit(work);
        daemon.backend.wait_until_count(1);
        assert_eq!(daemon.backend.texts(), vec!["work".to_string()]);
        daemon.shutdown();
    }

    #[test]
    fn main_interrupts_active_subagent_and_drops_queued_subagents() {
        let backend = RecordingBackend::new(None);
        let audio = RecordingAudio::new(Some(10));
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            backend,
            audio,
            VoxConfiguration::default,
            None,
        );

        daemon.submit(request(SpeechPriority::Subagent, "sub-active", 0.5));
        daemon.audio.wait_until_started(10);
        daemon.submit(request(SpeechPriority::Subagent, "sub-queued", 0.5));
        daemon.submit(request(SpeechPriority::Main, "main", 0.8));
        daemon.backend.wait_until_count(2);
        daemon.audio.wait_until_count(2);

        assert_eq!(daemon.audio.stop_count(), 1);
        assert_eq!(
            daemon.backend.texts(),
            vec!["sub-active".to_string(), "main".to_string()]
        );
        assert_eq!(daemon.audio.markers(), vec![10, 4]);
        daemon.shutdown();
    }

    struct WaitingSource {
        accepting: Mutex<bool>,
        condvar: Condvar,
        close_count: Mutex<usize>,
        unblock: Mutex<bool>,
    }
    impl WaitingSource {
        fn new() -> Self {
            WaitingSource {
                accepting: Mutex::new(false),
                condvar: Condvar::new(),
                close_count: Mutex::new(0),
                unblock: Mutex::new(false),
            }
        }
        fn wait_until_accepting(&self) {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !*self.accepting.lock().unwrap() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    impl SpeechRequestSource for WaitingSource {
        fn accept(&self) -> Result<Inbound, UnixSocketError> {
            *self.accepting.lock().unwrap() = true;
            let mut unblock = self.unblock.lock().unwrap();
            while !*unblock {
                unblock = self.condvar.wait(unblock).unwrap();
            }
            Err(UnixSocketError::Disconnected)
        }
        fn close(&self) {
            *self.close_count.lock().unwrap() += 1;
            *self.unblock.lock().unwrap() = true;
            self.condvar.notify_all();
        }
    }

    #[test]
    fn shutdown_stops_audio_and_terminates_run_loop() {
        let source = Arc::new(WaitingSource::new());
        struct SourceAdapter(Arc<WaitingSource>);
        impl SpeechRequestSource for SourceAdapter {
            fn accept(&self) -> Result<Inbound, UnixSocketError> {
                self.0.accept()
            }
            fn close(&self) {
                self.0.close()
            }
        }
        let audio = Arc::new(RecordingAudio::new(None));
        struct AudioAdapter(Arc<RecordingAudio>);
        impl AudioPlaying for AudioAdapter {
            fn play(
                &self,
                buffer: &crate::tts_backend::PcmBuffer,
                gain: f64,
            ) -> Result<(), crate::audio_player::AudioPlayerError> {
                self.0.play(buffer, gain)
            }
            fn stop(&self) {
                self.0.stop()
            }
        }

        let daemon = Arc::new(VoxDaemon::new(
            Some(Box::new(SourceAdapter(source.clone()))),
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            AudioAdapter(audio.clone()),
            VoxConfiguration::default,
            None,
        ));
        let run_daemon = daemon.clone();
        let run = std::thread::spawn(move || run_daemon.run());
        source.wait_until_accepting();

        daemon.shutdown();
        run.join().unwrap().unwrap();

        assert_eq!(audio.stop_count(), 1);
        assert_eq!(*source.close_count.lock().unwrap(), 1);
    }

    struct SequenceSource {
        results: Mutex<Vec<Result<SpeechRequest, UnixSocketError>>>,
        wait_before_disconnect: Option<Arc<RecordingBackend>>,
    }
    impl SpeechRequestSource for SequenceSource {
        fn accept(&self) -> Result<Inbound, UnixSocketError> {
            let next = {
                let mut results = self.results.lock().unwrap();
                if results.is_empty() {
                    Err(UnixSocketError::Disconnected)
                } else {
                    results.remove(0).map(Inbound::Speech)
                }
            };
            if matches!(next, Err(UnixSocketError::Disconnected)) {
                if let Some(backend) = &self.wait_before_disconnect {
                    backend.wait_until_count(1);
                }
            }
            next
        }
        fn close(&self) {}
    }

    #[test]
    fn recoverable_accept_errors_do_not_terminate_run_loop() {
        let good = request(SpeechPriority::Main, "after-bad", 0.8);
        let backend = Arc::new(RecordingBackend::new(None));
        let source = SequenceSource {
            results: Mutex::new(vec![
                Err(UnixSocketError::InvalidFrame),
                Err(UnixSocketError::PayloadTooLarge),
                Ok(good),
                Err(UnixSocketError::Disconnected),
            ]),
            wait_before_disconnect: Some(backend.clone()),
        };
        struct BackendAdapter(Arc<RecordingBackend>);
        impl TtsBackend for BackendAdapter {
            fn synthesize(
                &self,
                text: &str,
                voice: &str,
                speed: f64,
            ) -> Result<crate::tts_backend::PcmBuffer, crate::tts_backend::TtsBackendError>
            {
                self.0.synthesize(text, voice, speed)
            }
        }
        let daemon = VoxDaemon::new(
            Some(Box::new(source)),
            SpeechQueue::new(8, Duration::ZERO),
            BackendAdapter(backend.clone()),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        let result = daemon.run();
        assert_eq!(
            result,
            Err(VoxDaemonError::Accept(UnixSocketError::Disconnected))
        );
        assert_eq!(backend.texts(), vec!["after-bad".to_string()]);
        assert!(
            daemon.state.lock().unwrap().shutting_down,
            "복구 불가능한 accept 오류는 데몬을 종료한다"
        );
        assert!(is_recoverable_accept_error(&UnixSocketError::InvalidFrame));
        assert!(is_recoverable_accept_error(
            &UnixSocketError::PayloadTooLarge
        ));
        assert!(!is_recoverable_accept_error(&UnixSocketError::Disconnected));
    }

    fn with_cue(text: &str, cue: crate::earcon::Earcon) -> SpeechRequest {
        SpeechRequest {
            cue: Some(cue),
            ..request(SpeechPriority::Main, text, 0.5)
        }
    }

    #[test]
    fn cue_plays_before_speech_at_reduced_gain() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        daemon.submit(with_cue("hello", crate::earcon::Earcon::Attention));
        daemon.audio.wait_until_count(2);
        assert_eq!(daemon.audio.markers(), vec![0, 5]);
        let gains = daemon.audio.gains();
        assert!((gains[0] - gains[1] * 0.6).abs() < 1e-9, "{gains:?}");
        daemon.shutdown();
    }

    #[test]
    fn earcons_off_skips_the_cue() {
        let config = VoxConfiguration {
            earcons: false,
            ..Default::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            move || config.clone(),
            None,
        );
        daemon.submit(with_cue("hello", crate::earcon::Earcon::Attention));
        daemon.audio.wait_until_count(1);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(daemon.audio.markers(), vec![5]);
        daemon.shutdown();
    }

    #[test]
    fn cue_only_request_skips_synthesis_and_history() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        daemon.submit(with_cue("", crate::earcon::Earcon::Done));
        daemon.audio.wait_until_count(1);
        assert!(daemon.backend.texts().is_empty());
        assert!(daemon.history_texts().is_empty());
        daemon.shutdown();
    }

    #[test]
    fn empty_text_without_cue_is_dropped_silently() {
        let entries: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = entries.clone();
        let record: Arc<ErrorRecorder> =
            Arc::new(move |c, _, _| sink.lock().unwrap().push(c.to_string()));
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            Some(record),
        );
        assert_eq!(daemon.submit(request(SpeechPriority::Main, "", 0.5)), None);
        std::thread::sleep(Duration::from_millis(50));
        assert!(daemon.backend.texts().is_empty());
        assert!(entries.lock().unwrap().is_empty());
        daemon.shutdown();
    }

    #[test]
    fn history_keeps_last_ten_played_requests() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(16, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        for index in 0..12 {
            daemon.submit(request(SpeechPriority::Main, &format!("t{index:02}"), 0.5));
            daemon.audio.wait_until_count(index + 1);
        }
        let expected: Vec<String> = (2..12).map(|i| format!("t{i:02}")).collect();
        assert_eq!(daemon.history_texts(), expected);
        daemon.shutdown();
    }

    #[test]
    fn skip_stops_only_the_active_request() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(Some(6)),
            VoxConfiguration::default,
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "first.", 0.5)); // 마커 6, 재생에서 막힌다
        daemon.audio.wait_until_started(6);
        daemon.submit(request(SpeechPriority::Main, "next", 0.5));
        daemon.control(Control::Skip);
        daemon.audio.wait_until_count(2);
        assert_eq!(daemon.audio.markers(), vec![6, 4]);
        assert_eq!(daemon.audio.stop_count(), 1);
        daemon.shutdown();
    }

    #[test]
    fn skip_session_drops_only_that_sessions_companion_briefings() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(Some(6)),
            VoxConfiguration::default,
            None,
        );
        let in_session = |text: &str, session: &str| SpeechRequest {
            session: Some(session.to_string()),
            ..request(SpeechPriority::Main, text, 0.5)
        };
        daemon.submit(in_session("first.", "a")); // 마커 6, 재생에서 막힌다
        daemon.audio.wait_until_started(6);
        // 마커는 텍스트 길이다: a-old 5, b-keeps 7, a-work-x 8, a-decide-x 10.
        daemon.submit(in_session("a-old", "a"));
        daemon.submit(in_session("b-keeps", "b"));
        daemon.submit(SpeechRequest {
            lane: SpeechLane::Work,
            ..in_session("a-work-x", "a")
        });
        daemon.submit(SpeechRequest {
            decision: true,
            ..in_session("a-decide-x", "a")
        });
        daemon.control(Control::SkipSession("a".to_string()));
        daemon.audio.wait_until_count(4);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(daemon.audio.markers(), vec![6, 10, 7, 8]);
        assert_eq!(daemon.audio.stop_count(), 1);
        daemon.shutdown();
    }

    #[test]
    fn skip_session_leaves_another_sessions_active_briefing() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(Some(6)),
            VoxConfiguration::default,
            None,
        );
        daemon.submit(SpeechRequest {
            session: Some("b".to_string()),
            ..request(SpeechPriority::Main, "first.", 0.5)
        });
        daemon.audio.wait_until_started(6);
        daemon.control(Control::SkipSession("a".to_string()));
        assert_eq!(daemon.audio.stop_count(), 0);
        daemon.shutdown();
    }

    #[test]
    fn skip_all_also_clears_the_queue() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(Some(6)),
            VoxConfiguration::default,
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "first.", 0.5));
        daemon.audio.wait_until_started(6);
        daemon.submit(request(SpeechPriority::Main, "next", 0.5));
        daemon.control(Control::SkipAll);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(daemon.audio.markers(), vec![6]);
        daemon.shutdown();
    }

    #[test]
    fn skip_during_earcon_drops_the_speech() {
        // 효과음 마커는 0이다 — 효과음 재생에서 막아 두고 skip한다.
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(Some(0)),
            VoxConfiguration::default,
            None,
        );
        daemon.submit(with_cue("hello", crate::earcon::Earcon::Attention));
        daemon.audio.wait_until_started(0);
        daemon.control(Control::Skip);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(daemon.audio.markers(), vec![0]);
        assert!(daemon.history_texts().is_empty());
        daemon.shutdown();
    }

    #[test]
    fn replay_plays_oldest_first_and_does_not_grow_history() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::from_secs(60)),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        for (index, text) in ["a", "bb", "ccc"].into_iter().enumerate() {
            daemon.submit(request(SpeechPriority::Main, text, 0.5));
            daemon.audio.wait_until_count(index + 1);
        }
        daemon.control(Control::Replay(2));
        daemon.audio.wait_until_count(5);
        assert_eq!(daemon.audio.markers(), vec![1, 2, 3, 2, 3]);
        assert_eq!(daemon.history_texts(), vec!["a", "bb", "ccc"]);
        daemon.shutdown();
    }

    #[test]
    fn replay_more_than_history_plays_what_exists() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        daemon.control(Control::Replay(3)); // 빈 기록 — 아무 일도 없어야 한다
        daemon.submit(request(SpeechPriority::Main, "only", 0.5));
        daemon.audio.wait_until_count(1);
        daemon.control(Control::Replay(10));
        daemon.audio.wait_until_count(2);
        assert_eq!(daemon.audio.markers(), vec![4, 4]);
        daemon.shutdown();
    }

    #[test]
    fn scoped_replay_queues_only_that_sessions_companion_briefings() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        let mut history = daemon.history.lock().unwrap();
        for (text, id, lane) in [
            ("a", "codex", SpeechLane::Companion),
            ("bb", "claude", SpeechLane::Companion),
            ("ccc", "codex", SpeechLane::Companion),
            ("dddd", "codex", SpeechLane::Work),
        ] {
            history.push_back(SpeechRequest {
                session: Some(id.to_owned()),
                lane,
                ..request(SpeechPriority::Main, text, 0.5)
            });
        }
        drop(history);
        assert_eq!(daemon.replay(1, Some("other")), DaemonReply::Replayed(0));
        assert_eq!(daemon.replay(10, Some("codex")), DaemonReply::Replayed(2));
        daemon.audio.wait_until_count(2);
        assert_eq!(daemon.audio.markers(), vec![1, 3]);
        assert_eq!(daemon.history_texts(), vec!["a", "bb", "ccc", "dddd"]);
        daemon.shutdown();
    }

    #[test]
    fn socket_reports_actual_queue_and_mute_decisions() {
        use crate::mcp_speak_tool::SpeechSink;
        use crate::unix_socket::{UnixSocketClient, UnixSocketServer};
        let directory = tempfile::Builder::new()
            .prefix("vx")
            .tempdir_in("/tmp")
            .unwrap();
        let socket = directory.path().join("vox.sock");
        let server = Box::new(UnixSocketServer::new(socket.clone()).unwrap());
        let daemon = Arc::new(VoxDaemon::new(
            Some(server),
            SpeechQueue::new(1, Duration::from_secs(60)),
            RecordingBackend::new(None),
            RecordingAudio::new(Some(5)),
            || VoxConfiguration {
                muted_sessions: ["muted".to_owned()].into(),
                ..Default::default()
            },
            None,
        ));
        let running = Arc::clone(&daemon);
        let worker = std::thread::spawn(move || running.run());
        let client = UnixSocketClient::new(socket);
        let speech = |text| request(SpeechPriority::Main, text, 0.5);
        assert_eq!(
            SpeechSink::submit(&client, speech("first")),
            Ok(DaemonReply::Queued)
        );
        daemon.audio.wait_until_started(5);
        assert_eq!(
            SpeechSink::submit(&client, speech("second")),
            Ok(DaemonReply::Queued)
        );
        assert_eq!(
            SpeechSink::submit(&client, speech("second")),
            Ok(DaemonReply::Duplicate)
        );
        assert_eq!(
            SpeechSink::submit(&client, speech("third")),
            Ok(DaemonReply::QueueFull)
        );
        let muted = SpeechRequest {
            session: Some("muted".to_owned()),
            ..speech("muted")
        };
        assert_eq!(
            SpeechSink::submit(&client, muted),
            Ok(DaemonReply::Suppressed(SpeechSuppression::SessionMuted))
        );
        assert_eq!(client.replay("other", 1), Ok(DaemonReply::Replayed(0)));
        daemon.shutdown();
        assert_eq!(worker.join().unwrap(), Ok(()));
    }

    #[test]
    fn replay_respects_mute_at_playback_time() {
        let muted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = muted.clone();
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            move || VoxConfiguration {
                muted: flag.load(std::sync::atomic::Ordering::SeqCst),
                ..Default::default()
            },
            None,
        );
        daemon.submit(request(SpeechPriority::Main, "said", 0.5));
        daemon.audio.wait_until_count(1);
        muted.store(true, std::sync::atomic::Ordering::SeqCst);
        daemon.control(Control::Replay(1));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(daemon.audio.markers(), vec![4]);
        assert_eq!(
            daemon.backend.texts.lock().unwrap().len(),
            1,
            "재생 시점에 이미 거부될 발화는 합성하지 않는다"
        );
        daemon.shutdown();
    }

    #[test]
    fn muted_session_is_dropped_while_other_sessions_play() {
        let config = VoxConfiguration {
            muted_sessions: vec!["a".to_string()],
            ..Default::default()
        };
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            move || config.clone(),
            None,
        );
        let in_session = |text: &str, session: Option<&str>| SpeechRequest {
            session: session.map(str::to_string),
            ..request(SpeechPriority::Main, text, 0.5)
        };
        assert!(daemon.submit(in_session("muted", Some("a"))).is_none());
        assert!(daemon
            .submit(SpeechRequest {
                decision: true,
                ..in_session("decide", Some("a"))
            })
            .is_none());
        daemon.submit(in_session("other", Some("b")));
        daemon.submit(in_session("global", None));
        daemon.audio.wait_until_count(2);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(daemon.audio.markers(), vec![5, 6]);
        daemon.shutdown();
    }

    struct FailingAudio;
    impl AudioPlaying for FailingAudio {
        fn play(
            &self,
            _buffer: &crate::tts_backend::PcmBuffer,
            _gain: f64,
        ) -> Result<(), crate::audio_player::AudioPlayerError> {
            Err(crate::audio_player::AudioPlayerError::PlaybackFailed)
        }
        fn stop(&self) {}
    }

    #[test]
    fn playback_failure_records_error_and_skips_history_and_latency() {
        let dir = std::env::temp_dir().join(format!("vox-daemon-play-fail-{}", std::process::id()));
        let latency_url = dir.join("latency.jsonl");
        let _ = std::fs::remove_dir_all(&dir);
        let entries: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let entries_clone = entries.clone();
        let record_error: Arc<ErrorRecorder> = Arc::new(move |component, code, message| {
            entries_clone.lock().unwrap().push((
                component.to_string(),
                code.to_string(),
                message.to_string(),
            ));
        });
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            FailingAudio,
            VoxConfiguration::default,
            Some(record_error),
        )
        .with_latency_log(latency_url.clone());

        daemon.submit(request(SpeechPriority::Main, "hello", 0.8));
        daemon.backend.wait_until_count(1);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while entries.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }

        let recorded = entries.lock().unwrap().clone();
        assert!(
            recorded.iter().any(|(c, code, msg)| c == "daemon"
                && code == "synthesis_or_playback"
                && msg.contains("PlaybackFailed")),
            "{recorded:?}"
        );
        assert!(daemon.history_texts().is_empty());
        assert!(!latency_url.exists());

        // 효과음 전용 요청의 재생 실패도 기록한다.
        let before = recorded.len();
        daemon.submit(with_cue("", crate::earcon::Earcon::Done));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while entries.lock().unwrap().len() <= before && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(entries.lock().unwrap().len() > before);

        daemon.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_is_normal_and_not_recorded_as_an_error() {
        let errors = Arc::new(Mutex::new(Vec::new()));
        let recorded = errors.clone();
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::from_secs(60)),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            Some(Arc::new(move |_: &str, code: &str, _: &str| {
                recorded.lock().unwrap().push(code.to_string());
            })),
        );
        daemon.submit(request(SpeechPriority::Main, "same", 0.8));
        assert_eq!(
            daemon.submit(request(SpeechPriority::Main, "same", 0.8)),
            Some(QueueDecision::RejectedDuplicate)
        );
        assert!(errors.lock().unwrap().is_empty());
        daemon.shutdown();
    }

    #[test]
    fn rejected_duplicate_main_does_not_interrupt_active_subagent() {
        let backend = RecordingBackend::new(None);
        let audio = RecordingAudio::new(Some(10));
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::from_secs(60)),
            backend,
            audio,
            VoxConfiguration::default,
            None,
        );

        assert_eq!(
            daemon.submit(request(SpeechPriority::Main, "same", 0.8)),
            Some(QueueDecision::Accepted)
        );
        daemon.audio.wait_until_count(1);
        wait_for_history(&daemon, 1);

        assert_eq!(
            daemon.submit(request(SpeechPriority::Subagent, "sub-active", 0.5)),
            Some(QueueDecision::Accepted)
        );
        daemon.audio.wait_until_started(10);

        // 중복으로 거부된 main은 현재 재생 중인 subagent를 끊지 않는다.
        assert_eq!(
            daemon.submit(request(SpeechPriority::Main, "same", 0.8)),
            Some(QueueDecision::RejectedDuplicate)
        );
        assert_eq!(daemon.audio.stop_count(), 0);
        assert_eq!(daemon.active_voice().as_deref(), Some("F1"));

        daemon.shutdown();
    }

    #[test]
    fn ensure_worker_after_shutdown_does_not_spawn() {
        let daemon = VoxDaemon::new(
            None,
            SpeechQueue::new(8, Duration::ZERO),
            RecordingBackend::new(None),
            RecordingAudio::new(None),
            VoxConfiguration::default,
            None,
        );
        daemon.shutdown();
        {
            let mut state = daemon.state.lock().unwrap();
            daemon.ensure_worker(&mut state);
            assert!(state.worker.is_none());
        }
        assert_eq!(
            daemon.submit(request(SpeechPriority::Main, "after-shutdown", 0.8)),
            None
        );
        assert!(daemon.state.lock().unwrap().worker.is_none());
    }
}
