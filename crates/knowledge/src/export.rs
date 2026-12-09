//! Notes as plain `.md` files.

use omnia_store::NoteRow;

use crate::UNTITLED;

/// Longest file or folder name produced, in characters (before `-2`, `.md`).
const MAX_NAME_CHARS: usize = 80;

/// The file's text: the title as a heading, then the note's Markdown.
pub fn export_text(note: &NoteRow) -> String {
    let body = note.body.trim_end();
    if body.is_empty() { format!("# {}\n", note.title) } else { format!("# {}\n\n{body}\n", note.title) }
}

/// A Windows-safe file name (without extension) for a note title.
pub fn file_stem(title: &str) -> String {
    safe_name(title)
}

/// A Windows-safe folder name for a notes folder.
pub fn folder_dir_name(name: &str) -> String {
    safe_name(name)
}

/// Drops characters Windows does not allow in names, trailing dots and
/// spaces, and avoids reserved device names such as `CON` or `LPT1`.
fn safe_name(raw: &str) -> String {
    let cleaned: String =
        raw.chars()
            .map(|c| {
                if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
    let mut name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    name = name.chars().take(MAX_NAME_CHARS).collect();
    let name = name.trim_end_matches(['.', ' ']).trim_start().to_owned();
    if name.is_empty() {
        return UNTITLED.to_owned();
    }
    let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit());
    if reserved { format!("{name}_") } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_on_windows() {
        assert_eq!(file_stem("Plans: 2027/Q1?"), "Plans 2027 Q1");
        assert_eq!(file_stem("  ...  "), UNTITLED);
        assert_eq!(file_stem("trailing dots..."), "trailing dots");
        assert_eq!(file_stem("con"), "con_");
        assert_eq!(file_stem("LPT1.txt"), "LPT1.txt_");
        assert_eq!(file_stem("Console"), "Console");
        assert_eq!(file_stem(&"x".repeat(300)).chars().count(), 80);
        assert_eq!(file_stem("Caffè e cornetto"), "Caffè e cornetto");
    }

    #[test]
    fn the_title_becomes_the_heading() {
        let note = NoteRow {
            id: "n".into(),
            folder_id: None,
            title: "Groceries".into(),
            body: "- milk\n- eggs\n\n".into(),
            revision: 1,
            created_at_ms: 0,
            updated_at_ms: 0,
            trashed_at_ms: None,
        };
        assert_eq!(export_text(&note), "# Groceries\n\n- milk\n- eggs\n");
        assert_eq!(export_text(&NoteRow { body: String::new(), ..note }), "# Groceries\n");
    }
}
