// 문장 경계 분할과 문장 간 무음 결합

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "inc", "ltd", "co", "corp",
    "eg", "ie", "e.g", "i.e", "u.s", "u.k", "a.m", "p.m", "ph.d", "al", "fig", "no", "vol", "jan",
    "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec",
];

pub struct TextSplitter;

impl TextSplitter {
    /// VoxCPM2의 안정적인 1문장 호흡을 위해 기본 청크 상한을 120자로 둔다.
    pub const DEFAULT_MAX_CHARS: usize = 120;

    /// 텍스트를 문장 단위로 나누고, `max_chars`를 넘는 긴 문장은 절/공백/문자 경계에서 추가로 분할한다.
    pub fn split_sentences(text: &str, max_chars: usize) -> Vec<String> {
        let mut chunks = Vec::new();
        for line in text.lines() {
            for sentence in split_line_into_sentences(line) {
                chunks.extend(split_overlong(&sentence, max_chars));
            }
        }
        chunks
    }

    /// `split_sentences`와 같되 각 조각이 진짜 문장 시작인지(`true`) 함께 돌려준다.
    /// 길이 초과로 잘린 뒤 조각과, 종결부호 없이 끝난 줄 다음 줄의 첫 조각은 `false`.
    pub fn split_sentences_marked(text: &str, max_chars: usize) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        let mut at_boundary = true; // 앞 줄이 종결부호로 끝났거나 첫 줄
        for line in text.lines() {
            let sentences = split_line_into_sentences(line);
            let Some(last) = sentences.last() else {
                continue;
            };
            let ends_clean = ends_with_terminator(last);
            for (i, sentence) in sentences.iter().enumerate() {
                for (j, piece) in split_overlong(sentence, max_chars).into_iter().enumerate() {
                    out.push((piece, j == 0 && (i > 0 || at_boundary)));
                }
            }
            at_boundary = ends_clean;
        }
        out
    }

    /// 여러 PCM 청크 사이에 `silence_seconds` 길이의 무음을 끼워 하나로 합친다.
    pub fn concat_with_silence(
        chunks: &[Vec<f32>],
        sample_rate: f64,
        silence_seconds: f64,
    ) -> Vec<f32> {
        let non_empty: Vec<&[f32]> = chunks
            .iter()
            .filter(|chunk| !chunk.is_empty())
            .map(Vec::as_slice)
            .collect();
        if non_empty.is_empty() {
            return Vec::new();
        }
        if non_empty.len() == 1 {
            return non_empty[0].to_vec();
        }

        let gap_samples = if sample_rate.is_finite()
            && sample_rate > 0.0
            && silence_seconds.is_finite()
            && silence_seconds > 0.0
        {
            (sample_rate * silence_seconds).round() as usize
        } else {
            0
        };

        let audio_samples: usize = non_empty.iter().map(|chunk| chunk.len()).sum();
        let total = audio_samples + gap_samples * (non_empty.len() - 1);
        let mut combined = Vec::with_capacity(total);
        for (idx, chunk) in non_empty.iter().enumerate() {
            if idx > 0 && gap_samples > 0 {
                combined.extend(std::iter::repeat_n(0.0_f32, gap_samples));
            }
            combined.extend_from_slice(chunk);
        }
        combined
    }
}

fn split_line_into_sentences(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let len = chars.len();
    let mut sentences = Vec::new();
    let mut start_byte = 0usize;
    let mut i = 0usize;

    while i < len {
        let (byte_pos, ch) = chars[i];
        if !is_sentence_terminator(ch) {
            i += 1;
            continue;
        }

        let first_term = ch;
        let first_term_byte = byte_pos;
        let mut end_idx = i + 1;
        while end_idx < len && is_sentence_terminator(chars[end_idx].1) {
            end_idx += 1;
        }
        let is_single_ascii_dot = first_term == '.' && end_idx == i + 1;

        while end_idx < len && is_closing_punct(chars[end_idx].1) {
            end_idx += 1;
        }

        let boundary = if is_cjk_terminator(first_term) || end_idx >= len {
            true
        } else {
            let next_ch = chars[end_idx].1;
            let followed_by_break = next_ch.is_whitespace() || is_cjk_or_hangul(next_ch);
            if !followed_by_break {
                false
            } else {
                let before = trimmed[start_byte..first_term_byte].trim_start();
                // 문장 첫머리의 `1.`은 목록 번호다. 끊으면 숫자만 따로 합성된다.
                let list_number =
                    !before.is_empty() && before.bytes().all(|b| b.is_ascii_digit());
                !(is_single_ascii_dot && (list_number || ends_with_abbreviation(before)))
            }
        };

        if boundary {
            let end_byte = if end_idx < len {
                chars[end_idx].0
            } else {
                trimmed.len()
            };
            let piece = trimmed[start_byte..end_byte].trim();
            if !piece.is_empty() {
                sentences.push(piece.to_string());
            }
            start_byte = end_byte;
        }
        i = end_idx;
    }

    if start_byte < trimmed.len() {
        let tail = trimmed[start_byte..].trim();
        if !tail.is_empty() {
            sentences.push(tail.to_string());
        }
    }
    sentences
}

fn ends_with_terminator(sentence: &str) -> bool {
    sentence
        .trim_end_matches(is_closing_punct)
        .chars()
        .next_back()
        .is_some_and(is_sentence_terminator)
}

fn split_overlong(sentence: &str, max_chars: usize) -> Vec<String> {
    let limit = max_chars.max(1);
    let mut remaining = sentence.trim();
    if remaining.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    while remaining.chars().count() > limit {
        let chars: Vec<(usize, char)> = remaining.char_indices().collect();
        let min_clause_idx = limit / 3;

        let clause_split = (min_clause_idx..limit)
            .rev()
            .find(|&idx| {
                // `1,234`·`12:30`의 구두점은 절 경계가 아니다.
                let inside_number = idx > 0
                    && chars[idx - 1].1.is_ascii_digit()
                    && chars[idx + 1].1.is_ascii_digit();
                is_clause_punct(chars[idx].1) && !inside_number
            })
            .map(|idx| chars[idx + 1].0);

        let split_byte = clause_split
            .or_else(|| {
                (1..=limit)
                    .rev()
                    .find(|&idx| chars[idx].1.is_whitespace())
                    .map(|idx| chars[idx].0)
            })
            .unwrap_or_else(|| chars[limit].0);

        let head = remaining[..split_byte].trim();
        if !head.is_empty() {
            out.push(head.to_string());
        }
        remaining = remaining[split_byte..].trim_start();
    }
    if !remaining.is_empty() {
        out.push(remaining.to_string());
    }
    out
}

fn is_sentence_terminator(ch: char) -> bool {
    matches!(ch, '.' | '!' | '?' | '。' | '！' | '？')
}

fn is_cjk_terminator(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？')
}

fn is_closing_punct(ch: char) -> bool {
    matches!(
        ch,
        '"' | '\'' | ')' | ']' | '}' | '”' | '’' | '」' | '』' | '》' | '）' | '】'
    )
}

fn is_clause_punct(ch: char) -> bool {
    matches!(ch, ',' | ';' | ':' | '、' | '，' | '—' | '–')
}

fn is_cjk_or_hangul(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF | 0x3040..=0x30FF | 0x3130..=0x318F | 0x4E00..=0x9FFF | 0xAC00..=0xD7A3
    )
}

fn ends_with_abbreviation(prefix: &str) -> bool {
    let mut start = prefix.len();
    for (idx, ch) in prefix.char_indices().rev() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            start = idx;
        } else {
            break;
        }
    }
    let token = prefix[start..].trim_start_matches('.');
    if token.is_empty() {
        return false;
    }
    let lower = token.to_ascii_lowercase();
    ABBREVIATIONS.contains(&lower.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_korean_and_english_sentences() {
        let text = "빌드가 끝났습니다. 테스트도 통과했어요! Ready to ship? Let's go.";
        assert_eq!(
            TextSplitter::split_sentences(text, 160),
            vec![
                "빌드가 끝났습니다.",
                "테스트도 통과했어요!",
                "Ready to ship?",
                "Let's go.",
            ]
        );
    }

    #[test]
    fn splits_cjk_fullwidth_punctuation_and_newlines() {
        let text = "完了しました。次へ進みます！\nLine two.";
        assert_eq!(
            TextSplitter::split_sentences(text, 160),
            vec!["完了しました。", "次へ進みます！", "Line two."]
        );
    }

    #[test]
    fn respects_abbreviation_word_boundaries() {
        assert_eq!(
            TextSplitter::split_sentences("Dr. Kim arrived. Mr. Lee left.", 160),
            vec!["Dr. Kim arrived.", "Mr. Lee left."]
        );
        assert_eq!(
            TextSplitter::split_sentences("BestCo. Next.", 160),
            vec!["BestCo.", "Next."]
        );
        assert_eq!(
            TextSplitter::split_sentences("Use e.g. Rust, etc. It works.", 160),
            vec!["Use e.g. Rust, etc. It works."]
        );
        assert_eq!(
            TextSplitter::split_sentences("Check v1.2.3 in src/lib.rs. Done.", 160),
            vec!["Check v1.2.3 in src/lib.rs.", "Done."]
        );
    }

    #[test]
    fn splits_overlong_chunks_safely_on_utf8_and_clauses() {
        let clause_text = "alpha, beta, gamma, delta, epsilon";
        let chunks = TextSplitter::split_sentences(clause_text, 20);
        assert_eq!(chunks, vec!["alpha, beta, gamma,", "delta, epsilon"]);
        assert!(chunks.iter().all(|c| c.chars().count() <= 20));

        let continuous_korean = "가나다라마바사아자차카타파하가나다라마바사아자차카";
        let ko_chunks = TextSplitter::split_sentences(continuous_korean, 10);
        assert_eq!(
            ko_chunks,
            vec!["가나다라마바사아자차", "카타파하가나다라마바", "사아자차카"]
        );
        assert!(ko_chunks.iter().all(|c| c.chars().count() <= 10));
    }

    #[test]
    fn marked_split_flags_real_sentence_starts() {
        let m = |t: &str, n| TextSplitter::split_sentences_marked(t, n);
        assert_eq!(
            m("첫째입니다. 둘째입니다.", 160),
            vec![("첫째입니다.".into(), true), ("둘째입니다.".into(), true)]
        );
        // 길이 초과로 잘린 뒤 조각은 문장 중간이다.
        assert_eq!(
            m("alpha, beta, gamma, delta, epsilon", 20),
            vec![
                ("alpha, beta, gamma,".into(), true),
                ("delta, epsilon".into(), false)
            ]
        );
        // 종결부호 없이 끝난 줄 다음 줄은 이어지는 조각, 종결부호로 끝났으면 경계.
        assert_eq!(
            m("끝나지 않은 줄\n다음 줄.", 160),
            vec![("끝나지 않은 줄".into(), true), ("다음 줄.".into(), false)]
        );
        assert_eq!(
            m("끝난 줄.\n다음 줄.", 160),
            vec![("끝난 줄.".into(), true), ("다음 줄.".into(), true)]
        );
        // 닫는 따옴표 뒤의 종결부호도 종결로 본다.
        assert!(m("그가 말했다.\"끝!\"\n다음.", 160)[2].1);
    }

    #[test]
    fn concatenates_chunks_with_silence_between_non_empty_segments() {
        let chunks = vec![vec![0.5, -0.5], Vec::new(), vec![0.25]];
        let combined = TextSplitter::concat_with_silence(&chunks, 24_000.0, 0.001);
        // 24_000 * 0.001 = 24 silence samples between [0.5, -0.5] and [0.25]
        assert_eq!(combined.len(), 2 + 24 + 1);
        assert_eq!(&combined[..2], &[0.5, -0.5]);
        assert!(combined[2..26].iter().all(|&s| s == 0.0));
        assert_eq!(combined[26], 0.25);

        assert!(TextSplitter::concat_with_silence(&[], 24_000.0, 0.15).is_empty());
        assert_eq!(
            TextSplitter::concat_with_silence(&[vec![0.1, 0.2]], 24_000.0, 0.15),
            vec![0.1, 0.2]
        );
    }

    #[test]
    fn list_number_stays_with_its_item() {
        assert_eq!(
            TextSplitter::split_sentences("1. 첫째입니다. 2. 둘째입니다.\n10. 열째입니다.", 120),
            vec!["1. 첫째입니다.", "2. 둘째입니다.", "10. 열째입니다."]
        );
        // 문장 끝의 숫자는 그대로 경계다.
        assert_eq!(
            TextSplitter::split_sentences("남은 작업은 3. 다음은 배포입니다.", 120),
            vec!["남은 작업은 3.", "다음은 배포입니다."]
        );
    }

    #[test]
    fn overlong_split_never_cuts_inside_a_number() {
        assert_eq!(
            TextSplitter::split_sentences("요청 수는 모두 1,234 건입니다", 12),
            vec!["요청 수는 모두", "1,234 건입니다"]
        );
    }
}
