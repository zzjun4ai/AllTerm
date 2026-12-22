//! Web link detection and trimming for terminal output, inspired by `shell-rs`.
//! Strictly limits clickable links to `http://` and `https://`.

pub fn is_web_link(uri: &str) -> bool {
    let lower = uri.get(..8).unwrap_or(uri).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Strips trailing sentence punctuation and unbalanced closing brackets from a URL.
pub fn trim_url(text: &str) -> Option<&str> {
    let mut url = text;
    while let Some(last) = url.chars().last() {
        let unbalanced = |open: char, close: char| {
            last == close && url.matches(open).count() < url.matches(close).count()
        };
        if ".,;:!?'\"*`>".contains(last) || unbalanced('(', ')') || unbalanced('[', ']') {
            url = &url[..url.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    let (_, rest) = url.split_once("://")?;
    (!rest.is_empty()).then_some(url)
}

fn is_url_char(c: char) -> bool {
    c.is_ascii()
        && (c.is_ascii_alphanumeric()
            || "-._~:/?#[]@!$&'()*+,;=%".contains(c))
}

/// Finds all `http://` and `https://` links in a single terminal display line.
/// Returns `(start_col_char, end_col_char_exclusive, trimmed_url)`.
pub fn find_line_links(line: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut search_from = 0_usize;
    let lower = line.to_ascii_lowercase();

    while search_from < lower.len() {
        let http_pos = lower[search_from..].find("http://").map(|i| search_from + i);
        let https_pos = lower[search_from..]
            .find("https://")
            .map(|i| search_from + i);
        let start_byte = match (http_pos, https_pos) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };

        let mut end_byte = start_byte;
        for ch in line[start_byte..].chars() {
            if is_url_char(ch) {
                end_byte += ch.len_utf8();
            } else {
                break;
            }
        }

        let candidate = &line[start_byte..end_byte];
        if let Some(trimmed) = trim_url(candidate) {
            let start_col = line[..start_byte].chars().count();
            let char_len = trimmed.chars().count();
            out.push((start_col, start_col + char_len, trimmed.to_string()));
        }

        search_from = end_byte.max(start_byte + 1);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_and_https_are_web_links() {
        assert!(is_web_link("https://example.com"));
        assert!(is_web_link("HTTP://localhost:8080/api"));
        assert!(!is_web_link("file:///etc/passwd"));
        assert!(!is_web_link("javascript:alert(1)"));
        assert!(!is_web_link("mailto:a@b.com"));
    }

    #[test]
    fn trims_sentence_punctuation_and_unbalanced_brackets() {
        assert_eq!(trim_url("https://example.com."), Some("https://example.com"));
        assert_eq!(trim_url("https://a.b/c)."), Some("https://a.b/c"));
        assert_eq!(
            trim_url("https://en.wikipedia.org/wiki/Rust_(lang)"),
            Some("https://en.wikipedia.org/wiki/Rust_(lang)")
        );
        assert_eq!(trim_url("https://a.b/[1]"), Some("https://a.b/[1]"));
        assert_eq!(trim_url("https://."), None);
        assert_eq!(trim_url("http://"), None);
    }

    #[test]
    fn finds_multiple_links_with_char_columns() {
        let line = "访问 https://example.com/a?x=1，或 HTTP://127.0.0.1:3000)。忽略 file:///tmp";
        let links = find_line_links(line);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].2, "https://example.com/a?x=1");
        assert_eq!(links[0].0, 3);
        assert_eq!(links[1].2, "HTTP://127.0.0.1:3000");
    }
}
