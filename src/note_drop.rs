//! One note's drop: the editor plus autosave. The window itself is in `app`.

use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use crate::{
    editor::{Click, Edit, NoteEditor},
    notes::{Folder, NoteFile, Saved},
    title::{file_stem_for, title_of},
};

/// How long after the last change a note saves itself.
pub const SAVE_AFTER: Duration = Duration::from_secs(1);
pub const CONFLICT_NOTICE: &str = "Saved as a copy — this note was changed elsewhere.";
pub const CANT_SAVE_NOTICE: &str = "Can't save notes here.";

pub struct NoteDrop {
    /// The note's file; `None` until a new note is first saved.
    pub path: Option<PathBuf>,
    pub editor: NoteEditor,
    /// The file's time when read or last saved (conflict check).
    loaded_mtime: Option<SystemTime>,
    /// When the unsaved change happened (None: nothing to save).
    dirty_since: Option<Instant>,
    /// A one-line message shown in the drop.
    pub notice: Option<String>,
    /// A note started in this drop: its file is renamed to follow its title.
    follows_title: bool,
}

impl NoteDrop {
    pub fn new_note(width: f32, scale: f32) -> NoteDrop {
        NoteDrop {
            path: None,
            editor: NoteEditor::new("", width, scale),
            loaded_mtime: None,
            dirty_since: None,
            notice: None,
            follows_title: true,
        }
    }

    /// An empty note that will be saved as `path` (a file that doesn't
    /// exist yet, e.g. `safyre-notes ideas.md`).
    pub fn new_at(path: PathBuf, width: f32, scale: f32) -> NoteDrop {
        NoteDrop {
            path: Some(path),
            follows_title: false,
            ..NoteDrop::new_note(width, scale)
        }
    }

    pub fn open(note: &NoteFile, width: f32, scale: f32) -> NoteDrop {
        NoteDrop {
            path: Some(note.path.clone()),
            editor: NoteEditor::new(&note.text, width, scale),
            loaded_mtime: Some(note.modified),
            dirty_since: None,
            notice: None,
            follows_title: false,
        }
    }

    /// The drop's title.
    pub fn title(&self) -> String {
        title_of(&self.editor.text())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty_since.is_some()
    }

    /// One editing step; remembers that there is something to save.
    pub fn edit(&mut self, edit: Edit, now: Instant) -> bool {
        let changed = self.editor.edit(edit);
        if changed {
            self.touch(now);
        }
        changed
    }

    pub fn click(&mut self, x: f32, y: f32, extend: bool, now: Instant) -> Click {
        let c = self.editor.click(x, y, extend);
        if c == Click::ToggledTask {
            self.touch(now);
        }
        c
    }

    /// Text removed by Cut counts as a change.
    pub fn cut(&mut self, now: Instant) -> Option<String> {
        let s = self.editor.cut();
        if s.is_some() {
            self.touch(now);
        }
        s
    }

    fn touch(&mut self, now: Instant) {
        self.dirty_since = Some(now);
    }

    /// When the next autosave is due, if any.
    pub fn due(&self) -> Option<Instant> {
        self.dirty_since.map(|t| t + SAVE_AFTER)
    }

    /// Saves if the last change is at least `SAVE_AFTER` old.
    pub fn tick(&mut self, now: Instant, folder: &Folder) -> Option<Saved> {
        match self.due() {
            Some(due) if now >= due => self.flush(folder),
            _ => None,
        }
    }

    /// Saves now; true when nothing unsaved is left (the drop may close or
    /// its note may be renamed).
    pub fn save_before_leaving(&mut self, folder: &Folder) -> bool {
        self.flush(folder);
        !self.is_dirty()
    }

    /// Saves now if there is anything to save. A new note with no words is
    /// never written. On failure the text stays here, still unsaved.
    pub fn flush(&mut self, folder: &Folder) -> Option<Saved> {
        self.dirty_since?;
        let text = self.editor.text();
        if self.path.is_none() && text.trim().is_empty() {
            self.dirty_since = None;
            return None;
        }
        if self.follows_title
            && let Some(p) = &self.path
        {
            // Kept even if the save below fails: the file has moved.
            self.path = Some(folder.retitle(p, &title_of(&text)));
        }
        let path = match &self.path {
            Some(p) => p.clone(),
            None => folder.unique_path(&file_stem_for(&title_of(&text)), None),
        };
        match folder.save(&path, &text, self.loaded_mtime) {
            Ok(saved) => {
                match &saved {
                    Saved::Written(p, m) => {
                        self.path = Some(p.clone());
                        self.loaded_mtime = Some(*m);
                        self.notice = None;
                    }
                    Saved::Conflict { copy, mtime } => {
                        self.follows_title = false;
                        self.path = Some(copy.clone());
                        self.loaded_mtime = Some(*mtime);
                        self.notice = Some(CONFLICT_NOTICE.into());
                    }
                }
                self.dirty_since = None;
                Some(saved)
            }
            Err(_) => {
                self.notice = Some(CANT_SAVE_NOTICE.into());
                // Try again later, not on every turn of the event loop.
                self.dirty_since = Some(Instant::now());
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{Edit, Motion};
    use crate::notes::Folder;
    use crate::pins::Pins;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        thread,
        time::{Duration, Instant},
    };

    fn setup() -> (tempfile::TempDir, Folder) {
        let d = tempfile::tempdir().unwrap();
        let f = Folder::new(d.path().join("Notes"));
        (d, f)
    }

    fn type_text(n: &mut NoteDrop, s: &str, now: Instant) {
        n.edit(
            Edit::Move {
                motion: Motion::BufferEnd,
                select: false,
            },
            now,
        );
        n.edit(Edit::Insert(s.into()), now);
    }

    #[test]
    fn typing_marks_dirty_and_tick_saves_after_1s() {
        let (_d, f) = setup();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        let t0 = Instant::now();
        type_text(&mut n, "Plan", t0);
        assert!(n.tick(t0 + Duration::from_millis(500), &f).is_none());
        assert!(n.tick(t0 + SAVE_AFTER, &f).is_some());
        assert_eq!(fs::read_to_string(f.root.join("Plan.md")).unwrap(), "Plan");
        assert!(
            n.tick(t0 + SAVE_AFTER * 3, &f).is_none(),
            "nothing more to save"
        );
    }

    #[test]
    fn close_flushes_pending_save() {
        let (_d, f) = setup();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        type_text(&mut n, "Quick", Instant::now());
        assert!(n.flush(&f).is_some());
        assert_eq!(
            fs::read_to_string(f.root.join("Quick.md")).unwrap(),
            "Quick"
        );
    }

    #[test]
    fn empty_new_note_is_not_saved() {
        let (_d, f) = setup();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        assert!(n.flush(&f).is_none());
        type_text(&mut n, "  ", Instant::now());
        assert!(n.flush(&f).is_none());
        assert!(!f.root.exists());
    }

    #[test]
    fn first_save_names_file_from_title_then_keeps_it() {
        let (_d, f) = setup();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        type_text(&mut n, "# Trip / ideas\n- tent", Instant::now());
        n.flush(&f);
        let p = f.root.join("Trip ideas.md");
        assert_eq!(n.path.as_deref(), Some(p.as_path()));
        type_text(&mut n, "\n- stove", Instant::now());
        n.flush(&f);
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            "# Trip / ideas\n- tent\n- stove"
        );
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
    }

    #[test]
    fn a_new_notes_file_follows_its_title() {
        let (_d, f) = setup();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        type_text(&mut n, "Sh", Instant::now());
        n.flush(&f);
        type_text(&mut n, "opping\n- milk", Instant::now());
        n.flush(&f);
        let p = f.root.join("Shopping.md");
        assert_eq!(n.path.as_deref(), Some(p.as_path()));
        assert_eq!(fs::read_to_string(&p).unwrap(), "Shopping\n- milk");
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
    }

    #[test]
    fn retitling_keeps_the_pin_and_never_replaces_another_note() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("Shopping.md"), "other").unwrap();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        type_text(&mut n, "Sh", Instant::now());
        n.flush(&f);
        let mut pins = Pins::load(&f.root);
        pins.toggle("Sh.md");
        pins.save(&f.root).unwrap();
        type_text(&mut n, "opping", Instant::now());
        n.flush(&f);
        assert_eq!(
            fs::read_to_string(f.root.join("Shopping.md")).unwrap(),
            "other"
        );
        assert_eq!(
            fs::read_to_string(f.root.join("Shopping 2.md")).unwrap(),
            "Shopping"
        );
        assert!(!f.root.join("Sh.md").exists());
        assert!(Pins::load(&f.root).is_pinned("Shopping 2.md"));
    }

    #[test]
    fn an_opened_note_keeps_its_file_name() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("list.md"), "Old title").unwrap();
        let note = f.list().unwrap().remove(0);
        let mut n = NoteDrop::open(&note, 400.0, 1.0);
        type_text(&mut n, " and more", Instant::now());
        n.flush(&f);
        assert_eq!(
            fs::read_to_string(f.root.join("list.md")).unwrap(),
            "Old title and more"
        );
    }

    #[test]
    fn a_missing_file_opens_empty_and_saves_there() {
        let (d, f) = setup();
        let p = d.path().join("ideas.md");
        let mut n = NoteDrop::new_at(p.clone(), 400.0, 1.0);
        assert!(n.flush(&f).is_none(), "nothing typed, nothing written");
        assert!(!p.exists());
        type_text(&mut n, "Big idea", Instant::now());
        n.flush(&f);
        assert_eq!(fs::read_to_string(&p).unwrap(), "Big idea");
        assert!(!f.root.exists(), "not put in the notes folder");
    }

    #[test]
    fn opening_an_existing_note_and_saving() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("A.md"), "A\nx").unwrap();
        let note = f.list().unwrap().remove(0);
        let mut n = NoteDrop::open(&note, 400.0, 1.0);
        assert!(n.flush(&f).is_none(), "unchanged notes aren't rewritten");
        type_text(&mut n, "y", Instant::now());
        n.flush(&f);
        assert_eq!(fs::read_to_string(f.root.join("A.md")).unwrap(), "A\nxy");
    }

    #[test]
    fn conflict_sets_notice() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("A.md"), "A").unwrap();
        let note = f.list().unwrap().remove(0);
        let mut n = NoteDrop::open(&note, 400.0, 1.0);
        thread::sleep(Duration::from_millis(20));
        fs::write(f.root.join("A.md"), "A changed elsewhere").unwrap();
        type_text(&mut n, " mine", Instant::now());
        n.flush(&f);
        assert_eq!(n.notice.as_deref(), Some(CONFLICT_NOTICE));
        assert_eq!(
            fs::read_to_string(f.root.join("A.md")).unwrap(),
            "A changed elsewhere"
        );
        assert_eq!(
            fs::read_to_string(f.root.join("A (copy).md")).unwrap(),
            "A mine"
        );
        // Later saves go to the copy, not over the other app's file again.
        type_text(&mut n, "!", Instant::now());
        n.flush(&f);
        assert_eq!(
            fs::read_to_string(f.root.join("A (copy).md")).unwrap(),
            "A mine!"
        );
    }

    #[test]
    fn unwritable_folder_sets_notice_and_keeps_text() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o500)).unwrap();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        type_text(&mut n, "Keep me", Instant::now());
        let r = n.flush(&f);
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(r.is_none());
        assert_eq!(n.notice.as_deref(), Some(CANT_SAVE_NOTICE));
        assert_eq!(n.editor.text(), "Keep me");
        // Still dirty: the next save tries again and clears the notice.
        assert!(n.flush(&f).is_some());
        assert!(n.notice.is_none());
    }

    #[test]
    fn a_note_that_cannot_save_cannot_close() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o500)).unwrap();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        type_text(&mut n, "Keep me", Instant::now());
        let ok = n.save_before_leaving(&f);
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!ok, "unsaved text: the drop must stay open");
        assert!(
            n.save_before_leaving(&f),
            "saves once the folder is writable"
        );
    }

    #[test]
    fn failed_autosave_waits_before_trying_again() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o500)).unwrap();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        let t0 = Instant::now();
        type_text(&mut n, "x", t0);
        let t1 = t0 + SAVE_AFTER;
        assert!(n.tick(t1, &f).is_none());
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(n.due().unwrap() > t1, "no busy retry loop");
    }

    #[test]
    fn lossy_note_is_not_saved_until_edited() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("B.md"), b"caf\xe9").unwrap();
        let note = f.list().unwrap().remove(0);
        let mut n = NoteDrop::open(&note, 400.0, 1.0);
        assert!(n.flush(&f).is_none());
        assert_eq!(fs::read(f.root.join("B.md")).unwrap(), b"caf\xe9");
    }

    #[test]
    fn click_tick_box_toggles_and_saves() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("T.md"), "- [ ] bread").unwrap();
        let note = f.list().unwrap().remove(0);
        let mut n = NoteDrop::open(&note, 400.0, 1.0);
        let (x, y) = n.editor.checkbox_centre(0).unwrap();
        n.click(x, y, false, Instant::now());
        n.flush(&f);
        assert_eq!(
            fs::read_to_string(f.root.join("T.md")).unwrap(),
            "- [x] bread"
        );
    }
}
