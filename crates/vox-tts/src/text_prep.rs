// 발화 텍스트 정규화(구어체 낭독 대본 변환)·정리·언어 판별 (VoxCPM2 MLX 워커 요청 준비)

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

/// 마크다운 기호, 표, 괄호·한자 병기, 화살표, 버전, 날짜, 단위를 구어체 낭독 대본으로 전처리한다.
/// 줄바꿈(`\n`)은 문장 분할기가 경계로 쓸 수 있게 보존한다.
pub fn normalize_for_tts(text: &str) -> String {
    let is_korean = detect_language(text) == "korean";
    let mut out_lines = Vec::new();
    let mut in_code_fence = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim();
        // 같은 줄에서 닫힌 펜스는 인라인 코드다. 토글하면 뒤 문장이 모두 사라진다.
        if trimmed.starts_with("```") && !trimmed[3..].contains("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }
        if is_horizontal_rule(trimmed) || is_table_separator(trimmed) {
            continue;
        }
        let line = strip_line_prefix(trimmed);
        let line = normalize_table_row(&line);
        let line = strip_markdown_links(&line);
        let line = strip_inline_markdown(&line);
        let line = unwrap_brackets(&line, is_korean);
        let line = normalize_arrows(&line, is_korean);
        let line = normalize_dates_and_versions(&line, is_korean);
        let line = normalize_units(&line, is_korean);
        let collapsed = collapse_inline_spaces(&line);
        if !collapsed.is_empty() {
            out_lines.push(collapsed);
        }
    }
    out_lines.join("\n")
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
        // VoxCPM2는 본문 속 괄호를 제어 지시로 해석할 수 있어 최종 방어로 제거한다.
        if matches!(ch, '(' | ')') {
            if !cleaned.is_empty() {
                pending_space = true;
            }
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

fn is_horizontal_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3
        && (compact.chars().all(|c| c == '-')
            || compact.chars().all(|c| c == '*')
            || compact.chars().all(|c| c == '_')
            || compact.chars().all(|c| c == '='))
}

fn is_table_separator(line: &str) -> bool {
    line.contains('|')
        && line.contains('-')
        && line
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn strip_line_prefix(line: &str) -> String {
    let mut rest = line.trim_start();
    // 인용구 `> `
    while let Some(after) = rest.strip_prefix('>') {
        rest = after.trim_start();
    }
    // 헤딩 `### 제목`
    if rest.starts_with('#') {
        let hashes = rest.bytes().take_while(|&b| b == b'#').count();
        if hashes <= 6 {
            let after = &rest[hashes..];
            if after.is_empty() || after.starts_with(' ') {
                rest = after.trim_start();
            }
        }
    }
    // 목록 불릿 `- `, `* `, `+ `
    for bullet in ["- ", "* ", "+ "] {
        if let Some(after) = rest.strip_prefix(bullet) {
            rest = after.trim_start();
            break;
        }
    }
    rest.to_string()
}

fn normalize_table_row(line: &str) -> String {
    if !line.contains('|') {
        return line.to_string();
    }
    let cells: Vec<&str> = line
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .filter(|cell| !cell.is_empty())
        .collect();
    cells.join(", ")
}

/// `[label](url)` 및 `![alt](url)` → `label` / `alt`.
fn strip_markdown_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let is_image = bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[');
        if is_image || bytes[i] == b'[' {
            let open = if is_image { i + 1 } else { i };
            if let Some(rel_close) = line[open + 1..].find(']') {
                let close = open + 1 + rel_close;
                if bytes.get(close + 1) == Some(&b'(') {
                    if let Some(rel_end) = line[close + 2..].find(')') {
                        let label = line[open + 1..close].trim();
                        if !label.is_empty() {
                            out.push_str(label);
                        }
                        i = close + 2 + rel_end + 1;
                        continue;
                    }
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 인라인 백틱 `` `code` ``, 굵게/기울임 `**`, `__`, `*`, `~~` 제거.
fn strip_inline_markdown(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '`' => {
                i += 1;
            }
            '*' => {
                // `**` 또는 단독 `*` 강조 제거(수식 2 * 3은 공백에 둘러싸이므로 보존).
                if chars.get(i + 1) == Some(&'*') {
                    i += 2;
                } else {
                    let prev_space = i == 0 || chars[i - 1].is_whitespace();
                    let next_space = i + 1 >= chars.len() || chars[i + 1].is_whitespace();
                    if !(prev_space && next_space) {
                        i += 1;
                    } else {
                        out.push('*');
                        i += 1;
                    }
                }
            }
            '~' if chars.get(i + 1) == Some(&'~') => {
                i += 2;
            }
            '_' if chars.get(i + 1) == Some(&'_') => {
                i += 2;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

/// 괄호 안 한자 병기(`표준(標準)`)는 버리고, 나머지 괄호는 구어체 쉼표 구절로 풀어낸다.
/// VoxCPM2가 본문 `(...)`를 음성 제어 프롬프트로 오인하지 않게 한다.
fn unwrap_brackets(line: &str, is_korean: bool) -> String {
    let mut out = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let close = match chars[i] {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '（' => Some('）'),
            '【' => Some('】'),
            _ => None,
        };
        if let Some(expected_close) = close {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == expected_close) {
                let end = i + 1 + rel_end;
                let inner: String = chars[i + 1..end].iter().collect();
                let inner = inner.trim();
                let only_hanja = is_korean
                    && !inner.is_empty()
                    && inner
                        .chars()
                        .all(|c| matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF) || c.is_whitespace());
                if !inner.is_empty() && !only_hanja {
                    let needs_comma = out
                        .trim_end()
                        .chars()
                        .next_back()
                        .is_some_and(|c| !matches!(c, ',' | '.' | '!' | '?' | ':' | ';'));
                    if needs_comma {
                        let trimmed_len = out.trim_end().len();
                        out.truncate(trimmed_len);
                        out.push_str(", ");
                    } else if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    out.push_str(inner);
                    if let Some(&next) = chars.get(end + 1) {
                        if next.is_ascii_alphanumeric() {
                            out.push(' ');
                        }
                    }
                }
                i = end + 1;
                continue;
            }
            // 짝이 안 맞는 여는 괄호도 제거한다.
            i += 1;
            continue;
        }
        if matches!(chars[i], ')' | ']' | '}' | '）' | '】') {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn normalize_arrows(line: &str, is_korean: bool) -> String {
    let replacement = if is_korean { ", " } else { " to " };
    let mut s = line
        .replace("-->", replacement)
        .replace("->", replacement)
        .replace("=>", replacement)
        .replace('→', replacement);
    // 한국어에서 `에서`나 쉼표 중복 정리
    while s.contains(", ,") {
        s = s.replace(", ,", ",");
    }
    s
}

/// ISO 날짜(`2026-12-29`)와 버전 표기(`v0.15.0`)를 읽기 쉬운 구어체로 바꾼다.
fn normalize_dates_and_versions(line: &str, is_korean: bool) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len() + 16);
    let mut i = 0;

    while i < bytes.len() {
        // ISO 날짜 YYYY-MM-DD (한국어 문맥에서 `YYYY년 M월 D일`)
        if is_korean
            && i + 10 <= bytes.len()
            && at_word_start(line, i)
            && bytes[i..i + 4].iter().all(u8::is_ascii_digit)
            && bytes[i + 4] == b'-'
            && bytes[i + 5..i + 7].iter().all(u8::is_ascii_digit)
            && bytes[i + 7] == b'-'
            && bytes[i + 8..i + 10].iter().all(u8::is_ascii_digit)
            && at_word_end(line, i + 10)
        {
            let year = &line[i..i + 4];
            let month: u32 = line[i + 5..i + 7].parse().unwrap_or(0);
            let day: u32 = line[i + 8..i + 10].parse().unwrap_or(0);
            if (1..=12).contains(&month) && (1..=31).contains(&day) {
                out.push_str(&format!("{year}년 {month}월 {day}일"));
                i += 10;
                continue;
            }
        }

        // 버전 `v0.15.0` / `v2.1`
        if (bytes[i] == b'v' || bytes[i] == b'V')
            && at_word_start(line, i)
            && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
        {
            let mut end = i + 1;
            let mut has_dot = false;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                if bytes[end] == b'.' {
                    has_dot = true;
                }
                end += 1;
            }
            if has_dot && bytes[end - 1].is_ascii_digit() && at_word_end(line, end) {
                let prefix = if is_korean { "버전 " } else { "version " };
                out.push_str(prefix);
                out.push_str(&line[i + 1..end]);
                i = end;
                continue;
            }
        }

        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// 숫자에 붙은 영문·기호 단위(`10GB`, `48kHz`, `100ms`, `2.5s`, `50%`)를 구어체로 풀어낸다.
fn normalize_units(line: &str, is_korean: bool) -> String {
    const UNITS: &[(&str, &str, &str)] = &[
        ("GHz", " 기가헤르츠", " gigahertz"),
        ("MHz", " 메가헤르츠", " megahertz"),
        ("kHz", " 킬로헤르츠", " kilohertz"),
        ("Hz", " 헤르츠", " hertz"),
        ("TB", " 테라바이트", " terabytes"),
        ("GB", " 기가바이트", " gigabytes"),
        ("MB", " 메가바이트", " megabytes"),
        ("KB", " 킬로바이트", " kilobytes"),
        ("ms", " 밀리초", " milliseconds"),
        ("s", "초", " seconds"),
        ("%", " 퍼센트", " percent"),
    ];

    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len() + 16);
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            let mut end = i;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                end += 1;
            }
            while end > start && bytes[end - 1] == b'.' {
                end -= 1;
            }
            let num_str = &line[start..end];
            // 숫자와 단위 사이 선택적 공백 허용 (단 `s`는 바로 붙은 `2.5s`만 치환)
            let after_space = if bytes.get(end) == Some(&b' ') {
                end + 1
            } else {
                end
            };
            let mut matched = None;
            for &(unit, ko, en) in UNITS {
                let probe = if unit == "s" || unit == "%" {
                    end
                } else {
                    after_space
                };
                let unit_end = probe + unit.len();
                if let Some(slice) = line.get(probe..unit_end) {
                    let eq = if unit == "%" {
                        slice == "%"
                    } else if unit == "s" {
                        slice == "s"
                    } else {
                        slice.eq_ignore_ascii_case(unit)
                    };
                    if eq && (unit == "%" || at_word_end(line, unit_end)) {
                        matched = Some((unit_end, if is_korean { ko } else { en }));
                        break;
                    }
                }
            }
            if let Some((unit_end, spoken)) = matched {
                out.push_str(num_str);
                out.push_str(spoken);
                i = unit_end;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn at_word_start(text: &str, byte_idx: usize) -> bool {
    !text[..byte_idx]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_ascii_alphanumeric())
}

fn at_word_end(text: &str, byte_idx: usize) -> bool {
    !text[byte_idx..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
}

fn collapse_inline_spaces(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut prev_space = false;
    for ch in line.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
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
    fn cleans_emojis_control_chars_parens_and_rejects_unspeakable_chunks() {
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
        assert_eq!(
            clean_chunk("(ignored tag) text"),
            Some("ignored tag text".to_string())
        );
    }

    #[test]
    fn normalizes_markdown_headings_emphasis_links_tables_and_code_blocks() {
        let input = "\
### 요약
- **빌드**가 `cargo test`에서 끝났습니다.
- 자세한 내용은 [문서](https://example.com)를 보세요.
| 항목 | 값 |
| --- | --- |
| 음질 | 48kHz |
```rust
fn main() {}
```";
        let normalized = normalize_for_tts(input);
        assert!(!normalized.contains('#'), "{normalized}");
        assert!(!normalized.contains("**"), "{normalized}");
        assert!(!normalized.contains('`'), "{normalized}");
        assert!(!normalized.contains("https://"), "{normalized}");
        assert!(!normalized.contains('|'), "{normalized}");
        assert!(!normalized.contains("fn main"), "{normalized}");
        assert!(normalized.contains("요약"), "{normalized}");
        assert!(normalized.contains("빌드가 cargo test에서 끝났습니다."), "{normalized}");
        assert!(normalized.contains("문서를 보세요."), "{normalized}");
        assert!(normalized.contains("음질, 48 킬로헤르츠"), "{normalized}");
    }

    #[test]
    fn unwraps_parentheses_and_drops_redundant_korean_hanja_glosses() {
        let ko = normalize_for_tts("표준(標準) 사양과 테스트(3건)가 끝났습니다.");
        assert!(!ko.contains('(') && !ko.contains(')'), "{ko}");
        assert!(!ko.contains('標'), "{ko}");
        assert_eq!(ko, "표준 사양과 테스트, 3건가 끝났습니다.");

        let en = normalize_for_tts("Tests passed (3 cases) cleanly.");
        assert!(!en.contains('(') && !en.contains(')'), "{en}");
        assert_eq!(en, "Tests passed, 3 cases cleanly.");
    }

    #[test]
    fn normalizes_units_dates_versions_and_arrows_per_language() {
        let ko = normalize_for_tts("2026-12-29 v0.15.0: 메모리 10GB, 48kHz, 100ms, 2.5s, 95% -> 완료.");
        assert!(ko.contains("2026년 12월 29일"), "{ko}");
        assert!(ko.contains("버전 0.15.0"), "{ko}");
        assert!(ko.contains("10 기가바이트"), "{ko}");
        assert!(ko.contains("48 킬로헤르츠"), "{ko}");
        assert!(ko.contains("100 밀리초"), "{ko}");
        assert!(ko.contains("2.5초"), "{ko}");
        assert!(ko.contains("95 퍼센트"), "{ko}");
        assert!(!ko.contains("->"), "{ko}");

        let en = normalize_for_tts("Release v2.1 uses 10GB at 48kHz in 2.5s (50%) -> ready.");
        assert!(en.contains("version 2.1"), "{en}");
        assert!(en.contains("10 gigabytes"), "{en}");
        assert!(en.contains("48 kilohertz"), "{en}");
        assert!(en.contains("2.5 seconds"), "{en}");
        assert!(en.contains("50 percent"), "{en}");
        assert!(en.contains(" to ready."), "{en}");
    }

    #[test]
    fn one_line_fence_does_not_swallow_the_rest() {
        assert_eq!(
            normalize_for_tts("```cargo test``` 통과했습니다.\n다음은 배포입니다."),
            "cargo test 통과했습니다.\n다음은 배포입니다."
        );
    }

    #[test]
    fn model_numbers_are_not_read_as_seconds() {
        assert_eq!(normalize_for_tts("A100s 서버와 mp4s"), "A100s 서버와 mp4s");
        assert_eq!(normalize_for_tts("약 100s 걸림"), "약 100초 걸림");
    }
}
