// 설정의 발음 사전으로 합성 직전 영어 용어를 읽기 쉬운 표기로 바꾼다
use std::collections::HashMap;

pub struct Pronunciation;

impl Pronunciation {
    /// 길이 내림차순·사전순으로 미리 정렬된 기본 표기. `lexicon`이 비어 있을 때 할당 없이 재사용한다.
    /// 한국어 문장에 섞여 읽기 어색해지기 쉬운 기술 약어와 제품명을 포함한다(사용자 사전이 항상 우선).
    const DEFAULT_ENTRIES: &[(&str, &str)] = &[
        ("Codex", "코덱스"),
        ("HTTPS", "에이치티티피에스"),
        ("Grok", "그록"),
        ("HTML", "에이치티엠엘"),
        ("HTTP", "에이치티티피"),
        ("JSON", "제이슨"),
        ("YAML", "야믈"),
        ("API", "에이피아이"),
        ("CLI", "씨엘아이"),
        ("CPU", "씨피유"),
        ("CSS", "씨에스에스"),
        ("GPU", "지피유"),
        ("LLM", "엘엘엠"),
        ("MCP", "엠씨피"),
        ("PID", "피아이디"),
        ("SDK", "에스디케이"),
        ("SQL", "에스큐엘"),
        ("SSH", "에스에스에이치"),
        ("TTS", "티티에스"),
        ("UDS", "유디에스"),
        ("URL", "유알엘"),
        ("vox", "복스"),
        ("CD", "씨디"),
        ("CI", "씨아이"),
        ("PR", "피알"),
        ("UI", "유아이"),
    ];

    /// 사용자가 같은 단어를 지우거나 바꾸기 전까지 쓰는 기본 표기. 사용자 사전이 있으면 그것이 이긴다.
    pub fn defaults() -> HashMap<String, String> {
        Self::DEFAULT_ENTRIES
            .iter()
            .map(|&(term, spoken)| (term.to_string(), spoken.to_string()))
            .collect()
    }

    /// 단어 경계(앞뒤가 ASCII 영숫자가 아님)에서 대소문자를 무시하고 바꾼다. 긴 항목이 먼저다.
    pub fn apply(text: &str, lexicon: &HashMap<String, String>) -> String {
        if lexicon.is_empty() {
            return Self::apply_entries(text, Self::DEFAULT_ENTRIES);
        }
        let mut user_entries: Vec<(&str, &str)> = lexicon
            .iter()
            .filter(|(term, _)| !term.is_empty())
            .map(|(t, s)| (t.as_str(), s.as_str()))
            .collect();
        if user_entries.is_empty() {
            return Self::apply_entries(text, Self::DEFAULT_ENTRIES);
        }
        // 대소문자만 다른 키가 공존해도 병합 순서가 HashMap 시드에 흔들리지 않게 사전순으로 정렬한다.
        user_entries.sort_unstable_by(|a, b| a.0.cmp(b.0));

        let mut entries: Vec<(&str, &str)> =
            Vec::with_capacity(Self::DEFAULT_ENTRIES.len() + user_entries.len());
        entries.extend_from_slice(Self::DEFAULT_ENTRIES);
        for (term, spoken) in user_entries {
            entries.retain(|(existing, _)| !existing.eq_ignore_ascii_case(term));
            entries.push((term, spoken));
        }
        entries.sort_unstable_by(|a, b| b.0.len().cmp(&a.0.len()).then(a.0.cmp(b.0)));
        Self::apply_entries(text, &entries)
    }

    fn apply_entries(text: &str, entries: &[(&str, &str)]) -> String {
        let mut output = String::with_capacity(text.len());
        let mut index = 0;
        'scan: while index < text.len() {
            let at_boundary = !text[..index]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
            if at_boundary {
                for (term, spoken) in entries {
                    let end = index + term.len();
                    let matches = text
                        .get(index..end)
                        .is_some_and(|slice| slice.eq_ignore_ascii_case(term));
                    if matches
                        && !text[end..]
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric())
                    {
                        output.push_str(spoken);
                        index = end;
                        continue 'scan;
                    }
                }
            }
            let character = text[index..]
                .chars()
                .next()
                .expect("index is on a char boundary");
            output.push(character);
            index += character.len_utf8();
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lexicon(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(t, s)| (t.to_string(), s.to_string()))
            .collect()
    }

    #[test]
    fn replaces_whole_terms_next_to_korean_particles_ignoring_case() {
        let lexicon = lexicon(&[("MCP", "엠씨피"), ("cargo", "카고")]);
        assert_eq!(
            Pronunciation::apply("MCP를 고치고 Cargo test를 돌렸습니다.", &lexicon),
            "엠씨피를 고치고 카고 test를 돌렸습니다."
        );
    }

    #[test]
    fn leaves_terms_inside_longer_words() {
        let lexicon = lexicon(&[("PR", "피알")]);
        assert_eq!(
            Pronunciation::apply("PRint PR2 PR.", &lexicon),
            "PRint PR2 피알."
        );
    }

    #[test]
    fn longer_entries_win_over_their_prefixes() {
        let lexicon = lexicon(&[("GitHub", "깃허브"), ("GitHub Actions", "깃허브 액션")]);
        assert_eq!(
            Pronunciation::apply("GitHub Actions와 GitHub", &lexicon),
            "깃허브 액션와 깃허브"
        );
    }

    #[test]
    fn empty_lexicon_or_empty_term_keeps_text() {
        assert_eq!(
            Pronunciation::apply("그대로입니다.", &HashMap::new()),
            "그대로입니다."
        );
        assert_eq!(Pronunciation::apply("abc", &lexicon(&[("", "x")])), "abc");
    }

    #[test]
    fn defaults_cover_product_names_until_the_user_overrides_them() {
        assert_eq!(
            Pronunciation::apply("vox와 Codex, grok, MCP.", &HashMap::new()),
            "복스와 코덱스, 그록, 엠씨피."
        );
        assert_eq!(
            Pronunciation::apply("MCP를 바꿨습니다.", &lexicon(&[("MCP", "엠시피")])),
            "엠시피를 바꿨습니다."
        );
        assert_eq!(
            Pronunciation::apply("Codex", &lexicon(&[("MCP", "엠시피")])),
            "코덱스"
        );
        assert_eq!(
            Pronunciation::apply("MCP", &lexicon(&[("MCP", "MCP")])),
            "MCP",
            "같은 표기로 기본값을 끈다"
        );
        assert_eq!(
            Pronunciation::apply("API와 SQL을 확인했습니다.", &HashMap::new()),
            "에이피아이와 에스큐엘을 확인했습니다."
        );
        assert_eq!(
            Pronunciation::apply("API", &lexicon(&[("API", "API")])),
            "API",
            "사용자 사전으로 개별 약어 변환을 끌 수 있다"
        );
        assert_eq!(
            Pronunciation::apply("MCP와 mcp", &lexicon(&[("mcp", "커스텀")])),
            "커스텀와 커스텀",
            "대소문자가 다른 사용자 항목도 기본값을 덮어쓴다"
        );
    }

    #[test]
    fn case_colliding_user_keys_resolve_deterministically() {
        // 사전순 정렬상 "MCP" < "mcp"이므로 뒤에 병합되는 "mcp"가 항상 이긴다.
        for _ in 0..32 {
            let map = lexicon(&[("mcp", "소문자"), ("MCP", "대문자")]);
            assert_eq!(Pronunciation::apply("MCP와 mcp", &map), "소문자와 소문자");
            let reversed = lexicon(&[("MCP", "대문자"), ("mcp", "소문자")]);
            assert_eq!(
                Pronunciation::apply("MCP와 mcp", &reversed),
                "소문자와 소문자"
            );
        }
    }

    #[test]
    fn default_entries_are_presorted_by_descending_length_then_lexicographically() {
        for pair in Pronunciation::DEFAULT_ENTRIES.windows(2) {
            let ordering = pair[1]
                .0
                .len()
                .cmp(&pair[0].0.len())
                .then(pair[0].0.cmp(pair[1].0));
            assert!(
                ordering.is_le(),
                "DEFAULT_ENTRIES out of order: {:?} before {:?}",
                pair[0],
                pair[1]
            );
        }
    }
}
