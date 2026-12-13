//! A note's title (its file name) and the file name made from a typed title.

/// What a note is called until it is given a title.
pub const NEW_NOTE: &str = "New note";

/// A note's title: its file name without `.md`.
pub fn title_of_path(path: &std::path::Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| NEW_NOTE.to_string())
}

/// A file name (without `.md`) for a title: no path or shell-awkward
/// characters, no leading dots (hidden files), spaces collapsed, at most
/// 80 characters.
pub fn file_stem_for(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let stem: String = joined
        .trim_start_matches('.')
        .trim()
        .chars()
        .take(80)
        .collect();
    let stem = stem.trim_end().to_string();
    if stem.is_empty() {
        NEW_NOTE.to_string()
    } else {
        stem
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_the_file_name() {
        assert_eq!(
            title_of_path(std::path::Path::new("/n/Trip ideas.md")),
            "Trip ideas"
        );
    }

    #[test]
    fn file_stem_replaces_slashes() {
        assert_eq!(file_stem_for("a/b: c"), "a b c");
    }

    #[test]
    fn file_stem_drops_control_chars_and_is_bounded() {
        assert_eq!(file_stem_for("tab\there"), "tab here");
        assert_eq!(file_stem_for(&"x".repeat(200)).chars().count(), 80);
    }

    #[test]
    fn file_stem_of_nothing_is_new_note() {
        assert_eq!(file_stem_for(" / "), "New note");
        assert_eq!(file_stem_for("..."), "New note");
    }
}
