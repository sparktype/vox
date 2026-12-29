// 도우미 발화의 감정 상태(닫힌 enum), VoxCPM2 자연어 instruct 생성, 볼륨·쉼표 바이어스
use crate::configuration::EmotionMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechEmotion {
    Neutral,
    Warm,
    Focused,
    Concerned,
    Relieved,
    Tired,
    Excited,
    Calm,
    Urgent,
    Curious,
}

impl SpeechEmotion {
    pub const ALL: [SpeechEmotion; 10] = [
        SpeechEmotion::Neutral,
        SpeechEmotion::Warm,
        SpeechEmotion::Focused,
        SpeechEmotion::Concerned,
        SpeechEmotion::Relieved,
        SpeechEmotion::Tired,
        SpeechEmotion::Excited,
        SpeechEmotion::Calm,
        SpeechEmotion::Urgent,
        SpeechEmotion::Curious,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            SpeechEmotion::Neutral => "neutral",
            SpeechEmotion::Warm => "warm",
            SpeechEmotion::Focused => "focused",
            SpeechEmotion::Concerned => "concerned",
            SpeechEmotion::Relieved => "relieved",
            SpeechEmotion::Tired => "tired",
            SpeechEmotion::Excited => "excited",
            SpeechEmotion::Calm => "calm",
            SpeechEmotion::Urgent => "urgent",
            SpeechEmotion::Curious => "curious",
        }
    }

    pub fn from_str_value(value: &str) -> Option<Self> {
        match value {
            "neutral" => Some(SpeechEmotion::Neutral),
            "warm" => Some(SpeechEmotion::Warm),
            "focused" => Some(SpeechEmotion::Focused),
            "concerned" => Some(SpeechEmotion::Concerned),
            "relieved" => Some(SpeechEmotion::Relieved),
            "tired" => Some(SpeechEmotion::Tired),
            "excited" => Some(SpeechEmotion::Excited),
            "calm" => Some(SpeechEmotion::Calm),
            "urgent" => Some(SpeechEmotion::Urgent),
            "curious" => Some(SpeechEmotion::Curious),
            _ => None,
        }
    }
}

pub struct EmotionProsody;

impl EmotionProsody {
    /// 속도는 요청값(0.7..=2.0)을 유지하고, 감정에 맞는 볼륨 뉘앙스를 적용한다.
    pub fn apply(emotion: SpeechEmotion, speed: f64, volume: f64) -> (f64, f64) {
        let volume_factor = match emotion {
            SpeechEmotion::Urgent => 1.08,
            SpeechEmotion::Concerned | SpeechEmotion::Excited => 1.05,
            SpeechEmotion::Calm => 0.90,
            SpeechEmotion::Tired => 0.75,
            SpeechEmotion::Neutral
            | SpeechEmotion::Warm
            | SpeechEmotion::Focused
            | SpeechEmotion::Relieved
            | SpeechEmotion::Curious => 1.0,
        };
        (
            speed.clamp(0.7, 2.0),
            (volume * volume_factor).clamp(0.0, 1.0),
        )
    }

    /// 문장 사이 무음 길이(초). VoxCPM2 호흡 안정성(0.3~0.5초 권장)에 맞춘다.
    pub fn pause_seconds(emotion: SpeechEmotion) -> f64 {
        match emotion {
            SpeechEmotion::Urgent => 0.25,
            SpeechEmotion::Focused => 0.30,
            SpeechEmotion::Excited => 0.30,
            SpeechEmotion::Curious => 0.32,
            SpeechEmotion::Neutral => 0.35,
            SpeechEmotion::Relieved => 0.40,
            SpeechEmotion::Warm => 0.45,
            SpeechEmotion::Calm => 0.48,
            SpeechEmotion::Concerned => 0.50,
            SpeechEmotion::Tired => 0.65,
        }
    }

    /// 텍스트에 한글(음절·자모)이 포함되어 있는지 판별한다.
    pub fn contains_hangul(text: &str) -> bool {
        text.chars().any(|c| {
            matches!(
                c,
                '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}'
            )
        })
    }

    /// 에이전트가 넘긴 자유 형식 `tone` 문자열에서 `<`, `>`, `(`, `)`, 제어 문자를 제거하고 공백을 정규화한다.
    /// VoxCPM2는 `(instruct)text` 구문을 쓰므로 괄호 중첩을 사전에 차단한다.
    pub fn sanitize_tone(tone: &str) -> Option<String> {
        let stripped: String = tone
            .chars()
            .filter(|c| !matches!(c, '<' | '>' | '(' | ')') && !c.is_control())
            .collect();
        let collapsed = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
        (!collapsed.is_empty()).then_some(collapsed)
    }

    /// 합성할 본문에서 `<`, `>`와 줄바꿈 외 제어 문자를 제거하고 양끝 공백을 정리한다.
    /// ASCII 화살표는 `>`가 지워지기 전에 `→`로 바꿔 뒤의 낭독 변환이 읽을 수 있게 한다.
    pub fn sanitize_text(text: &str) -> String {
        let cleaned: String = text
            .replace("-->", "→")
            .replace("->", "→")
            .replace("=>", "→")
            .chars()
            .filter(|c| !matches!(c, '<' | '>') && (!c.is_control() || *c == '\n'))
            .collect();
        cleaned.trim().to_string()
    }

    /// 자연어 `instruct` 프롬프트를 한국어 또는 영어로 생성한다.
    pub fn build_instruct(
        emotion: SpeechEmotion,
        tone: Option<&str>,
        speed: f64,
        whisper: bool,
        is_korean: bool,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        if whisper {
            parts.push(
                if is_korean {
                    "밤에 방해되지 않도록 아주 나지막하고 부드럽게 속삭이듯"
                } else {
                    "speaking in a very soft, gentle, quiet whisper"
                }
                .to_string(),
            );
        }

        let emotion_cue = if is_korean {
            match emotion {
                SpeechEmotion::Neutral => "자연스럽고 또렷한 차분한 목소리로",
                SpeechEmotion::Warm => "따뜻하고 다정하며 친근한 어조로 부드러운 미소가 느껴지게",
                SpeechEmotion::Focused => "집중력 있고 간결하며 단단한 어조로 또렷하게",
                SpeechEmotion::Concerned => "진지하고 조심스럽지만 침착하게 우려가 전해지는 어조로",
                SpeechEmotion::Relieved => "안도감과 반가움이 담긴 한결 가볍고 밝은 목소리로",
                SpeechEmotion::Tired => "조금 지쳤지만 차분하고 나지막하며 느긋한 목소리로",
                SpeechEmotion::Excited => "기쁘고 생동감 넘치는 밝고 활기찬 목소리로",
                SpeechEmotion::Calm => "매우 평온하고 안정적이며 부드러운 목소리로",
                SpeechEmotion::Urgent => "긴박하고 분명하며 주의를 즉시 끄는 단호한 어조로",
                SpeechEmotion::Curious => "호기심이 어린 밝고 흥미로운 억양으로",
            }
        } else {
            match emotion {
                SpeechEmotion::Neutral => "in a natural, clear, calm voice",
                SpeechEmotion::Warm => "in a warm, gentle, friendly tone with a subtle smile",
                SpeechEmotion::Focused => "in a focused, crisp, steady, and articulate tone",
                SpeechEmotion::Concerned => {
                    "in a serious, careful, yet composed tone conveying concern"
                }
                SpeechEmotion::Relieved => {
                    "in a lighter, brighter, genuinely relieved and welcoming voice"
                }
                SpeechEmotion::Tired => "in a slightly weary yet calm, low, and unhurried voice",
                SpeechEmotion::Excited => {
                    "in a bright, energetic, genuinely excited and lively voice"
                }
                SpeechEmotion::Calm => "in a deeply calm, soothing, steady, and gentle voice",
                SpeechEmotion::Urgent => {
                    "in an urgent, clear, firm tone that commands immediate attention"
                }
                SpeechEmotion::Curious => "with a bright, intrigued, and curious inflection",
            }
        };
        parts.push(emotion_cue.to_string());

        if speed <= 0.85 {
            parts.push(
                if is_korean {
                    "천천히 여유 있는 속도로"
                } else {
                    "at a slow, unhurried pace"
                }
                .to_string(),
            );
        } else if speed >= 1.15 {
            parts.push(
                if is_korean {
                    "조금 빠르고 경쾌한 속도로"
                } else {
                    "at a brisk, lively pace"
                }
                .to_string(),
            );
        }

        if let Some(custom_tone) = tone.and_then(Self::sanitize_tone) {
            parts.push(custom_tone);
        }

        if is_korean {
            format!("{} 말해 주세요.", parts.join(", "))
        } else if whisper {
            format!("{}.", parts.join(", "))
        } else {
            format!("Speak {}.", parts.join(", "))
        }
    }

    /// VoxCPM2 전용 `(instruct)text` 제어 프롬프트를 생성한다.
    /// - `voice_prompt`가 `Some`이면 Voice Design 모드(화자 정체성 + 감정/속도/어조).
    /// - `voice_prompt`가 `None`이면 Controllable Cloning 모드(참조 음성이 음색을 담당하고, 프롬프트는 감정/속도/어조만 제어).
    pub fn build_voxcpm2_instruct(
        voice_prompt: Option<&str>,
        emotion: SpeechEmotion,
        emotion_mode: EmotionMode,
        tone: Option<&str>,
        speed: f64,
        whisper: bool,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(persona) = voice_prompt.map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(persona.to_string());
        }
        if whisper {
            parts.push("speaking in a very soft, gentle, quiet whisper".to_string());
        }

        let emotion_cue = if emotion_mode == EmotionMode::Calm && emotion != SpeechEmotion::Urgent {
            "in a calm, steady, clear, and composed broadcast tone"
        } else {
            match emotion {
                SpeechEmotion::Neutral => "in a natural, clear, balanced studio tone",
                SpeechEmotion::Warm => "in a warm, gentle, friendly tone with a subtle smile",
                SpeechEmotion::Focused => "in a focused, crisp, steady, and articulate tone",
                SpeechEmotion::Concerned => {
                    "in a serious, careful, yet composed tone conveying concern"
                }
                SpeechEmotion::Relieved => {
                    "in a lighter, brighter, genuinely relieved and welcoming tone"
                }
                SpeechEmotion::Tired => "in a slightly weary yet calm, low, and unhurried tone",
                SpeechEmotion::Excited => {
                    "in a bright, energetic, genuinely excited and lively tone"
                }
                SpeechEmotion::Calm => "in a deeply calm, soothing, steady, and gentle tone",
                SpeechEmotion::Urgent => {
                    "in an urgent, clear, firm tone that commands immediate attention"
                }
                SpeechEmotion::Curious => "with a bright, intrigued, and curious inflection",
            }
        };
        parts.push(emotion_cue.to_string());

        if emotion_mode == EmotionMode::Expressive && !whisper {
            parts.push("with rich, vivid emotional expression".to_string());
        }

        if speed <= 0.80 {
            parts.push("speaking very slowly and deliberately".to_string());
        } else if speed <= 0.90 {
            parts.push("speaking slightly slowly and clearly".to_string());
        } else if speed >= 1.26 {
            parts.push("speaking briskly at a fast pace".to_string());
        } else if speed >= 1.09 {
            parts.push("speaking slightly faster and crisply".to_string());
        }

        if let Some(custom_tone) = tone.and_then(Self::sanitize_tone) {
            parts.push(custom_tone);
        }

        parts
            .join(", ")
            .chars()
            .filter(|c| !matches!(c, '(' | ')'))
            .collect()
    }

    /// 하위 호환 래퍼: 태그 주입 없이 본문만 정제한다.
    pub fn spoken_text(_emotion: SpeechEmotion, text: &str) -> String {
        Self::sanitize_text(text)
    }

    /// 하위 호환 래퍼: 태그 주입 없이 본문만 정제한다.
    pub fn styled_text(
        _emotion: SpeechEmotion,
        text: &str,
        _punctuation: bool,
        _whisper: bool,
    ) -> String {
        Self::sanitize_text(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_ten_emotions_round_trip_string_and_serde() {
        assert_eq!(SpeechEmotion::ALL.len(), 10);
        for emotion in SpeechEmotion::ALL {
            let name = emotion.as_str();
            assert_eq!(SpeechEmotion::from_str_value(name), Some(emotion));
            let json = serde_json::to_string(&emotion).unwrap();
            assert_eq!(json, format!("\"{name}\""));
            let decoded: SpeechEmotion = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, emotion);
        }
        assert_eq!(SpeechEmotion::from_str_value("angry"), None);
    }

    #[test]
    fn apply_preserves_requested_speed_and_scales_volume_nuances() {
        for emotion in SpeechEmotion::ALL {
            assert_eq!(EmotionProsody::apply(emotion, 1.05, 0.5).0, 1.05);
        }
        let approx = |actual: f64, expected: f64| {
            assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}")
        };
        approx(
            EmotionProsody::apply(SpeechEmotion::Neutral, 1.0, 0.8).1,
            0.8,
        );
        approx(
            EmotionProsody::apply(SpeechEmotion::Urgent, 1.0, 0.5).1,
            0.54,
        );
        approx(
            EmotionProsody::apply(SpeechEmotion::Concerned, 1.0, 0.5).1,
            0.525,
        );
        approx(
            EmotionProsody::apply(SpeechEmotion::Excited, 1.0, 0.5).1,
            0.525,
        );
        approx(EmotionProsody::apply(SpeechEmotion::Calm, 1.0, 0.8).1, 0.72);
        approx(
            EmotionProsody::apply(SpeechEmotion::Tired, 1.0, 1.0).1,
            0.75,
        );
        approx(EmotionProsody::apply(SpeechEmotion::Warm, 1.0, 0.8).1, 0.8);
        approx(
            EmotionProsody::apply(SpeechEmotion::Focused, 1.0, 0.8).1,
            0.8,
        );
        approx(
            EmotionProsody::apply(SpeechEmotion::Relieved, 1.0, 0.8).1,
            0.8,
        );
        approx(
            EmotionProsody::apply(SpeechEmotion::Curious, 1.0, 0.8).1,
            0.8,
        );
    }

    #[test]
    fn clamps_to_legal_ranges() {
        let (high_speed, high_volume) = EmotionProsody::apply(SpeechEmotion::Urgent, 2.5, 1.0);
        assert_eq!(high_speed, 2.0);
        assert_eq!(high_volume, 1.0);
        let (low_speed, low_volume) = EmotionProsody::apply(SpeechEmotion::Tired, 0.4, 0.0);
        assert_eq!(low_speed, 0.7);
        assert_eq!(low_volume, 0.0);
    }

    #[test]
    fn sentence_pauses_cover_all_ten_emotions_in_expressive_order() {
        use SpeechEmotion::*;
        let pauses: Vec<f64> = [
            Urgent, Focused, Excited, Curious, Neutral, Relieved, Warm, Calm, Concerned, Tired,
        ]
        .map(EmotionProsody::pause_seconds)
        .to_vec();
        assert_eq!(
            pauses,
            vec![0.25, 0.30, 0.30, 0.32, 0.35, 0.40, 0.45, 0.48, 0.50, 0.65]
        );
    }

    #[test]
    fn contains_hangul_detects_korean_syllables_and_jamo() {
        assert!(EmotionProsody::contains_hangul("빌드가 끝났습니다."));
        assert!(EmotionProsody::contains_hangul("MCP 확인 ㅎㅎ"));
        assert!(!EmotionProsody::contains_hangul("Build succeeded."));
        assert!(!EmotionProsody::contains_hangul("12345 !@#"));
    }

    #[test]
    fn sanitize_text_strips_angle_brackets_and_control_chars_without_injecting_tags() {
        assert_eq!(EmotionProsody::sanitize_text("a <laugh> b"), "a laugh b");
        assert_eq!(
            EmotionProsody::sanitize_text("끝<났>습니다.\x07"),
            "끝났습니다."
        );
        assert_eq!(
            EmotionProsody::sanitize_text("line1\nline2"),
            "line1\nline2"
        );
        assert_eq!(EmotionProsody::sanitize_text(" < > "), "");
        assert_eq!(
            EmotionProsody::spoken_text(SpeechEmotion::Relieved, "끝났습니다."),
            "끝났습니다."
        );
        assert_eq!(
            EmotionProsody::styled_text(SpeechEmotion::Warm, "끝났습니다.", true, true),
            "끝났습니다."
        );
        assert!(
            !EmotionProsody::styled_text(SpeechEmotion::Relieved, "끝났습니다.", true, true)
                .contains('<')
        );
    }

    #[test]
    fn sanitize_tone_strips_brackets_controls_and_collapses_whitespace() {
        assert_eq!(
            EmotionProsody::sanitize_tone("  <따뜻하고> (차분히)   경쾌하게\x07 "),
            Some("따뜻하고 차분히 경쾌하게".to_string())
        );
        assert_eq!(EmotionProsody::sanitize_tone("   <>() \x00  "), None);
    }

    #[test]
    fn build_voxcpm2_instruct_supports_voice_design_cloning_modes_and_speed_tiers() {
        let design = EmotionProsody::build_voxcpm2_instruct(
            Some("A calm female announcer"),
            SpeechEmotion::Warm,
            EmotionMode::Expressive,
            Some("like a podcast (host)"),
            0.85,
            false,
        );
        assert!(design.contains("A calm female announcer"), "{design}");
        assert!(design.contains("warm, gentle, friendly"), "{design}");
        assert!(design.contains("vivid emotional expression"), "{design}");
        assert!(design.contains("slightly slowly"), "{design}");
        assert!(design.contains("like a podcast host"), "{design}");
        assert!(!design.contains('(') && !design.contains(')'), "{design}");

        // Controllable Cloning 모드(voice_prompt = None)는 화자 묘사 없이 감정/속도만 제어한다.
        let cloning = EmotionProsody::build_voxcpm2_instruct(
            None,
            SpeechEmotion::Excited,
            EmotionMode::Calm,
            None,
            1.30,
            true,
        );
        assert!(cloning.contains("quiet whisper"), "{cloning}");
        assert!(cloning.contains("composed broadcast tone"), "{cloning}");
        assert!(cloning.contains("fast pace"), "{cloning}");
        assert!(!cloning.contains("energetic"), "{cloning}");
    }

    #[test]
    fn build_instruct_generates_distinct_korean_and_english_prompts_for_every_emotion() {
        let mut ko_set = std::collections::HashSet::new();
        let mut en_set = std::collections::HashSet::new();
        for emotion in SpeechEmotion::ALL {
            let ko = EmotionProsody::build_instruct(emotion, None, 1.0, false, true);
            let en = EmotionProsody::build_instruct(emotion, None, 1.0, false, false);
            assert!(EmotionProsody::contains_hangul(&ko), "{emotion:?}: {ko}");
            assert!(!EmotionProsody::contains_hangul(&en), "{emotion:?}: {en}");
            assert!(!ko.contains('<') && !en.contains('<'));
            assert!(
                ko_set.insert(ko),
                "duplicate Korean instruct for {emotion:?}"
            );
            assert!(
                en_set.insert(en),
                "duplicate English instruct for {emotion:?}"
            );
        }
    }

    #[test]
    fn build_instruct_integrates_speed_whisper_and_custom_tone() {
        let ko_slow = EmotionProsody::build_instruct(
            SpeechEmotion::Calm,
            Some("친절한 라디오 DJ처럼"),
            0.80,
            true,
            true,
        );
        assert!(ko_slow.contains("속삭이듯"), "{ko_slow}");
        assert!(ko_slow.contains("평온"), "{ko_slow}");
        assert!(ko_slow.contains("천천히 여유 있는 속도로"), "{ko_slow}");
        assert!(ko_slow.contains("친절한 라디오 DJ처럼"), "{ko_slow}");

        let ko_fast =
            EmotionProsody::build_instruct(SpeechEmotion::Excited, None, 1.25, false, true);
        assert!(ko_fast.contains("생동감"), "{ko_fast}");
        assert!(ko_fast.contains("조금 빠르고 경쾌한 속도로"), "{ko_fast}");
        assert!(!ko_fast.contains("속삭이듯"), "{ko_fast}");

        let en_slow_whisper = EmotionProsody::build_instruct(
            SpeechEmotion::Warm,
            Some("like a reassuring colleague"),
            0.85,
            true,
            false,
        );
        assert!(
            en_slow_whisper.contains("speaking in a very soft, gentle, quiet whisper"),
            "{en_slow_whisper}"
        );
        assert!(
            en_slow_whisper.contains("warm, gentle, friendly tone"),
            "{en_slow_whisper}"
        );
        assert!(
            en_slow_whisper.contains("at a slow, unhurried pace"),
            "{en_slow_whisper}"
        );
        assert!(
            en_slow_whisper.contains("like a reassuring colleague"),
            "{en_slow_whisper}"
        );

        let en_fast =
            EmotionProsody::build_instruct(SpeechEmotion::Urgent, None, 1.15, false, false);
        assert!(en_fast.contains("urgent"), "{en_fast}");
        assert!(en_fast.contains("at a brisk, lively pace"), "{en_fast}");
        assert!(!en_fast.contains("whisper"), "{en_fast}");

        // 중간 속도(0.86..1.14)에는 속도 힌트를 덧붙이지 않는다.
        let mid = EmotionProsody::build_instruct(SpeechEmotion::Neutral, None, 0.93, false, false);
        assert!(!mid.contains("slow") && !mid.contains("brisk"), "{mid}");
    }

    #[test]
    fn sanitize_text_keeps_arrows_readable() {
        assert_eq!(
            EmotionProsody::sanitize_text("main -> dev => prod --> done"),
            "main → dev → prod → done"
        );
    }
}
