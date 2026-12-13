//! Which notes are pinned to the top, kept in one small hidden file in the
//! notes folder so the notes themselves stay plain.

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::notes::NoteFile;

/// The pins file's name in the notes folder.
pub const PINS_FILE: &str = ".safyre-notes.json";

/// Pinned notes by file name, in the order they were pinned.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Pins {
    #[serde(default)]
    pub pinned: Vec<String>,
}

impl Pins {
    /// The saved pins; a missing or unreadable file means none.
    pub fn load(root: &Path) -> Pins {
        fs::read(root.join(PINS_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Writes the pins file atomically.
    pub fn save(&self, root: &Path) -> io::Result<()> {
        fs::create_dir_all(root)?;
        let tmp = root.join(format!("{PINS_FILE}.tmp"));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(&tmp, root.join(PINS_FILE))
    }

    pub fn is_pinned(&self, name: &str) -> bool {
        self.pinned.iter().any(|p| p == name)
    }

    pub fn toggle(&mut self, name: &str) {
        if self.is_pinned(name) {
            self.forget(name);
        } else {
            self.pinned.push(name.to_string());
        }
    }

    pub fn rename(&mut self, old: &str, new: &str) {
        for p in &mut self.pinned {
            if p == old {
                *p = new.to_string();
            }
        }
    }

    pub fn forget(&mut self, name: &str) {
        self.pinned.retain(|p| p != name);
    }
}

/// Pinned notes first (in pin order), then the rest newest first.
pub fn order(notes: &mut [NoteFile], pins: &Pins) {
    let rank = |n: &NoteFile| {
        pins.pinned
            .iter()
            .position(|p| *p == n.name())
            .unwrap_or(usize::MAX)
    };
    notes.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.modified.cmp(&a.modified))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::NoteFile;
    use std::{
        fs,
        path::PathBuf,
        time::{Duration, SystemTime},
    };

    fn note(name: &str, age_s: u64) -> NoteFile {
        NoteFile {
            path: PathBuf::from("/n").join(name),
            text: String::new(),
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - age_s),
            lossy: false,
        }
    }

    #[test]
    fn pins_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let mut p = Pins::default();
        p.toggle("a.md");
        p.toggle("b.md");
        p.save(d.path()).unwrap();
        assert_eq!(Pins::load(d.path()).pinned, ["a.md", "b.md"]);
        assert!(d.path().join(PINS_FILE).is_file());
    }

    #[test]
    fn toggle_twice_unpins() {
        let mut p = Pins::default();
        p.toggle("a.md");
        p.toggle("a.md");
        assert!(p.pinned.is_empty());
        assert!(!p.is_pinned("a.md"));
    }

    #[test]
    fn missing_or_garbled_pins_file_is_empty() {
        let d = tempfile::tempdir().unwrap();
        assert!(Pins::load(d.path()).pinned.is_empty());
        fs::write(d.path().join(PINS_FILE), "{not json").unwrap();
        assert!(Pins::load(d.path()).pinned.is_empty());
    }

    #[test]
    fn pinned_first_then_newest() {
        let mut notes = [note("new.md", 1), note("pinned.md", 50), note("old.md", 99)];
        let mut p = Pins::default();
        p.toggle("pinned.md");
        order(&mut notes, &p);
        let names: Vec<_> = notes.iter().map(|n| n.name()).collect();
        assert_eq!(names, ["pinned.md", "new.md", "old.md"]);
    }

    #[test]
    fn rename_keeps_pin() {
        let mut p = Pins::default();
        p.toggle("a.md");
        p.rename("a.md", "b.md");
        assert!(p.is_pinned("b.md"));
        assert!(!p.is_pinned("a.md"));
    }

    #[test]
    fn forget_unpins() {
        let mut p = Pins::default();
        p.toggle("a.md");
        p.forget("a.md");
        assert!(p.pinned.is_empty());
    }
}
