// 발화 텍스트 정리·언어 판별·화자 이름 변환 (MLX 워커 요청 준비)

/// 입력 문자의 유니코드 대역으로 언어 코드를 판별한다.
pub fn detect_language(text: &str) -> &'static str {
    let mut has_hangul = false;
    let mut has_kana = false;
    let mut has_cjk = false;

    for ch in text.chars() {
        let code = ch as u32;
        if matches!(code, 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7A3) {
            has_hangul = true;
        } else if (0x3040..=0x30FF).contains(&code) {
            has_kana = true;
        } else if (0x4E00..=0x9FFF).contains(&code) {
            has_cjk = true;
        }
    }

    if has_hangul {
        "korean"
    } else if has_kana {
        "japanese"
    } else if has_cjk {
        "chinese"
    } else {
        "english"
    }
}

/// 이모지·제어 문자를 정리하고 공백을 축약한다. 읽을 수 있는 문자가 없으면 `None`을 돌려준다.
pub fn clean_chunk(text: &str) -> Option<String> {
    let mut cleaned = String::with_capacity(text.len());
    let mut pending_space = false;

    for ch in text.chars() {
        if is_ignored_invisible(ch) {
            continue;
        }
        if ch.is_whitespace() || is_emoji_or_pictograph(ch) {
            if !cleaned.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if pending_space {
            cleaned.push(' ');
            pending_space = false;
        }
        cleaned.push(ch);
    }

    if cleaned.chars().any(is_speakable_char) {
        Some(cleaned)
    } else {
        None
    }
}

fn is_ignored_invisible(ch: char) -> bool {
    matches!(
        ch as u32,
        0x200B..=0x200F | 0x20E3 | 0xFE00..=0xFE0F | 0xFEFF | 0x1F3FB..=0x1F3FF | 0xE0000..=0xE007F
    )
}

fn is_emoji_or_pictograph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2190..=0x21FF
            | 0x2300..=0x23FF
            | 0x25A0..=0x25FF
            | 0x2600..=0x27BF
            | 0x2B00..=0x2BFF
            | 0x1F000..=0x1FAFF
    )
}

fn is_speakable_char(ch: char) -> bool {
    ch.is_alphanumeric()
        || matches!(
            ch as u32,
            0x1100..=0x11FF | 0x3040..=0x30FF | 0x3130..=0x318F | 0x4E00..=0x9FFF | 0xAC00..=0xD7A3
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_korean_japanese_chinese_and_english() {
        assert_eq!(detect_language("빌드가 끝났습니다."), "korean");
        assert_eq!(detect_language("ㄱㄴㄷ"), "korean");
        assert_eq!(detect_language("Hello 한국어 mixed"), "korean");
        assert_eq!(detect_language("東京に行きます"), "japanese");
        assert_eq!(detect_language("カタカナ"), "japanese");
        assert_eq!(detect_language("构建已完成"), "chinese");
        assert_eq!(detect_language("Build succeeded in 2.4s."), "english");
        assert_eq!(detect_language("12345"), "english");
    }

    #[test]
    fn cleans_emojis_control_chars_and_rejects_unspeakable_chunks() {
        assert_eq!(clean_chunk(""), None);
        assert_eq!(clean_chunk("   \t\n  "), None);
        assert_eq!(clean_chunk("🎉🚀✨✅"), None);
        assert_eq!(clean_chunk("... !!! --- ???"), None);
        assert_eq!(
            clean_chunk("✅ 빌드 완료! 🚀"),
            Some("빌드 완료!".to_string())
        );
        assert_eq!(
            clean_chunk("Hello\u{0007}   world\n\t!"),
            Some("Hello world !".to_string())
        );
        assert_eq!(
            clean_chunk("🚀Hello🎉World✨"),
            Some("Hello World".to_string())
        );
    }
}
