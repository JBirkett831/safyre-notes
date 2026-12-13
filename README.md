# Safyre Notes

Safyre OS's notes app, in the drop style.

- Open it and your notes are there as small round drops, newest first.
  Pinned notes come first.
- Click **+** (or press Ctrl+N) to start a note, and just type. There is no
  Save button: a note saves itself a moment after you stop typing, and when
  you close it.
- A line starting with `#` is a heading, `- ` is a list, `- [ ] ` is a tick
  box you can click, and `**words**` are bold.
- Type anywhere on the start drop to search every note.
- Right-click a note for Pin to top, Rename and Delete. Deleted notes go to
  the Trash.

Notes are plain text files (Markdown) in `~/Documents/Notes`, so Files and
any other app can open them and your backups include them. Pins are kept in
one small hidden file there, `.safyre-notes.json`.

If a note was changed by another app while it was open, Safyre Notes doesn't
overwrite it: it saves your version as a copy and says so.

## Building

    cargo build --release

Run `safyre-notes`, `safyre-notes --new`, or `safyre-notes NOTE.md`.
`SAFYRE_NOTES_DIR=/some/folder` uses another notes folder (for trying it
out).

MIT licensed (see `LICENSE`); the icon is Safyre art, CC BY-SA 4.0.
