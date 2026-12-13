//! One note's drop: the editor plus autosave. The window itself is in `app`.

use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use crate::{
    editor::{Click, Edit, NoteEditor},
    notes::{Folder, NoteFile, Saved},
    title::{NEW_NOTE, file_stem_for, title_of_path},
};

/// How long after the last change a note saves itself.
pub const SAVE_AFTER: Duration = Duration::from_secs(1);
pub const CONFLICT_NOTICE: &str = "Saved as a copy — this note was changed elsewhere.";
pub const CANT_SAVE_NOTICE: &str = "Can't save notes here.";
pub const CANT_RENAME_NOTICE: &str = "Couldn't rename this note.";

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
    /// The title as shown and typed (the file name once saved).
    pub title: String,
    /// Typing goes into the title, not the text.
    pub editing_title: bool,
}

impl NoteDrop {
    pub fn new_note(width: f32, scale: f32) -> NoteDrop {
        NoteDrop {
            path: None,
            editor: {
                let mut e = NoteEditor::new("", width, scale);
                e.show_caret = false; // the caret starts in the title
                e
            },
            loaded_mtime: None,
            dirty_since: None,
            notice: None,
            title: String::new(),
            editing_title: true,
        }
    }

    /// An empty note that will be saved as `path` (a file that doesn't
    /// exist yet, e.g. `safyre-notes ideas.md`).
    pub fn new_at(path: PathBuf, width: f32, scale: f32) -> NoteDrop {
        let mut n = NoteDrop::new_note(width, scale);
        n.title = title_of_path(&path);
        n.editing_title = false;
        n.editor.show_caret = true;
        n.path = Some(path);
        n
    }

    pub fn open(note: &NoteFile, width: f32, scale: f32) -> NoteDrop {
        NoteDrop {
            path: Some(note.path.clone()),
            editor: NoteEditor::new(&note.text, width, scale),
            loaded_mtime: Some(note.modified),
            dirty_since: None,
            notice: None,
            title: title_of_path(&note.path),
            editing_title: false,
        }
    }

    /// The drop's title ("New note" until one is typed).
    pub fn title(&self) -> String {
        match self.title.trim() {
            "" => NEW_NOTE.to_string(),
            t => t.to_string(),
        }
    }

    /// Puts the caret in the title.
    pub fn edit_title(&mut self) {
        self.editing_title = true;
        self.editor.show_caret = false;
    }

    /// Typing (or pasting) into the title: one line, no control characters.
    pub fn type_title(&mut self, t: &str) {
        let line = t.lines().next().unwrap_or("");
        self.title.extend(line.chars().filter(|c| !c.is_control()));
    }

    pub fn title_backspace(&mut self) {
        self.title.pop();
    }

    /// Leaves the title: a saved note's file is renamed to it (pins
    /// follow); an empty title goes back to the old one. True when the
    /// file moved.
    pub fn leave_title(&mut self, folder: &Folder, now: Instant) -> bool {
        if !std::mem::take(&mut self.editing_title) {
            return false;
        }
        self.editor.show_caret = true;
        let want = self.title.trim().to_string();
        let Some(path) = self.path.clone() else {
            // Not saved yet: the title names the file on its first save.
            self.title = want;
            if !self.title.is_empty() {
                self.touch(now);
            }
            return false;
        };
        if want.is_empty() || !path.exists() {
            self.title = title_of_path(&path);
            return false;
        }
        match folder.retitle(&path, &want) {
            Ok(new) => {
                self.title = title_of_path(&new);
                let moved = new != path;
                self.path = Some(new);
                moved
            }
            Err(_) => {
                self.title = title_of_path(&path);
                self.notice = Some(CANT_RENAME_NOTICE.into());
                false
            }
        }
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
        self.leave_title(folder, Instant::now());
        self.flush(folder);
        !self.is_dirty()
    }

    /// Saves now if there is anything to save. A new note with no words is
    /// never written. On failure the text stays here, still unsaved.
    pub fn flush(&mut self, folder: &Folder) -> Option<Saved> {
        self.dirty_since?;
        let text = self.editor.text();
        if self.path.is_none() && text.trim().is_empty() && self.title.trim().is_empty() {
            self.dirty_since = None;
            return None;
        }
        let path = match &self.path {
            Some(p) => p.clone(),
            None => folder.unique_path(&file_stem_for(&self.title()), None),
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
    use crate::notes::{Folder, read_note};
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
        assert_eq!(
            fs::read_to_string(f.root.join("New note.md")).unwrap(),
            "Plan"
        );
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
            fs::read_to_string(f.root.join("New note.md")).unwrap(),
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

    fn type_title(n: &mut NoteDrop, f: &Folder, t: &str) {
        n.edit_title();
        n.type_title(t);
        n.leave_title(f, Instant::now());
    }

    fn open_only(f: &Folder) -> NoteDrop {
        NoteDrop::open(&f.list().unwrap().remove(0), 400.0, 1.0)
    }

    #[test]
    fn new_note_starts_in_the_title() {
        let n = NoteDrop::new_note(400.0, 1.0);
        assert!(n.editing_title);
        assert_eq!(n.title(), "New note");
    }

    #[test]
    fn title_names_the_file_and_text_stays_separate() {
        let (_d, f) = setup();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        n.type_title("Shopping");
        n.leave_title(&f, Instant::now());
        type_text(&mut n, "# Heading\n- milk", Instant::now());
        n.flush(&f);
        let p = f.root.join("Shopping.md");
        assert_eq!(n.path.as_deref(), Some(p.as_path()));
        assert_eq!(fs::read_to_string(&p).unwrap(), "# Heading\n- milk");
        assert_eq!(n.title(), "Shopping");
    }

    #[test]
    fn untitled_note_is_new_note() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("New note.md"), "x").unwrap();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        n.leave_title(&f, Instant::now());
        type_text(&mut n, "Plan", Instant::now());
        n.flush(&f);
        assert_eq!(
            fs::read_to_string(f.root.join("New note 2.md")).unwrap(),
            "Plan"
        );
    }

    #[test]
    fn title_only_note_is_saved() {
        let (_d, f) = setup();
        let mut n = NoteDrop::new_note(400.0, 1.0);
        type_title(&mut n, &f, "Ideas");
        n.flush(&f);
        assert_eq!(fs::read_to_string(f.root.join("Ideas.md")).unwrap(), "");
    }

    #[test]
    fn renaming_an_open_note_moves_file_and_pin() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("list.md"), "# Heading\nx").unwrap();
        let mut pins = Pins::load(&f.root);
        pins.toggle("list.md");
        pins.save(&f.root).unwrap();
        let mut n = open_only(&f);
        assert_eq!(n.title(), "list");
        n.edit_title();
        n.title_backspace();
        n.title_backspace();
        n.title_backspace();
        n.title_backspace();
        n.type_title("Shopping");
        assert!(n.leave_title(&f, Instant::now()), "the file moved");
        assert!(!f.root.join("list.md").exists());
        assert_eq!(
            fs::read_to_string(f.root.join("Shopping.md")).unwrap(),
            "# Heading\nx",
            "the text isn't touched"
        );
        assert!(Pins::load(&f.root).is_pinned("Shopping.md"));
        // Later saves go to the new name.
        type_text(&mut n, "y", Instant::now());
        n.flush(&f);
        assert_eq!(
            fs::read_to_string(f.root.join("Shopping.md")).unwrap(),
            "# Heading\nxy"
        );
    }

    #[test]
    fn empty_title_goes_back() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("Plan.md"), "x").unwrap();
        let mut n = open_only(&f);
        n.edit_title();
        for _ in 0..4 {
            n.title_backspace();
        }
        n.type_title("   ");
        assert!(!n.leave_title(&f, Instant::now()));
        assert_eq!(n.title(), "Plan");
        assert!(f.root.join("Plan.md").exists());
    }

    #[test]
    fn taken_title_gets_a_number() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("Shopping.md"), "other").unwrap();
        thread::sleep(Duration::from_millis(20));
        fs::write(f.root.join("b.md"), "mine").unwrap();
        let mut n = NoteDrop::open(&read_note(&f.root.join("b.md")).unwrap(), 400.0, 1.0);
        n.edit_title();
        n.title_backspace();
        n.type_title("Shopping");
        n.leave_title(&f, Instant::now());
        assert_eq!(n.title(), "Shopping 2");
        assert_eq!(
            fs::read_to_string(f.root.join("Shopping.md")).unwrap(),
            "other"
        );
        assert_eq!(
            fs::read_to_string(f.root.join("Shopping 2.md")).unwrap(),
            "mine"
        );
    }

    #[test]
    fn failed_rename_keeps_old_title_and_says_so() {
        let (_d, f) = setup();
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join("Plan.md"), "x").unwrap();
        let mut n = open_only(&f);
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o500)).unwrap();
        type_title(&mut n, &f, " B");
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(n.title(), "Plan");
        assert_eq!(n.notice.as_deref(), Some(CANT_RENAME_NOTICE));
        assert_eq!(n.editor.text(), "x");
    }

    #[test]
    fn pasted_lines_use_first_line_only() {
        let mut n = NoteDrop::new_note(400.0, 1.0);
        n.type_title("Trip\nday one\tmore");
        assert_eq!(n.title, "Trip");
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
