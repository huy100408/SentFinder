/// Parse `@handle` tokens (`[a-z0-9_-]+`, case-insensitive).
/// `@all` expands to every known agent. Deduped, order preserved.
/// Returned handles have no leading `@`. Known handles keep their original casing.
pub fn parse_mentions(text: &str, known: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen_lower: Vec<String> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' {
            let boundary_ok = i == 0 || !is_handle_char(chars[i - 1]);
            if boundary_ok {
                let mut j = i + 1;
                while j < chars.len() && is_handle_char(chars[j]) {
                    j += 1;
                }
                if j > i + 1 {
                    let raw: String = chars[i + 1..j].iter().collect();
                    if raw.eq_ignore_ascii_case("all") {
                        for k in known {
                            let handle = k.trim_start_matches('@').to_string();
                            let key = handle.to_ascii_lowercase();
                            if !seen_lower.contains(&key) {
                                seen_lower.push(key);
                                out.push(handle);
                            }
                        }
                    } else {
                        let key = raw.to_ascii_lowercase();
                        if !seen_lower.contains(&key) {
                            seen_lower.push(key.clone());
                            if let Some(k) = known
                                .iter()
                                .find(|k| k.trim_start_matches('@').eq_ignore_ascii_case(&raw))
                            {
                                out.push(k.trim_start_matches('@').to_string());
                            } else {
                                out.push(key);
                            }
                        }
                    }
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn is_handle_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_dedupes() {
        let known = vec!["hermes".into(), "codex".into()];
        assert_eq!(
            parse_mentions("hi @Hermes and @hermes @codex", &known),
            vec!["hermes", "codex"]
        );
    }

    #[test]
    fn all_expands() {
        let known = vec!["hermes".into(), "claude".into()];
        assert_eq!(
            parse_mentions("ping @all please", &known),
            vec!["hermes", "claude"]
        );
    }

    #[test]
    fn unknown_kept_lowercase() {
        let known: Vec<String> = vec![];
        assert_eq!(parse_mentions("hey @Bob_1", &known), vec!["bob_1"]);
    }
}
