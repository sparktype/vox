// cpal 기반 오디오 재생 — vox-core의 AudioPlaying 트레이트 구현
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use vox_core::{AudioPlayerError, AudioPlaying, PcmBuffer};

pub(crate) trait AudioEngineDriving: Send + Sync {
    fn play(
        &self,
        samples: &[f32],
        sample_rate: f64,
        channels: usize,
    ) -> Result<(), AudioPlayerError>;
    fn stop(&self);
    fn rebuild(&self) -> Result<(), AudioPlayerError>;
}

pub struct AudioPlayer {
    driver: Box<dyn AudioEngineDriving>,
}

impl AudioPlayer {
    pub fn new() -> Self {
        AudioPlayer {
            driver: Box::new(CpalAudioDriver::new()),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_driver(driver: Box<dyn AudioEngineDriving>) -> Self {
        AudioPlayer { driver }
    }
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

const MIN_SAMPLE_RATE: f64 = 8_000.0;
const MAX_SAMPLE_RATE: f64 = 192_000.0;

fn is_supported_sample_rate(sample_rate: f64) -> bool {
    sample_rate.is_finite() && (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate)
}

/// 인터리브된 PCM을 채널별 Catmull-Rom 3차 보간으로 리샘플링한다.
/// macOS CoreAudio 장치는 24kHz를 네이티브로 받지 못하므로 장치의 기본 샘플레이트로 맞춰 준다.
fn resample(samples: &[f32], channels: usize, from_rate: f64, to_rate: f64) -> Vec<f32> {
    if samples.is_empty() || (from_rate - to_rate).abs() <= 1.0 {
        return samples.to_vec();
    }
    let frames = samples.len() / channels;
    let out_len = (frames as f64 * to_rate / from_rate).round().max(1.0) as usize;
    let last_idx = (frames - 1) as isize;
    let step = from_rate / to_rate;
    let mut output = Vec::with_capacity(out_len * channels);

    for i in 0..out_len {
        let pos = (i as f64) * step;
        let idx = pos.floor() as isize;
        let t = (pos - idx as f64) as f32;

        for channel in 0..channels {
            let sample_at = |k: isize| samples[k.clamp(0, last_idx) as usize * channels + channel];
            let y0 = sample_at(idx - 1);
            let y1 = sample_at(idx);
            let y2 = sample_at(idx + 1);
            let y3 = sample_at(idx + 2);

            let a0 = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
            let a1 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let a2 = -0.5 * y0 + 0.5 * y2;
            let value = ((a0 * t + a1) * t + a2) * t + y1;
            output.push(if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            });
        }
    }
    output
}

fn prepare_output_samples(
    samples: &[f32],
    input_channels: usize,
    output_channels: usize,
    sample_rate: f64,
    output_rate: f64,
) -> Vec<f32> {
    if input_channels == 2 && output_channels == 1 {
        let mono: Vec<f32> = samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[left, right]| 0.5 * left + 0.5 * right)
            .collect();
        resample(&mono, 1, sample_rate, output_rate)
    } else {
        resample(samples, input_channels, sample_rate, output_rate)
    }
}

impl AudioPlaying for AudioPlayer {
    fn play(&self, buffer: &PcmBuffer, gain: f64) -> Result<(), AudioPlayerError> {
        if !matches!(buffer.channels, 1 | 2)
            || !buffer.samples.len().is_multiple_of(buffer.channels)
            || !is_supported_sample_rate(buffer.sample_rate)
            || buffer.samples.is_empty()
            || !buffer.samples.iter().all(|s| s.is_finite())
            || !gain.is_finite()
        {
            return Err(AudioPlayerError::InvalidBuffer);
        }
        let admitted_gain = gain.clamp(0.0, 1.0) as f32;
        let samples: Vec<f32> = buffer.samples.iter().map(|s| s * admitted_gain).collect();
        let play = || {
            self.driver
                .play(&samples, buffer.sample_rate, buffer.channels)
        };
        if play().is_err() {
            self.driver.rebuild()?;
            play()?;
        }
        Ok(())
    }

    fn stop(&self) {
        self.driver.stop();
    }
}

struct PlaybackState {
    samples: Vec<f32>,
    channels: usize,
    fade_frames: usize,
    position: AtomicUsize,
    stopped: AtomicBool,
    /// `stopped` 이후 페이드아웃에 이미 내보낸 프레임 수.
    fade_pos: AtomicUsize,
    /// 장치가 사라지는 등 스트림이 죽어 끝난 경우. 정상 종료·`stop`과 구분한다.
    failed: AtomicBool,
    /// 완료 신호를 이미 보냈는지 여부. 콜백이 끝난 뒤 매 프레임 뮤텍스를 잡지 않게 한다.
    signalled: AtomicBool,
    finished: Mutex<bool>,
    finished_signal: Condvar,
}

impl PlaybackState {
    /// 클립 길이에 더하는 여유. 장치가 오류도 없이 콜백을 멈춘 경우에도 재생 스레드가 영원히 묶이지 않게 한다.
    const STALL_MARGIN: std::time::Duration = std::time::Duration::from_secs(3);
    /// 중단 시 페이드아웃 길이(300ms). 말이 뚝 끊기지 않고 잦아들게 한다.
    const FADE_SECONDS: f64 = 0.3;
    /// 페이드가 끝나길 기다리는 상한. 콜백이 안 돌아도 `stop`이 묶이지 않게 한다.
    const FADE_WAIT: std::time::Duration = std::time::Duration::from_millis(600);

    fn fade_frames_for(sample_rate: f64) -> usize {
        ((sample_rate * Self::FADE_SECONDS).round() as usize).max(1)
    }

    fn new(samples: Vec<f32>, sample_rate: f64, channels: usize) -> Self {
        PlaybackState {
            samples,
            channels,
            fade_frames: Self::fade_frames_for(sample_rate),
            position: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            fade_pos: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
            signalled: AtomicBool::new(false),
            finished: Mutex::new(false),
            finished_signal: Condvar::new(),
        }
    }

    /// 출력 버퍼를 채운다. 중단 요청이 있으면 남은 소리를 부드럽게 줄여 0으로 만든다.
    fn fill(&self, data: &mut [f32]) {
        if self.signalled.load(Ordering::SeqCst) {
            data.fill(0.0);
            return;
        }
        let start = self.position.load(Ordering::SeqCst);
        let remaining = self.samples.len().saturating_sub(start);
        let to_copy = remaining.min(data.len());
        data[..to_copy].copy_from_slice(&self.samples[start..start + to_copy]);
        data[to_copy..].fill(0.0);
        self.position.store(start + to_copy, Ordering::SeqCst);

        if self.stopped.load(Ordering::SeqCst) {
            let faded = self.fade_pos.load(Ordering::SeqCst);
            // 남은 소리가 페이드보다 짧으면 그 안에서 끝까지 줄인다(조각 끝에서 뚝 끊기지 않게).
            let fade_frames = self
                .fade_frames
                .min(faded + remaining / self.channels)
                .max(1);
            for (i, frame) in data.chunks_exact_mut(self.channels).enumerate() {
                let n = faded + i;
                let gain = if n >= fade_frames {
                    0.0
                } else {
                    let progress = n as f32 / fade_frames as f32;
                    0.5 * (1.0 + (std::f32::consts::PI * progress).cos())
                };
                for sample in frame {
                    *sample *= gain;
                }
            }
            let next = faded + data.len() / self.channels;
            self.fade_pos.store(next, Ordering::SeqCst);
            if next >= fade_frames {
                self.signal_finished();
                return;
            }
        }
        if start + to_copy >= self.samples.len() {
            self.signal_finished();
        }
    }

    fn wait_limit(frame_count: usize, sample_rate: f64) -> std::time::Duration {
        std::time::Duration::from_secs_f64(frame_count as f64 / sample_rate) + Self::STALL_MARGIN
    }

    fn signal_finished(&self) {
        if self.signalled.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut finished = self.finished.lock().unwrap();
        *finished = true;
        self.finished_signal.notify_all();
    }

    fn signal_failed(&self) {
        self.failed.store(true, Ordering::SeqCst);
        self.signal_finished();
    }

    /// 재생이 끝날 때까지 기다린다. 스트림 오류나 `limit` 초과는 `PlaybackFailed`다.
    fn wait(&self, limit: std::time::Duration) -> Result<(), AudioPlayerError> {
        let finished = self.finished.lock().unwrap();
        let (finished, _) = self
            .finished_signal
            .wait_timeout_while(finished, limit, |done| !*done)
            .unwrap();
        if !*finished || self.failed.load(Ordering::SeqCst) {
            return Err(AudioPlayerError::PlaybackFailed);
        }
        Ok(())
    }
}

/// 진행 중인 스트림과 세대 번호를 묶어 `play()` 도중 들어온 `stop()` 경합을 막는다.
struct ActivePlayback<S> {
    generation: u64,
    active: Option<(Arc<PlaybackState>, S)>,
}

impl<S> ActivePlayback<S> {
    fn new() -> Self {
        ActivePlayback {
            generation: 0,
            active: None,
        }
    }

    fn begin_play(&mut self) -> (u64, Option<(Arc<PlaybackState>, S)>) {
        self.generation = self.generation.wrapping_add(1);
        (self.generation, self.active.take())
    }

    fn cancel(&mut self) -> Option<(Arc<PlaybackState>, S)> {
        self.generation = self.generation.wrapping_add(1);
        self.active.take()
    }

    fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }

    /// 세대가 여전히 유효하면 스트림을 등록하고 `None`을 돌려준다. 이미 취소됐으면 등록하지 않고 되돌려 호출자가 즉시 버리게 한다.
    fn install(
        &mut self,
        generation: u64,
        state: Arc<PlaybackState>,
        stream: S,
    ) -> Option<(Arc<PlaybackState>, S)> {
        if self.generation != generation {
            return Some((state, stream));
        }
        self.active = Some((state, stream));
        None
    }

    /// 해당 세대가 여전히 활성 상태면 스트림을 꺼내 돌려준다(정상 종료·실패 시 페이드 대기 없이 즉시 해제).
    fn finish(&mut self, generation: u64) -> Option<(Arc<PlaybackState>, S)> {
        if self.generation == generation {
            self.active.take()
        } else {
            None
        }
    }
}

/// 열린 출력 스트림과, 콜백이 읽는 현재 재생 상태 칸. 칸만 바꾸면 스트림을 다시 열지 않고 이어 튼다.
struct OpenStream<S> {
    /// 놓으면 재생이 멈추므로 드롭될 때까지 들고만 있는다.
    _stream: S,
    slot: Arc<Mutex<Arc<PlaybackState>>>,
}

/// 정상 재생이 끝난 뒤 잠시 열어 둔 스트림. 스트리밍 청크마다 스트림을 여닫으면 약 150ms씩 소리가 빈다.
struct Parked<S> {
    token: u64,
    rate: f64,
    channels: usize,
    open: OpenStream<S>,
}

/// 같은 출력 형식이면 열어 둔 스트림을 꺼내 주고, 다르거나 쉬는 동안 장치가 사라졌으면 버린다.
fn take_reusable<S>(
    idle: &mut Option<Parked<S>>,
    rate: f64,
    channels: usize,
) -> Option<OpenStream<S>> {
    idle.take()
        .filter(|parked| parked.rate == rate && parked.channels == channels)
        .filter(|parked| {
            let state = parked.open.slot.lock().unwrap();
            !state.failed.load(Ordering::SeqCst)
        })
        .map(|parked| parked.open)
}

struct CpalAudioDriver {
    state: Mutex<ActivePlayback<OpenStream<cpal::Stream>>>,
    idle: Arc<Mutex<Option<Parked<cpal::Stream>>>>,
}

impl CpalAudioDriver {
    /// 다음 청크·발화가 오지 않으면 이 시간 뒤 스트림을 닫아 장치를 놓아 준다.
    const IDLE_KEEP: std::time::Duration = std::time::Duration::from_secs(1);

    fn new() -> Self {
        CpalAudioDriver {
            state: Mutex::new(ActivePlayback::new()),
            idle: Arc::new(Mutex::new(None)),
        }
    }

    fn park(&self, rate: f64, channels: usize, open: OpenStream<cpal::Stream>) {
        let mut idle = self.idle.lock().unwrap();
        let token = idle
            .as_ref()
            .map_or(0, |parked| parked.token.wrapping_add(1));
        *idle = Some(Parked {
            token,
            rate,
            channels,
            open,
        });
        drop(idle);
        let idle = self.idle.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Self::IDLE_KEEP);
            let mut idle = idle.lock().unwrap();
            if idle.as_ref().is_some_and(|parked| parked.token == token) {
                *idle = None;
            }
        });
    }

    fn fade_and_stop(active: Option<(Arc<PlaybackState>, OpenStream<cpal::Stream>)>) {
        if let Some((state, _stream)) = active {
            state.stopped.store(true, Ordering::SeqCst);
            // 스트림을 놓기 전에 페이드아웃이 끝나길 기다린다. 콜백이 완료를 알리면 재생 스레드도 함께 깬다.
            let _ = state.wait(PlaybackState::FADE_WAIT);
            state.signal_finished();
        }
    }
}

impl AudioEngineDriving for CpalAudioDriver {
    fn play(
        &self,
        samples: &[f32],
        sample_rate: f64,
        channels: usize,
    ) -> Result<(), AudioPlayerError> {
        // 이전 재생이 남아있으면 멈추고 새 세대를 발급한다 — Swift의 player.stop()+scheduleBuffer 교체와 동일.
        let (generation, previous) = self.state.lock().unwrap().begin_play();
        Self::fade_and_stop(previous);

        if !self.state.lock().unwrap().is_current(generation) {
            return Ok(());
        }

        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or(AudioPlayerError::PlaybackFailed)?;
        let default_config = device.default_output_config().ok();
        let output_rate = default_config
            .as_ref()
            .map(|config| config.sample_rate() as f64)
            .filter(|&rate| is_supported_sample_rate(rate))
            .unwrap_or(sample_rate);
        let output_channels = match default_config {
            Some(config) if config.channels() == 1 => 1,
            _ => channels,
        };
        let playback_samples =
            prepare_output_samples(samples, channels, output_channels, sample_rate, output_rate);
        let playback_frames = playback_samples.len() / output_channels;
        let config = cpal::StreamConfig {
            channels: output_channels as cpal::ChannelCount,
            sample_rate: output_rate.round() as cpal::SampleRate,
            buffer_size: cpal::BufferSize::Default,
        };

        let state = Arc::new(PlaybackState::new(
            playback_samples,
            output_rate,
            output_channels,
        ));
        let reusable = take_reusable(&mut self.idle.lock().unwrap(), output_rate, output_channels);
        let open = if let Some(open) = reusable {
            *open.slot.lock().unwrap() = state.clone();
            open
        } else {
            let slot = Arc::new(Mutex::new(state.clone()));
            let (callback_slot, error_slot) = (slot.clone(), slot.clone());
            let stream = device
                .build_output_stream(
                    config,
                    move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                        // 칸을 바꾸는 순간과 겹치면 이번 콜백만 무음으로 채운다(오디오 스레드는 기다리지 않는다).
                        match callback_slot.try_lock() {
                            Ok(state) => state.fill(data),
                            Err(_) => data.fill(0.0),
                        }
                    },
                    move |error: cpal::Error| {
                        // DeviceChanged는 cpal이 스트림을 새 기본 장치로 옮기므로 계속 재생한다.
                        if matches!(
                            error.kind(),
                            cpal::ErrorKind::DeviceNotAvailable
                                | cpal::ErrorKind::StreamInvalidated
                                | cpal::ErrorKind::HostUnavailable
                        ) {
                            error_slot.lock().unwrap().signal_failed();
                        }
                    },
                    None,
                )
                .map_err(|_| AudioPlayerError::PlaybackFailed)?;

            if !self.state.lock().unwrap().is_current(generation) {
                drop(stream);
                return Ok(());
            }

            stream
                .play()
                .map_err(|_| AudioPlayerError::PlaybackFailed)?;
            OpenStream {
                _stream: stream,
                slot,
            }
        };

        let rejected = self
            .state
            .lock()
            .unwrap()
            .install(generation, state.clone(), open);
        if rejected.is_some() {
            // `build_output_stream`/`stream.play` 도중 `stop()`이나 새 `play()`가 호출됐다 — 즉시 스트림을 놓아 재생을 중단한다.
            drop(rejected);
            return Ok(());
        }

        // 정상 종료든 타임아웃/장치 오류든 이미 끝났거나 멈춘 스트림이므로 FADE_WAIT 없이 즉시 해제한다.
        let outcome = state.wait(PlaybackState::wait_limit(playback_frames, output_rate));
        let finished = self.state.lock().unwrap().finish(generation);
        // 정상으로 끝난 스트림은 남은 꼬리를 마저 내보내며 다음 청크를 기다린다.
        if let (Ok(()), Some((_, open))) = (&outcome, finished) {
            self.park(output_rate, output_channels, open);
        }
        outcome
    }

    fn stop(&self) {
        let active = self.state.lock().unwrap().cancel();
        Self::fade_and_stop(active);
        self.idle.lock().unwrap().take();
    }

    fn rebuild(&self) -> Result<(), AudioPlayerError> {
        self.stop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    struct FakeAudioDriver {
        fail_first_play: bool,
        play_attempts: StdMutex<usize>,
        rebuild_count: StdMutex<usize>,
        last_samples: StdMutex<Vec<f32>>,
        last_sample_rate: StdMutex<f64>,
        last_channels: StdMutex<usize>,
    }
    impl FakeAudioDriver {
        fn new(fail_first_play: bool) -> Self {
            FakeAudioDriver {
                fail_first_play,
                play_attempts: StdMutex::new(0),
                rebuild_count: StdMutex::new(0),
                last_samples: StdMutex::new(Vec::new()),
                last_sample_rate: StdMutex::new(0.0),
                last_channels: StdMutex::new(0),
            }
        }
    }
    impl AudioEngineDriving for FakeAudioDriver {
        fn play(
            &self,
            samples: &[f32],
            sample_rate: f64,
            channels: usize,
        ) -> Result<(), AudioPlayerError> {
            let mut attempts = self.play_attempts.lock().unwrap();
            *attempts += 1;
            if self.fail_first_play && *attempts == 1 {
                return Err(AudioPlayerError::PlaybackFailed);
            }
            *self.last_samples.lock().unwrap() = samples.to_vec();
            *self.last_sample_rate.lock().unwrap() = sample_rate;
            *self.last_channels.lock().unwrap() = channels;
            Ok(())
        }
        fn stop(&self) {}
        fn rebuild(&self) -> Result<(), AudioPlayerError> {
            *self.rebuild_count.lock().unwrap() += 1;
            Ok(())
        }
    }

    #[test]
    fn scales_gain_and_rebuilds_exactly_once_after_driver_failure() {
        let driver = Arc::new(FakeAudioDriver::new(true));
        struct DriverRef(Arc<FakeAudioDriver>);
        impl AudioEngineDriving for DriverRef {
            fn play(
                &self,
                samples: &[f32],
                sample_rate: f64,
                channels: usize,
            ) -> Result<(), AudioPlayerError> {
                self.0.play(samples, sample_rate, channels)
            }
            fn stop(&self) {
                self.0.stop()
            }
            fn rebuild(&self) -> Result<(), AudioPlayerError> {
                self.0.rebuild()
            }
        }
        let player = AudioPlayer::with_driver(Box::new(DriverRef(driver.clone())));
        let buffer = PcmBuffer {
            sample_rate: 44_100.0,
            channels: 1,
            samples: vec![1.0, -0.5, 2.0],
            continues_sentence: false,
        };

        player.play(&buffer, 0.4).unwrap();

        assert_eq!(*driver.rebuild_count.lock().unwrap(), 1);
        assert_eq!(*driver.play_attempts.lock().unwrap(), 2);
        assert_eq!(*driver.last_samples.lock().unwrap(), vec![0.4, -0.2, 0.8]);
    }

    #[test]
    fn wait_returns_ok_once_playback_signals_finished() {
        let state = Arc::new(PlaybackState::new(vec![0.0; 4], 24_000.0, 1));
        let signaller = state.clone();
        let thread = std::thread::spawn(move || signaller.signal_finished());

        assert_eq!(state.wait(std::time::Duration::from_secs(5)), Ok(()));
        thread.join().unwrap();
    }

    #[test]
    fn wait_fails_fast_when_the_stream_reports_a_dead_device() {
        let state = Arc::new(PlaybackState::new(vec![0.0; 4], 24_000.0, 1));
        let signaller = state.clone();
        let thread = std::thread::spawn(move || signaller.signal_failed());

        assert_eq!(
            state.wait(std::time::Duration::from_secs(5)),
            Err(AudioPlayerError::PlaybackFailed)
        );
        thread.join().unwrap();
    }

    #[test]
    fn wait_gives_up_when_the_device_goes_silent_without_an_error() {
        let state = PlaybackState::new(vec![0.0; 4], 24_000.0, 1);

        assert_eq!(
            state.wait(std::time::Duration::from_millis(30)),
            Err(AudioPlayerError::PlaybackFailed)
        );
    }

    #[test]
    fn stop_fades_out_to_silence_then_signals_finished() {
        let fade_samples = PlaybackState::fade_frames_for(24_000.0);
        assert_eq!(fade_samples, 7_200);
        assert_eq!(PlaybackState::fade_frames_for(44_100.0), 13_230);

        let state = PlaybackState::new(vec![1.0; fade_samples * 2], 24_000.0, 1);
        state.stopped.store(true, Ordering::SeqCst);
        let mut first = vec![0.0; 500];
        state.fill(&mut first);
        assert!(
            first[0] > 0.99 && first.windows(2).all(|w| w[1] <= w[0]) && first[499] < first[0],
            "점점 줄어든다"
        );
        assert!(!*state.finished.lock().unwrap());

        let mut rest = vec![0.0; fade_samples];
        state.fill(&mut rest);
        assert!(
            rest[rest.len() - 400..].iter().all(|s| *s == 0.0),
            "끝은 무음"
        );
        assert!(*state.finished.lock().unwrap());
    }

    #[test]
    fn stop_near_the_end_of_a_chunk_still_fades_to_silence() {
        let state = PlaybackState::new(vec![1.0; 1_000], 24_000.0, 1);
        state.stopped.store(true, Ordering::SeqCst);
        let mut out = vec![0.0; 1_000];
        state.fill(&mut out);
        assert!(out[0] > 0.99 && out[999] < 0.001, "{} {}", out[0], out[999]);
        assert!(*state.finished.lock().unwrap());
    }

    #[test]
    fn stereo_fade_keeps_left_and_right_at_the_same_gain_per_frame() {
        let state = PlaybackState::new(vec![1.0, -1.0, 1.0, -1.0], 48_000.0, 2);
        state.stopped.store(true, Ordering::SeqCst);
        let (mut first, mut next) = ([0.0; 2], [0.0; 2]);

        state.fill(&mut first);
        state.fill(&mut next);

        assert_eq!(first, [1.0, -1.0]);
        assert!(next[0] > 0.0 && next[0] < 1.0);
        assert_eq!(next[0], -next[1]);
    }

    #[test]
    fn wait_limit_is_clip_duration_plus_margin() {
        assert_eq!(
            PlaybackState::wait_limit(44_100, 44_100.0),
            std::time::Duration::from_secs(1) + PlaybackState::STALL_MARGIN
        );
        assert_eq!(
            PlaybackState::wait_limit(24_000, 24_000.0),
            std::time::Duration::from_secs(1) + PlaybackState::STALL_MARGIN
        );
    }

    #[test]
    fn rejects_invalid_pcm_without_calling_driver() {
        let driver = Arc::new(FakeAudioDriver::new(false));
        struct DriverRef(Arc<FakeAudioDriver>);
        impl AudioEngineDriving for DriverRef {
            fn play(
                &self,
                samples: &[f32],
                sample_rate: f64,
                channels: usize,
            ) -> Result<(), AudioPlayerError> {
                self.0.play(samples, sample_rate, channels)
            }
            fn stop(&self) {
                self.0.stop()
            }
            fn rebuild(&self) -> Result<(), AudioPlayerError> {
                self.0.rebuild()
            }
        }
        let player = AudioPlayer::with_driver(Box::new(DriverRef(driver.clone())));

        let result = player.play(
            &PcmBuffer {
                sample_rate: 44_100.0,
                channels: 2,
                samples: vec![0.0, 0.0, 0.0],
                continues_sentence: false,
            },
            1.0,
        );
        assert_eq!(result, Err(AudioPlayerError::InvalidBuffer));
        assert_eq!(*driver.play_attempts.lock().unwrap(), 0);
    }

    #[test]
    fn parked_stream_is_reused_only_for_the_same_output_format() {
        let slot = || {
            Arc::new(Mutex::new(Arc::new(PlaybackState::new(
                vec![0.0],
                44_100.0,
                2,
            ))))
        };
        let parked = |stream| Parked {
            token: 1,
            rate: 44_100.0,
            channels: 2,
            open: OpenStream {
                _stream: stream,
                slot: slot(),
            },
        };
        let mut idle = Some(parked("a"));
        assert!(take_reusable(&mut idle, 48_000.0, 2).is_none());
        assert!(idle.is_none(), "형식이 다르면 버린다");
        let mut idle = Some(parked("b"));
        assert!(take_reusable(&mut idle, 44_100.0, 1).is_none());
        let mut idle = Some(parked("c"));
        assert_eq!(take_reusable(&mut idle, 44_100.0, 2).unwrap()._stream, "c");
        assert!(idle.is_none());
        assert!(take_reusable::<&str>(&mut None, 44_100.0, 2).is_none());
        let dead = parked("d");
        dead.open.slot.lock().unwrap().signal_failed();
        assert!(
            take_reusable(&mut Some(dead), 44_100.0, 2).is_none(),
            "장치가 사라진 스트림은 다시 쓰지 않는다"
        );
    }

    #[test]
    fn fill_signals_finished_once_and_never_relocks_afterward() {
        let state = PlaybackState::new(vec![0.5, -0.5], 24_000.0, 1);
        let mut first = [9.0; 4];
        state.fill(&mut first);
        assert_eq!(first, [0.5, -0.5, 0.0, 0.0]);
        assert!(state.signalled.load(Ordering::SeqCst));

        // 뮤텍스를 잡은 상태에서 다시 fill/signal_finished를 불러도 재잠금 없이 즉시 반환해야 한다.
        let guard = state.finished.lock().unwrap();
        assert!(*guard);
        let mut subsequent = [1.0; 4];
        state.fill(&mut subsequent);
        state.signal_finished();
        drop(guard);

        assert_eq!(subsequent, [0.0; 4]);
    }

    #[test]
    fn active_playback_releases_stream_on_finish_and_blocks_raced_stop() {
        let mut slot: ActivePlayback<&str> = ActivePlayback::new();

        // 정상 종료: finish(gen)이 스트림을 꺼내 즉시 해제한다.
        let (gen1, prev) = slot.begin_play();
        assert!(prev.is_none());
        let state1 = Arc::new(PlaybackState::new(vec![0.1], 24_000.0, 1));
        assert!(slot.install(gen1, state1, "stream1").is_none());
        let finished = slot.finish(gen1);
        assert_eq!(finished.map(|(_, s)| s), Some("stream1"));
        assert!(slot.finish(gen1).is_none());

        // 경합: build_output_stream/stream.play 도중 stop()이 호출되면 install이 거절하고 즉시 버린다.
        let (gen2, _) = slot.begin_play();
        assert!(slot.cancel().is_none());
        assert!(!slot.is_current(gen2));
        let state2 = Arc::new(PlaybackState::new(vec![0.2], 24_000.0, 1));
        let rejected = slot.install(gen2, state2, "stream2");
        assert_eq!(rejected.map(|(_, s)| s), Some("stream2"));

        // 선점: 새 play()가 시작된 뒤 이전 play()의 finish는 새 스트림을 건드리지 않는다.
        let (gen3, _) = slot.begin_play();
        let state3 = Arc::new(PlaybackState::new(vec![0.3], 24_000.0, 1));
        assert!(slot.install(gen3, state3, "stream3").is_none());
        let (gen4, preempted) = slot.begin_play();
        assert_eq!(preempted.map(|(_, s)| s), Some("stream3"));
        let state4 = Arc::new(PlaybackState::new(vec![0.4], 24_000.0, 1));
        assert!(slot.install(gen4, state4, "stream4").is_none());
        assert!(slot.finish(gen3).is_none());
        assert_eq!(slot.finish(gen4).map(|(_, s)| s), Some("stream4"));
    }

    #[test]
    fn forwards_mono_and_interleaved_stereo_to_the_driver() {
        let driver = Arc::new(FakeAudioDriver::new(false));
        struct DriverRef(Arc<FakeAudioDriver>);
        impl AudioEngineDriving for DriverRef {
            fn play(
                &self,
                samples: &[f32],
                sample_rate: f64,
                channels: usize,
            ) -> Result<(), AudioPlayerError> {
                self.0.play(samples, sample_rate, channels)
            }
            fn stop(&self) {
                self.0.stop()
            }
            fn rebuild(&self) -> Result<(), AudioPlayerError> {
                self.0.rebuild()
            }
        }
        let player = AudioPlayer::with_driver(Box::new(DriverRef(driver.clone())));

        player
            .play(
                &PcmBuffer {
                    sample_rate: 24_000.0,
                    channels: 1,
                    samples: vec![0.25, -0.25],
                    continues_sentence: false,
                },
                1.0,
            )
            .unwrap();
        assert_eq!(*driver.last_sample_rate.lock().unwrap(), 24_000.0);

        player
            .play(
                &PcmBuffer {
                    sample_rate: 44_100.0,
                    channels: 1,
                    samples: vec![0.5, -0.5],
                    continues_sentence: false,
                },
                1.0,
            )
            .unwrap();
        assert_eq!(*driver.last_sample_rate.lock().unwrap(), 44_100.0);
        assert_eq!(*driver.last_channels.lock().unwrap(), 1);

        let stereo = PcmBuffer {
            sample_rate: 48_000.0,
            channels: 2,
            samples: vec![0.5, -0.25, 0.0, 0.75],
            continues_sentence: false,
        };
        player.play(&stereo, 1.0).unwrap();
        assert_eq!(*driver.last_sample_rate.lock().unwrap(), 48_000.0);
        assert_eq!(*driver.last_channels.lock().unwrap(), 2);
        assert_eq!(*driver.last_samples.lock().unwrap(), stereo.samples);
    }

    #[test]
    fn rejects_nan_inf_empty_and_wrong_sample_rate_buffers() {
        let driver = Arc::new(FakeAudioDriver::new(false));
        struct DriverRef(Arc<FakeAudioDriver>);
        impl AudioEngineDriving for DriverRef {
            fn play(
                &self,
                samples: &[f32],
                sample_rate: f64,
                channels: usize,
            ) -> Result<(), AudioPlayerError> {
                self.0.play(samples, sample_rate, channels)
            }
            fn stop(&self) {
                self.0.stop()
            }
            fn rebuild(&self) -> Result<(), AudioPlayerError> {
                self.0.rebuild()
            }
        }
        let player = AudioPlayer::with_driver(Box::new(DriverRef(driver.clone())));

        let cases = [
            (
                PcmBuffer {
                    sample_rate: 24_000.0,
                    channels: 1,
                    samples: vec![],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: 0.0,
                    channels: 1,
                    samples: vec![0.1],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: -24_000.0,
                    channels: 1,
                    samples: vec![0.1],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: 1_000.0,
                    channels: 1,
                    samples: vec![0.1],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: f64::NAN,
                    channels: 1,
                    samples: vec![0.1],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: f64::INFINITY,
                    channels: 1,
                    samples: vec![0.1],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: 44_100.0,
                    channels: 1,
                    samples: vec![f32::NAN],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: 44_100.0,
                    channels: 1,
                    samples: vec![f32::INFINITY],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: 44_100.0,
                    channels: 1,
                    samples: vec![f32::NEG_INFINITY],
                    continues_sentence: false,
                },
                1.0,
            ),
            (
                PcmBuffer {
                    sample_rate: 44_100.0,
                    channels: 1,
                    samples: vec![0.1],
                    continues_sentence: false,
                },
                f64::NAN,
            ),
            (
                PcmBuffer {
                    sample_rate: 44_100.0,
                    channels: 1,
                    samples: vec![0.1],
                    continues_sentence: false,
                },
                f64::INFINITY,
            ),
        ];
        for (buffer, gain) in cases {
            assert_eq!(
                player.play(&buffer, gain),
                Err(AudioPlayerError::InvalidBuffer)
            );
        }
        assert_eq!(*driver.play_attempts.lock().unwrap(), 0);
    }

    #[test]
    fn resamples_24khz_audio_cleanly_to_hardware_rates() {
        let input: Vec<f32> = (0..240)
            .map(|i| {
                (0.5 * (2.0 * std::f64::consts::PI * 440.0 * (i as f64) / 24_000.0).sin()) as f32
            })
            .collect();

        assert_eq!(resample(&input, 1, 24_000.0, 24_000.0), input);
        assert!(resample(&[], 1, 24_000.0, 48_000.0).is_empty());

        let up48 = resample(&input, 1, 24_000.0, 48_000.0);
        assert_eq!(up48.len(), 480);
        assert!(up48.iter().all(|s| s.is_finite() && s.abs() <= 1.0));

        let up441 = resample(&input, 1, 24_000.0, 44_100.0);
        assert_eq!(up441.len(), 441);
        assert!(up441.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn resamples_stereo_by_frame_and_downmixes_for_mono_output() {
        let stereo = [1.0, 0.0, 0.5, 0.0];
        let upsampled = prepare_output_samples(&stereo, 2, 2, 24_000.0, 48_000.0);
        assert_eq!(upsampled.len(), 8);
        assert!(upsampled
            .as_chunks::<2>()
            .0
            .iter()
            .all(|&[_, right]| right == 0.0));
        assert_eq!(upsampled[4], 0.5);

        let downmixed = prepare_output_samples(&[1.0, -0.5, 0.0, 1.0], 2, 1, 48_000.0, 48_000.0);
        assert_eq!(downmixed, vec![0.25, 0.5]);
    }

    #[test]
    fn clamps_gain_to_unit_interval() {
        let driver = Arc::new(FakeAudioDriver::new(false));
        struct DriverRef(Arc<FakeAudioDriver>);
        impl AudioEngineDriving for DriverRef {
            fn play(
                &self,
                samples: &[f32],
                sample_rate: f64,
                channels: usize,
            ) -> Result<(), AudioPlayerError> {
                self.0.play(samples, sample_rate, channels)
            }
            fn stop(&self) {
                self.0.stop()
            }
            fn rebuild(&self) -> Result<(), AudioPlayerError> {
                self.0.rebuild()
            }
        }
        let player = AudioPlayer::with_driver(Box::new(DriverRef(driver.clone())));
        let buffer = PcmBuffer {
            sample_rate: 44_100.0,
            channels: 1,
            samples: vec![0.5, -0.25],
            continues_sentence: false,
        };

        player.play(&buffer, -1.0).unwrap();
        assert_eq!(*driver.last_samples.lock().unwrap(), vec![0.0, 0.0]);

        player.play(&buffer, 2.5).unwrap();
        assert_eq!(*driver.last_samples.lock().unwrap(), vec![0.5, -0.25]);
    }
}
