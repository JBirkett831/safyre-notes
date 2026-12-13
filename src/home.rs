//! The start drop's state: the notes, the search, the bead menu and
//! renaming. Drawing is in `home_view`; windows are in `app`.

use std::path::{Path, PathBuf};

pub use crate::act::Act;
use crate::{
    notes::{Folder, NoteFile},
    pins::{self, Pins},
    search,
    title::title_of_path,
};

/// What the app must do after a step.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    None,
    /// Open a note drop (`None`: a new note).
    Open(Option<PathBuf>),
    /// A note's file moved: an open drop on `old` now shows `new`.
    Renamed {
        old: PathBuf,
        new: PathBuf,
    },
    /// A note went to the Trash: close its drop.
    Deleted(PathBuf),
}

pub struct Home {
    pub folder: Folder,
    notes: Vec<NoteFile>,
    pins: Pins,
    pub query: String,
    /// The note whose bead menu is open.
    pub menu: Option<PathBuf>,
    /// The note being renamed and the title typed so far.
    pub renaming: Option<(PathBuf, String)>,
    /// A one-line message ("Couldn't …").
    pub notice: Option<String>,
    /// The `gio` used for the Trash (a stand-in in tests).
    pub gio: String,
}

impl Home {
    pub fn new(folder: Folder) -> Home {
        let mut h = Home {
            folder,
            notes: Vec::new(),
            pins: Pins::default(),
            query: String::new(),
            menu: None,
            renaming: None,
            notice: None,
            gio: "gio".into(),
        };
        h.refresh();
        h
    }

    /// Re-reads the folder and the pins.
    pub fn refresh(&mut self) {
        self.notes = self.folder.list().unwrap_or_default();
        self.pins = Pins::load(&self.folder.root);
        pins::order(&mut self.notes, &self.pins);
    }

    /// The notes to show, in order, after the search.
    pub fn shown(&self) -> Vec<&NoteFile> {
        search::matches(&self.notes, &self.query)
            .into_iter()
            .map(|i| &self.notes[i])
            .collect()
    }

    pub fn is_pinned(&self, path: &Path) -> bool {
        self.pins.is_pinned(&file_name(path))
    }

    pub fn set_query(&mut self, q: &str) {
        self.query = q.to_string();
        self.menu = None;
    }

    /// Typing: into the rename field if renaming, else the search.
    pub fn type_text(&mut self, t: &str) {
        match &mut self.renaming {
            Some((_, name)) => name.push_str(t),
            None => {
                let q = format!("{}{t}", self.query);
                self.set_query(&q);
            }
        }
    }

    pub fn backspace(&mut self) {
        match &mut self.renaming {
            Some((_, name)) => {
                name.pop();
            }
            None => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(&q);
            }
        }
    }

    pub fn set_rename_text(&mut self, t: &str) {
        if let Some((_, name)) = &mut self.renaming {
            *name = t.to_string();
        }
    }

    pub fn act(&mut self, act: Act) -> Cmd {
        self.notice = None;
        match act {
            Act::NewNote => {
                self.menu = None;
                Cmd::Open(None)
            }
            Act::Open(p) => {
                self.menu = None;
                Cmd::Open(Some(p))
            }
            Act::Menu(p) => {
                self.renaming = None;
                self.menu = Some(p);
                Cmd::None
            }
            Act::Pin(p) => {
                self.menu = None;
                self.pins.toggle(&file_name(&p));
                if self.pins.save(&self.folder.root).is_err() {
                    self.notice = Some("Couldn't pin that note.".into());
                }
                pins::order(&mut self.notes, &self.pins);
                Cmd::None
            }
            Act::Rename(p) => {
                self.menu = None;
                let title = title_of_path(&p);
                self.renaming = Some((p, title));
                Cmd::None
            }
            Act::Delete(p) => {
                self.menu = None;
                match self.folder.trash_with(&p, &self.gio) {
                    Ok(()) => {
                        self.pins.forget(&file_name(&p));
                        let _ = self.pins.save(&self.folder.root);
                        self.refresh();
                        Cmd::Deleted(p)
                    }
                    Err(_) => {
                        self.notice = Some("Couldn't move that note to the Trash.".into());
                        Cmd::None
                    }
                }
            }
            Act::Dismiss => {
                if self.menu.take().is_none() && self.renaming.take().is_none() {
                    self.query.clear();
                }
                Cmd::None
            }
        }
    }

    /// Enter in the rename field: the note's file takes the new title
    /// (its text is left alone). An empty title cancels.
    pub fn commit_rename(&mut self) -> Cmd {
        let Some((path, title)) = self.renaming.take() else {
            return Cmd::None;
        };
        let title = title.trim().to_string();
        if title.is_empty() || title == title_of_path(&path) {
            return Cmd::None;
        }
        let result = self.folder.retitle(&path, &title);
        self.refresh();
        match result {
            Ok(new) => Cmd::Renamed { old: path, new },
            Err(_) => {
                self.notice = Some("Couldn't rename that note.".into());
                Cmd::None
            }
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{notes::Folder, pins::Pins};
    use std::{fs, os::unix::fs::PermissionsExt, thread, time::Duration};

    fn setup(notes: &[(&str, &str)]) -> (tempfile::TempDir, Home) {
        let d = tempfile::tempdir().unwrap();
        let f = Folder::new(d.path().join("Notes"));
        fs::create_dir_all(&f.root).unwrap();
        for (name, text) in notes {
            fs::write(f.root.join(name), text).unwrap();
            thread::sleep(Duration::from_millis(15));
        }
        let mut h = Home::new(f);
        // A stand-in for `gio trash`: moves the file into ./trashed.
        let gio = d.path().join("gio");
        let trash = d.path().join("trashed");
        fs::create_dir_all(&trash).unwrap();
        fs::write(
            &gio,
            format!(
                "#!/bin/sh\n[ \"$1\" = trash ] && mv \"$2\" {}/\n",
                trash.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&gio, fs::Permissions::from_mode(0o755)).unwrap();
        h.gio = gio.display().to_string();
        (d, h)
    }

    fn titles(h: &Home) -> Vec<String> {
        h.shown()
            .iter()
            .map(|n| crate::title::title_of_path(&n.path))
            .collect()
    }

    #[test]
    fn lists_newest_first() {
        let (_d, h) = setup(&[("Alpha.md", "# First\nx"), ("Beta.md", "y")]);
        assert_eq!(titles(&h), ["Beta", "Alpha"], "titles are file names");
    }

    #[test]
    fn new_note_bead_opens_empty_drop() {
        let (_d, mut h) = setup(&[]);
        assert_eq!(h.act(Act::NewNote), Cmd::Open(None));
    }

    #[test]
    fn open_bead_opens_that_note() {
        let (_d, mut h) = setup(&[("a.md", "Alpha")]);
        let p = h.shown()[0].path.clone();
        assert_eq!(h.act(Act::Open(p.clone())), Cmd::Open(Some(p)));
    }

    #[test]
    fn search_filters_beads() {
        let (_d, mut h) = setup(&[
            ("Groceries.md", "milk"),
            ("Trip.md", "Shop at the market"),
            ("Weekly shopping.md", "list"),
        ]);
        h.type_text("sho");
        assert_eq!(titles(&h), ["Weekly shopping", "Trip"]);
        h.type_text("");
        h.set_query("milk");
        assert_eq!(titles(&h), ["Groceries"]);
        h.set_query("");
        assert_eq!(h.shown().len(), 3);
    }

    #[test]
    fn pin_moves_to_top_and_is_saved() {
        let (_d, mut h) = setup(&[("Alpha.md", "x"), ("Beta.md", "y")]);
        let a = h.folder.root.join("Alpha.md");
        h.act(Act::Menu(a.clone()));
        assert_eq!(h.menu.as_deref(), Some(a.as_path()));
        h.act(Act::Pin(a.clone()));
        assert!(h.menu.is_none());
        assert_eq!(titles(&h), ["Alpha", "Beta"]);
        assert!(Pins::load(&h.folder.root).is_pinned("Alpha.md"));
        h.act(Act::Pin(a));
        assert_eq!(titles(&h), ["Beta", "Alpha"]);
    }

    #[test]
    fn rename_changes_the_file_name_and_pin_not_the_text() {
        let (_d, mut h) = setup(&[("Old.md", "# Old\nbody")]);
        let old = h.folder.root.join("Old.md");
        h.act(Act::Pin(old.clone()));
        h.act(Act::Rename(old.clone()));
        assert_eq!(h.renaming.as_ref().map(|r| r.1.as_str()), Some("Old"));
        h.set_rename_text("New name");
        let cmd = h.commit_rename();
        let new = h.folder.root.join("New name.md");
        assert_eq!(
            cmd,
            Cmd::Renamed {
                old: old.clone(),
                new: new.clone()
            }
        );
        assert!(!old.exists());
        assert_eq!(fs::read_to_string(&new).unwrap(), "# Old\nbody");
        assert!(Pins::load(&h.folder.root).is_pinned("New name.md"));
        assert!(h.renaming.is_none());
    }

    #[test]
    fn renaming_a_non_utf8_note_keeps_its_bytes() {
        let (_d, mut h) = setup(&[("Old.md", "Old\ncaf\u{e9}")]);
        let old = h.folder.root.join("Old.md");
        fs::write(&old, b"Old\ncaf\xe9 au lait").unwrap();
        h.act(Act::Rename(old.clone()));
        h.set_rename_text("New");
        let cmd = h.commit_rename();
        let new = h.folder.root.join("New.md");
        assert_eq!(
            cmd,
            Cmd::Renamed {
                old,
                new: new.clone()
            }
        );
        assert_eq!(fs::read(&new).unwrap(), b"Old\ncaf\xe9 au lait");
    }

    #[test]
    fn rename_to_empty_is_cancelled() {
        let (_d, mut h) = setup(&[("A.md", "A")]);
        let a = h.folder.root.join("A.md");
        h.act(Act::Rename(a.clone()));
        h.set_rename_text("   ");
        assert_eq!(h.commit_rename(), Cmd::None);
        assert!(a.exists());
    }

    #[test]
    fn delete_moves_to_trash_and_forgets_pin() {
        let (d, mut h) = setup(&[("a.md", "Alpha"), ("b.md", "Beta")]);
        let a = h.folder.root.join("a.md");
        h.act(Act::Pin(a.clone()));
        assert_eq!(h.act(Act::Delete(a.clone())), Cmd::Deleted(a.clone()));
        assert!(!a.exists());
        assert!(d.path().join("trashed/a.md").exists());
        assert_eq!(titles(&h), ["b"]);
        assert!(!Pins::load(&h.folder.root).is_pinned("a.md"));
    }

    #[test]
    fn dismiss_closes_menu_then_search() {
        let (_d, mut h) = setup(&[("a.md", "Alpha")]);
        h.set_query("al");
        h.act(Act::Menu(h.folder.root.join("a.md")));
        h.act(Act::Dismiss);
        assert!(h.menu.is_none());
        assert_eq!(h.query, "al");
        h.act(Act::Dismiss);
        assert_eq!(h.query, "");
    }

    #[test]
    fn unreadable_folder_shows_nothing_and_does_not_panic() {
        let (_d, mut h) = setup(&[("a.md", "A")]);
        fs::set_permissions(&h.folder.root, fs::Permissions::from_mode(0o000)).unwrap();
        h.refresh();
        fs::set_permissions(&h.folder.root, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(h.shown().is_empty());
    }
}
