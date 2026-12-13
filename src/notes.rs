//! The notes folder: listing notes, saving them safely, renaming and
//! trashing them. A note is one `*.md` file; nothing else is written here
//! except the pins file (see `pins`).

use std::{
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

use crate::{pins::Pins, title::file_stem_for};

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// One note file as read from disk.
#[derive(Debug, Clone)]
pub struct NoteFile {
    pub path: PathBuf,
    pub text: String,
    pub modified: SystemTime,
    /// The bytes weren't UTF-8: `text` is a lossy copy, so it must not be
    /// saved back unless the person edits it.
    pub lossy: bool,
}

impl NoteFile {
    /// The file name, e.g. `Shopping.md`.
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// How a save went.
#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    /// Written to the path (it may be new); its modification time now.
    Written(PathBuf, SystemTime),
    /// The file had changed on disk since it was loaded: it was left alone
    /// and the text went to a copy instead.
    Conflict { copy: PathBuf, mtime: SystemTime },
}

/// The notes folder.
#[derive(Debug, Clone)]
pub struct Folder {
    pub root: PathBuf,
}

impl Folder {
    pub fn new(root: PathBuf) -> Self {
        Folder { root }
    }

    /// `$SAFYRE_NOTES_DIR`, else the documents folder (`xdg-user-dir
    /// DOCUMENTS`, else `~/Documents`) + `Notes`.
    pub fn default_root() -> PathBuf {
        if let Some(d) = std::env::var_os("SAFYRE_NOTES_DIR").filter(|d| !d.is_empty()) {
            return PathBuf::from(d);
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| "/".into());
        let docs = Command::new("xdg-user-dir")
            .arg("DOCUMENTS")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| PathBuf::from(s.trim()))
            .filter(|p| p.is_absolute() && *p != home)
            .unwrap_or_else(|| home.join("Documents"));
        docs.join("Notes")
    }

    /// Every note, newest first. A missing folder has no notes.
    pub fn list(&self) -> io::Result<Vec<NoteFile>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut notes = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !name.ends_with(".md") {
                continue;
            }
            if let Some(n) = read_note(&path) {
                notes.push(n);
            }
        }
        notes.sort_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(notes)
    }

    /// `stem.md` in the folder, or `stem 2.md`, `stem 3.md`… if taken.
    /// `except` is the note's own file, which never counts as taken.
    pub fn unique_path(&self, stem: &str, except: Option<&Path>) -> PathBuf {
        unique_in(&self.root, stem, except)
    }

    /// Renames a note's file after a new title, in the folder it is in;
    /// returns the new path. Never replaces another file, even one made a
    /// moment ago.
    pub fn rename(&self, path: &Path, new_title: &str) -> io::Result<PathBuf> {
        let dir = path.parent().unwrap_or(&self.root);
        let new = unique_in(dir, &file_stem_for(new_title), Some(path));
        if new != path {
            // A hard link fails if the name is taken, where rename would
            // silently replace it. Drives without hard links fall back to
            // a plain check and rename.
            match fs::hard_link(path, &new) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists || new.exists() => {
                    return Err(e);
                }
                Err(_) => {
                    fs::rename(path, &new)?;
                    return Ok(new);
                }
            }
            if let Err(e) = fs::remove_file(path) {
                let _ = fs::remove_file(&new);
                return Err(e);
            }
        }
        Ok(new)
    }

    /// Renames a note after a new title and moves its pin along.
    pub fn retitle(&self, path: &Path, title: &str) -> io::Result<PathBuf> {
        let new = self.rename(path, title)?;
        if new != path && path.parent() == Some(self.root.as_path()) {
            let mut pins = Pins::load(&self.root);
            let (old, new_name) = (file_name(path), file_name(&new));
            if pins.is_pinned(&old) {
                pins.rename(&old, &new_name);
                let _ = pins.save(&self.root);
            }
        }
        Ok(new)
    }

    /// Writes `text` to `path` atomically (a temp file in the folder, then
    /// rename). `loaded_mtime` is the file's time when it was read (or last
    /// saved); if the file has changed since, it is left alone and the text
    /// goes to `<stem> (copy).md` instead.
    pub fn save(
        &self,
        path: &Path,
        text: &str,
        loaded_mtime: Option<SystemTime>,
    ) -> io::Result<Saved> {
        if path.parent() == Some(self.root.as_path()) {
            fs::create_dir_all(&self.root)?;
        }
        let on_disk = fs::metadata(path).and_then(|m| m.modified()).ok();
        let changed = match (loaded_mtime, on_disk) {
            (Some(loaded), Some(now)) => loaded != now,
            (None, Some(_)) => true, // a new note must not replace another file
            _ => false,
        };
        if changed {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let copy = self.unique_path(&format!("{stem} (copy)"), None);
            fs::create_dir_all(&self.root)?;
            let mtime = write_atomic(&copy, text)?;
            return Ok(Saved::Conflict { copy, mtime });
        }
        let mtime = write_atomic(path, text)?;
        Ok(Saved::Written(path.to_path_buf(), mtime))
    }

    /// Moves a note to the Trash (`gio trash`).
    pub fn trash(&self, path: &Path) -> io::Result<()> {
        self.trash_with(path, "gio")
    }

    pub fn trash_with(&self, path: &Path, gio: &str) -> io::Result<()> {
        let status = Command::new(gio).arg("trash").arg(path).status()?;
        if status.success() {
            Ok(())
        } else {
            Err(io::Error::other(format!("{gio} trash failed ({status})")))
        }
    }
}

/// `stem.md` in `dir`, or `stem 2.md`, `stem 3.md`… if taken. `except`
/// (the note's own file) never counts as taken.
fn unique_in(dir: &Path, stem: &str, except: Option<&Path>) -> PathBuf {
    (1..)
        .map(|i| {
            let name = if i == 1 {
                format!("{stem}.md")
            } else {
                format!("{stem} {i}.md")
            };
            dir.join(name)
        })
        .find(|p| Some(p.as_path()) == except || !p.exists())
        .expect("an unused name")
}

/// Reads one note file (None: missing, a folder, or unreadable).
pub fn read_note(path: &Path) -> Option<NoteFile> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let (text, lossy) = match String::from_utf8(bytes) {
        Ok(t) => (t, false),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
    };
    Some(NoteFile {
        path: path.to_path_buf(),
        text,
        modified: meta.modified().ok()?,
        lossy,
    })
}

/// Writes through a temp file beside the real file (following a symlink)
/// and renames it over it, keeping the file's permissions.
fn write_atomic(path: &Path, text: &str) -> io::Result<SystemTime> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".safyre-notes-{}-{n}.tmp", std::process::id()));
    let perms = fs::metadata(&target).ok().map(|m| m.permissions());
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        if let Some(p) = perms {
            fs::set_permissions(&tmp, p)?;
        }
        fs::rename(&tmp, &target)?;
        fs::metadata(&target)?.modified()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, thread, time::Duration};

    fn folder() -> (tempfile::TempDir, Folder) {
        let dir = tempfile::tempdir().unwrap();
        let f = Folder::new(dir.path().join("Notes"));
        (dir, f)
    }

    fn write(f: &Folder, name: &str, text: &[u8]) {
        fs::create_dir_all(&f.root).unwrap();
        fs::write(f.root.join(name), text).unwrap();
    }

    #[test]
    fn missing_folder_lists_nothing() {
        let (_d, f) = folder();
        assert!(f.list().unwrap().is_empty());
    }

    #[test]
    fn list_newest_first() {
        let (_d, f) = folder();
        write(&f, "old.md", b"Old");
        thread::sleep(Duration::from_millis(20));
        write(&f, "new.md", b"New");
        let names: Vec<_> = f.list().unwrap().iter().map(|n| n.name()).collect();
        assert_eq!(names, ["new.md", "old.md"]);
    }

    #[test]
    fn list_skips_hidden_and_dirs() {
        let (_d, f) = folder();
        write(&f, "a.md", b"A");
        write(&f, ".safyre-notes.json", b"{}");
        write(&f, ".hidden.md", b"H");
        write(&f, "picture.png", b"P");
        fs::create_dir_all(f.root.join("sub.md")).unwrap();
        let names: Vec<_> = f.list().unwrap().iter().map(|n| n.name()).collect();
        assert_eq!(names, ["a.md"]);
    }

    #[test]
    fn non_utf8_note_is_read_only_until_edited() {
        let (_d, f) = folder();
        write(&f, "bin.md", b"caf\xe9 au lait");
        let notes = f.list().unwrap();
        assert!(notes[0].lossy);
        assert!(notes[0].text.contains("caf"));
    }

    #[test]
    fn new_note_same_title_gets_unique_file() {
        let (_d, f) = folder();
        write(&f, "Shopping.md", b"Shopping");
        assert_eq!(
            f.unique_path("Shopping", None),
            f.root.join("Shopping 2.md")
        );
        write(&f, "Shopping 2.md", b"Shopping");
        assert_eq!(
            f.unique_path("Shopping", None),
            f.root.join("Shopping 3.md")
        );
        // A note keeps its own name.
        let own = f.root.join("Shopping.md");
        assert_eq!(f.unique_path("Shopping", Some(&own)), own);
    }

    #[test]
    fn save_is_atomic_and_creates_folder() {
        let (_d, f) = folder();
        let p = f.root.join("Plan.md");
        let saved = f.save(&p, "Plan\n- one", None).unwrap();
        let Saved::Written(path, mtime) = saved else {
            panic!("{saved:?}")
        };
        assert_eq!(path, p);
        assert_eq!(fs::read_to_string(&p).unwrap(), "Plan\n- one");
        assert_eq!(fs::metadata(&p).unwrap().modified().unwrap(), mtime);
        // No temp files left behind.
        let entries: Vec<_> = fs::read_dir(&f.root).unwrap().collect();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn save_with_matching_mtime_overwrites() {
        let (_d, f) = folder();
        let p = f.root.join("Plan.md");
        let Saved::Written(_, m) = f.save(&p, "one", None).unwrap() else {
            panic!()
        };
        let saved = f.save(&p, "two", Some(m)).unwrap();
        assert!(matches!(saved, Saved::Written(..)));
        assert_eq!(fs::read_to_string(&p).unwrap(), "two");
    }

    #[test]
    fn save_conflict_writes_copy() {
        let (_d, f) = folder();
        let p = f.root.join("Plan.md");
        let Saved::Written(_, m) = f.save(&p, "mine v1", None).unwrap() else {
            panic!()
        };
        thread::sleep(Duration::from_millis(20));
        fs::write(&p, "changed elsewhere").unwrap();
        let saved = f.save(&p, "mine v2", Some(m)).unwrap();
        let Saved::Conflict { copy, .. } = saved else {
            panic!("{saved:?}")
        };
        assert_eq!(copy, f.root.join("Plan (copy).md"));
        assert_eq!(fs::read_to_string(&p).unwrap(), "changed elsewhere");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "mine v2");
    }

    #[test]
    fn save_over_a_deleted_file_writes_it_again() {
        let (_d, f) = folder();
        let p = f.root.join("Plan.md");
        let Saved::Written(_, m) = f.save(&p, "v1", None).unwrap() else {
            panic!()
        };
        fs::remove_file(&p).unwrap();
        assert!(matches!(
            f.save(&p, "v2", Some(m)).unwrap(),
            Saved::Written(..)
        ));
        assert_eq!(fs::read_to_string(&p).unwrap(), "v2");
    }

    #[test]
    fn saving_a_note_kept_elsewhere_writes_beside_it() {
        let (d, f) = folder();
        let other = d.path().join("elsewhere");
        fs::create_dir_all(&other).unwrap();
        let p = other.join("x.md");
        fs::write(&p, "v1").unwrap();
        let m = fs::metadata(&p).unwrap().modified().unwrap();
        assert!(matches!(
            f.save(&p, "v2", Some(m)).unwrap(),
            Saved::Written(..)
        ));
        assert_eq!(fs::read_to_string(&p).unwrap(), "v2");
        assert!(!f.root.exists(), "the notes folder isn't made for it");
        assert_eq!(fs::read_dir(&other).unwrap().count(), 1, "no temp left");
    }

    #[test]
    fn save_keeps_the_files_permissions() {
        let (_d, f) = folder();
        write(&f, "p.md", b"v1");
        let p = f.root.join("p.md");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let m = fs::metadata(&p).unwrap().modified().unwrap();
        f.save(&p, "v2", Some(m)).unwrap();
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn save_writes_through_a_symlink() {
        let (d, f) = folder();
        let real = d.path().join("real.md");
        fs::write(&real, "v1").unwrap();
        fs::create_dir_all(&f.root).unwrap();
        let link = f.root.join("link.md");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let m = fs::metadata(&link).unwrap().modified().unwrap();
        f.save(&link, "v2", Some(m)).unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "v2");
    }

    #[test]
    fn save_into_unwritable_folder_errors() {
        let (_d, f) = folder();
        fs::create_dir_all(&f.root).unwrap();
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o500)).unwrap();
        let r = f.save(&f.root.join("x.md"), "x", None);
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(r.is_err());
    }

    #[test]
    fn rename_dedupes() {
        let (_d, f) = folder();
        write(&f, "A.md", b"A");
        write(&f, "B.md", b"B");
        let new = f.rename(&f.root.join("A.md"), "B").unwrap();
        assert_eq!(new, f.root.join("B 2.md"));
        assert_eq!(fs::read_to_string(&new).unwrap(), "A");
        assert!(!f.root.join("A.md").exists());
    }

    #[test]
    fn rename_to_own_name_keeps_file() {
        let (_d, f) = folder();
        write(&f, "A.md", b"A");
        assert_eq!(
            f.rename(&f.root.join("A.md"), "A").unwrap(),
            f.root.join("A.md")
        );
    }

    #[test]
    fn trash_without_gio_errors() {
        let (_d, f) = folder();
        write(&f, "A.md", b"A");
        let r = f.trash_with(&f.root.join("A.md"), "/nonexistent/gio");
        assert!(r.is_err());
        assert!(f.root.join("A.md").exists());
    }
}
