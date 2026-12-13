//! Search as you type over every note's title and text.

use crate::{notes::NoteFile, title::title_of_path};

/// Indexes of the notes matching `query` (case-insensitive), best first:
/// titles with a word starting with the query, then other title matches,
/// then matches in the text. Ties keep the notes' order. An empty query
/// matches every note.
pub fn matches(notes: &[NoteFile], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..notes.len()).collect();
    }
    let mut hits: Vec<(u8, usize)> = notes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let title = title_of_path(&n.path).to_lowercase();
            let rank = if title
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| w.starts_with(&q))
            {
                0
            } else if title.contains(&q) {
                1
            } else if n.text.to_lowercase().contains(&q) {
                2
            } else {
                return None;
            };
            Some((rank, i))
        })
        .collect();
    hits.sort();
    hits.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::NoteFile;
    use std::{path::PathBuf, time::SystemTime};

    fn note(title: &str) -> NoteFile {
        titled(title, "")
    }

    fn titled(title: &str, text: &str) -> NoteFile {
        NoteFile {
            path: PathBuf::from(format!("/n/{title}.md")),
            text: text.into(),
            modified: SystemTime::UNIX_EPOCH,
            lossy: false,
        }
    }

    #[test]
    fn empty_query_returns_all() {
        let notes = [note("a"), note("b")];
        assert_eq!(matches(&notes, ""), [0, 1]);
        assert_eq!(matches(&notes, "   "), [0, 1]);
    }

    #[test]
    fn search_case_insensitive() {
        let notes = [titled("Groceries", "MILK"), note("Plan")];
        assert_eq!(matches(&notes, "milk"), [0]);
    }

    #[test]
    fn search_title_word_start_ranks_first() {
        let notes = [
            titled("Plan", "I went to the shop"),
            note("Weekly shopping"),
            note("Eshop list"),
        ];
        assert_eq!(matches(&notes, "sho"), [1, 2, 0]);
    }

    #[test]
    fn no_match_is_empty() {
        assert!(matches(&[note("a")], "zzz").is_empty());
    }
}
