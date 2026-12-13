//! What a click on a drop does.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// Start a new note.
    NewNote,
    /// Open the note at this path.
    Open(PathBuf),
    /// Open the right-click menu for this note.
    Menu(PathBuf),
    Pin(PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
    /// Close the menu or the search.
    Dismiss,
}
