// MCP speak 도구 입력 봉투와 검증 규칙
use crate::voice_catalog::VoiceCatalog;
use std::collections::HashSet;

pub const MAXIMUM_TONE_CHARACTERS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeError {
    UnsupportedVersion,
    InvalidText,
    InvalidVoice,
    InvalidSpeed,
    InvalidVolume,
    InvalidTone,
}

pub fn validate_tone(tone: &str) -> Result<(), EnvelopeError> {
    if tone.chars().count() > MAXIMUM_TONE_CHARACTERS {
        return Err(EnvelopeError::InvalidTone);
    }
    if tone.chars().any(|c| c.is_control()) {
        return Err(EnvelopeError::InvalidTone);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeechEnvelope {
    pub v: i64,
    pub text: String,
    pub voice: String,
    pub speed: f64,
    pub volume: f64,
}

impl SpeechEnvelope {
    pub const MAXIMUM_TONE_CHARACTERS: usize = MAXIMUM_TONE_CHARACTERS;

    pub fn validate(&self) -> Result<(), EnvelopeError> {
        self.validate_with_voices(VoiceCatalog::allowed_voice_ids())
    }

    pub fn validate_tone(tone: &str) -> Result<(), EnvelopeError> {
        validate_tone(tone)
    }

    pub fn validate_text(text: &str) -> Result<(), EnvelopeError> {
        if text.is_empty() || text.chars().count() > 800 {
            return Err(EnvelopeError::InvalidText);
        }
        if text.chars().any(|c| c.is_control() && c != '\n') {
            return Err(EnvelopeError::InvalidText);
        }
        Ok(())
    }

    pub fn validate_with_voices(
        &self,
        allowed_voices: &HashSet<String>,
    ) -> Result<(), EnvelopeError> {
        if self.v != 1 {
            return Err(EnvelopeError::UnsupportedVersion);
        }
        Self::validate_text(&self.text)?;
        if !allowed_voices.contains(&self.voice)
            && !crate::tts_engine::is_valid_custom_voice_id(&self.voice)
        {
            return Err(EnvelopeError::InvalidVoice);
        }
        if !self.speed.is_finite() || !(0.7..=2.0).contains(&self.speed) {
            return Err(EnvelopeError::InvalidSpeed);
        }
        if !self.volume.is_finite() || !(0.0..=1.0).contains(&self.volume) {
            return Err(EnvelopeError::InvalidVolume);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_text_and_numbers() {
        let envelope = SpeechEnvelope {
            v: 1,
            text: "가".repeat(801),
            voice: "F1".to_string(),
            speed: 1.0,
            volume: 1.0,
        };
        assert_eq!(envelope.validate(), Err(EnvelopeError::InvalidText));

        let envelope = SpeechEnvelope {
            v: 1,
            text: "bad\ttext".to_string(),
            voice: "F1".to_string(),
            speed: 1.0,
            volume: 1.0,
        };
        assert_eq!(envelope.validate(), Err(EnvelopeError::InvalidText));

        let envelope = SpeechEnvelope {
            v: 1,
            text: "x".to_string(),
            voice: "F1".to_string(),
            speed: f64::NAN,
            volume: 1.0,
        };
        assert_eq!(envelope.validate(), Err(EnvelopeError::InvalidSpeed));

        let envelope = SpeechEnvelope {
            v: 1,
            text: "x".to_string(),
            voice: "F1".to_string(),
            speed: 1.0,
            volume: f64::INFINITY,
        };
        assert_eq!(envelope.validate(), Err(EnvelopeError::InvalidVolume));
    }

    #[test]
    fn accepts_arrow_sequence_in_text() {
        let envelope = SpeechEnvelope {
            v: 1,
            text: "A --> B".to_string(),
            voice: "F1".to_string(),
            speed: 1.0,
            volume: 0.8,
        };
        assert_eq!(envelope.validate(), Ok(()));
    }

    #[test]
    fn accepts_legacy_aliases_and_engine_voices() {
        for voice in [
            "announcer",
            "warm_female",
            "bright_female",
            "calm_female",
            "announcer_male",
            "warm_male",
            "crisp_male",
            "deep_male",
            "custom:my_anchor",
            "sohee",
            "ryan",
            "aiden",
            "serena",
            "vivian",
            "uncle_fu",
            "ono_anna",
            "eric",
            "dylan",
            "F1",
            "F5",
            "M1",
            "M5",
            "af_heart",
        ] {
            let envelope = SpeechEnvelope {
                v: 1,
                text: "hello".to_string(),
                voice: voice.to_string(),
                speed: 1.0,
                volume: 0.8,
            };
            assert_eq!(envelope.validate(), Ok(()), "voice {voice} should be valid");
        }
        let invalid_custom = SpeechEnvelope {
            v: 1,
            text: "hello".to_string(),
            voice: "custom:../bad".to_string(),
            speed: 1.0,
            volume: 0.8,
        };
        assert_eq!(invalid_custom.validate(), Err(EnvelopeError::InvalidVoice));
    }

    #[test]
    fn validates_tone_length_and_control_characters() {
        assert_eq!(validate_tone(""), Ok(()));
        assert_eq!(validate_tone(&"가".repeat(MAXIMUM_TONE_CHARACTERS)), Ok(()));
        assert_eq!(
            validate_tone(&"가".repeat(MAXIMUM_TONE_CHARACTERS + 1)),
            Err(EnvelopeError::InvalidTone)
        );
        assert_eq!(
            validate_tone("warm\nand calm"),
            Err(EnvelopeError::InvalidTone)
        );
        assert_eq!(validate_tone("warm\tcalm"), Err(EnvelopeError::InvalidTone));
        assert_eq!(
            validate_tone("warm\x00calm"),
            Err(EnvelopeError::InvalidTone)
        );
        assert_eq!(SpeechEnvelope::validate_tone("따뜻하고 경쾌하게"), Ok(()));
    }
}
