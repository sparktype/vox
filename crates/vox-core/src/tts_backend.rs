// PCM 오디오 버퍼와 TTS 백엔드가 구현해야 하는 합성 인터페이스
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct PcmBuffer {
    pub sample_rate: f64,
    pub channels: usize,
    pub samples: Vec<f32>,
    /// true면 앞 버퍼와 같은 문장의 이어지는 조각이라 문장 사이 쉼을 넣지 않는다(스트리밍 청크).
    pub continues_sentence: bool,
}

/// VoxCPM2 합성에 전달하는 제어 옵션(스타일 지시·참조 음성·CFG·확산 단계).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SynthesisOptions<'a> {
    pub instruct: Option<&'a str>,
    pub reference_audio: Option<&'a Path>,
    pub cfg_value: f64,
    pub inference_timesteps: usize,
}

impl Default for SynthesisOptions<'_> {
    fn default() -> Self {
        Self {
            instruct: None,
            reference_audio: None,
            cfg_value: 2.0,
            inference_timesteps: 10,
        }
    }
}

pub trait TtsBackend: Send + Sync {
    fn synthesize(&self, text: &str, voice: &str, speed: f64)
        -> Result<PcmBuffer, TtsBackendError>;

    /// 자연어 스타일 지시(`instruct`)와 함께 합성한다. 지원하지 않는 백엔드는 `synthesize`로 위임한다.
    fn synthesize_with_style(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        _instruct: Option<&str>,
    ) -> Result<PcmBuffer, TtsBackendError> {
        self.synthesize(text, voice, speed)
    }

    /// 문장마다 합성되는 대로 `sink`에 넘긴다(문장 사이 무음 없음). `sink`가 false면 남은 문장을 버린다.
    fn synthesize_sentences(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
        sink(self.synthesize(text, voice, speed)?);
        Ok(())
    }

    /// 자연어 스타일 지시(`instruct`)를 유지하며 문장 단위로 합성해 `sink`에 넘긴다.
    fn synthesize_sentences_with_style(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        instruct: Option<&str>,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
        if instruct.is_none() {
            return self.synthesize_sentences(text, voice, speed, sink);
        }
        sink(self.synthesize_with_style(text, voice, speed, instruct)?);
        Ok(())
    }

    /// 고른 엔진으로 합성한다. 엔진을 모르는 백엔드는 엔진을 무시하고 기본 합성으로 위임한다.
    fn synthesize_sentences_on(
        &self,
        _engine: crate::tts_engine::TtsEngine,
        text: &str,
        voice: &str,
        speed: f64,
        instruct: Option<&str>,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
        self.synthesize_sentences_with_style(text, voice, speed, instruct, sink)
    }

    /// VoxCPM2 제어 옵션(스타일·참조 음성·CFG·확산 단계)과 함께 문장 단위로 스트리밍 합성한다.
    fn synthesize_sentences_with_options(
        &self,
        text: &str,
        voice: &str,
        speed: f64,
        options: &SynthesisOptions<'_>,
        sink: &mut dyn FnMut(PcmBuffer) -> bool,
    ) -> Result<(), TtsBackendError> {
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

#[derive(Debug, PartialEq, Eq)]
pub enum TtsBackendError {
    SynthesisFailed,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Whole;
    impl TtsBackend for Whole {
        fn synthesize(
            &self,
            text: &str,
            _voice: &str,
            _speed: f64,
        ) -> Result<PcmBuffer, TtsBackendError> {
            Ok(PcmBuffer {
                sample_rate: 44_100.0,
                channels: 1,
                samples: vec![text.len() as f32],
                continues_sentence: false,
            })
        }
    }

    struct StyleAware {
        recorded: std::sync::Mutex<Vec<(String, Option<String>)>>,
    }
    impl TtsBackend for StyleAware {
        fn synthesize(
            &self,
            text: &str,
            _voice: &str,
            _speed: f64,
        ) -> Result<PcmBuffer, TtsBackendError> {
            self.recorded.lock().unwrap().push((text.to_string(), None));
            Ok(PcmBuffer {
                sample_rate: 24_000.0,
                channels: 1,
                samples: vec![1.0],
                continues_sentence: false,
            })
        }
        fn synthesize_with_style(
            &self,
            text: &str,
            _voice: &str,
            _speed: f64,
            instruct: Option<&str>,
        ) -> Result<PcmBuffer, TtsBackendError> {
            self.recorded
                .lock()
                .unwrap()
                .push((text.to_string(), instruct.map(str::to_string)));
            Ok(PcmBuffer {
                sample_rate: 24_000.0,
                channels: 1,
                samples: vec![2.0],
                continues_sentence: false,
            })
        }
    }

    #[test]
    fn default_sentence_synthesis_emits_the_whole_text_once() {
        let mut emitted = Vec::new();
        Whole
            .synthesize_sentences("ab. cd.", "F1", 1.0, &mut |buffer| {
                emitted.push(buffer.samples[0]);
                true
            })
            .unwrap();
        assert_eq!(emitted, vec![7.0]);
    }

    #[test]
    fn default_styled_synthesis_delegates_cleanly() {
        let mut emitted = Vec::new();
        Whole
            .synthesize_sentences_with_style("hello", "sohee", 1.0, Some("warmly"), &mut |buffer| {
                emitted.push(buffer.samples[0]);
                true
            })
            .unwrap();
        assert_eq!(emitted, vec![5.0]);

        let backend = StyleAware {
            recorded: std::sync::Mutex::new(Vec::new()),
        };
        let mut samples = Vec::new();
        backend
            .synthesize_sentences_with_style("first", "sohee", 1.0, None, &mut |buffer| {
                samples.push(buffer.samples[0]);
                true
            })
            .unwrap();
        backend
            .synthesize_sentences_with_style(
                "second",
                "sohee",
                1.0,
                Some("warm tone"),
                &mut |buffer| {
                    samples.push(buffer.samples[0]);
                    true
                },
            )
            .unwrap();
        assert_eq!(samples, vec![1.0, 2.0]);
        assert_eq!(
            backend.recorded.lock().unwrap().clone(),
            vec![
                ("first".to_string(), None),
                ("second".to_string(), Some("warm tone".to_string()))
            ]
        );
    }

    #[test]
    fn pcm_buffer_carries_mono_float_samples() {
        let buffer = PcmBuffer {
            sample_rate: 44_100.0,
            channels: 1,
            samples: vec![0.0, 0.5, -0.5],
            continues_sentence: false,
        };
        assert_eq!(buffer.sample_rate, 44_100.0);
        assert_eq!(buffer.channels, 1);
        assert_eq!(buffer.samples, vec![0.0, 0.5, -0.5]);
    }
}
