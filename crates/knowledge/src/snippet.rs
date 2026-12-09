//! A short plain-text piece of a note for search results. The index keeps
//! no text (it is contentless), so the snippet is cut from the note itself.

/// Characters kept before the first match.
const BEFORE: usize = 50;
/// Total characters in a snippet.
const LENGTH: usize = 180;

/// Plain text around the first word of `query` found in `markdown`, or the
/// start of the note when no word is found as typed (for example when the
/// match was in the title or only through folded accents).
pub fn snippet(markdown: &str, query: &str) -> String {
    let text = plain_text(markdown);
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let first = query
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().chars().collect::<Vec<_>>())
        .filter(|w| !w.is_empty())
        .filter_map(|w| lower.windows(w.len()).position(|win| win == w.as_slice()))
        .min();
    let start = first.map_or(0, |at| at.saturating_sub(BEFORE));
    // Start on a word boundary unless that would skip the match.
    let start = if start == 0 {
        0
    } else {
        chars[start..]
            .iter()
            .position(|c| c.is_whitespace())
            .map_or(start, |p| (start + p + 1).min(first.unwrap_or(start)))
    };
    let end = (start + LENGTH).min(chars.len());
    let mut out: String = chars[start..end].iter().collect();
    if start > 0 {
        out.insert(0, '…');
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

/// Markdown reduced to its words: block markers and emphasis marks are
/// dropped and lines are joined with spaces.
fn plain_text(markdown: &str) -> String {
    let mut words = Vec::new();
    for line in markdown.lines() {
        let mut line = line.trim_start();
        for prefix in ["- [ ] ", "- [x] ", "- [X] "] {
            line = line.strip_prefix(prefix).unwrap_or(line);
        }
        line = line.trim_start_matches('#').trim_start_matches('>').trim_start();
        if let Some(rest) = line.strip_prefix(['-', '*', '+']).filter(|r| r.starts_with(' ')) {
            line = rest;
        } else if let Some(dot) = line.find(". ").filter(|&i| i > 0 && line[..i].bytes().all(|b| b.is_ascii_digit())) {
            line = &line[dot + 2..];
        }
        if line.starts_with("```") {
            continue;
        }
        let cleaned = line.replace("**", "").replace("__", "").replace("~~", "").replace('`', "");
        words.extend(cleaned.split_whitespace().map(str::to_owned));
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_marks_are_dropped() {
        assert_eq!(
            plain_text("# Heading\n\n- one **bold**\n1. two `code`\n> quote\n```rust\nfn x() {}\n```"),
            "Heading one bold two code quote fn x() {}"
        );
    }

    #[test]
    fn the_snippet_shows_the_first_match() {
        let body = format!("{} needle in the text {}", "word ".repeat(40), "tail ".repeat(60));
        let s = snippet(&body, "NEEDLE");
        assert!(s.starts_with('…') && s.ends_with('…'), "{s}");
        assert!(s.contains("needle in the text"), "{s}");
        assert!(s.chars().count() <= LENGTH + 2);
    }

    #[test]
    fn without_a_visible_match_the_snippet_is_the_start() {
        assert_eq!(snippet("Short note.", "title-only"), "Short note.");
        assert_eq!(snippet("", "x"), "");
    }
}
