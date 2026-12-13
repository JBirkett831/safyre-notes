//! The start drop's layout: a search field, then a "+" bead and one bead
//! per note in rows. Logical px.

use crate::{
    act::Act,
    home::Home,
    scene::{Area, Item, Oval, Scene},
    text::{fit, width},
    title::title_of_path,
};

pub const SIZE: (f64, f64) = (640.0, 580.0);
pub const NO_NOTES: &str = "No notes yet";
pub const NO_MATCH: &str = "No note matches that.";
const FRAME: f32 = 0.96;
const DARK: f32 = 0.17;
const MID: f32 = 0.45;
const BEAD: f32 = 62.0;
const CELL_W: f32 = 118.0;
const CELL_H: f32 = 128.0;

fn text(items: &mut Vec<Item>, x: f32, y: f32, t: &str, size: f32, grey: f32) {
    items.push(Item::Text {
        x,
        y,
        text: t.to_string(),
        size,
        grey,
        alpha: 1.0,
    });
}

fn centred(items: &mut Vec<Item>, cx: f32, y: f32, t: &str, size: f32, grey: f32) {
    text(items, cx - width(t, size) / 2.0, y, t, size, grey);
}

/// The note's first few words.
fn snippet(note_text: &str) -> String {
    note_text
        .lines()
        .map(|l| {
            l.trim_start_matches(['#', '-', ' '])
                .trim_start_matches("[ ] ")
                .trim_start_matches("[x] ")
        })
        .flat_map(str::split_whitespace)
        .take(8)
        .collect::<Vec<_>>()
        .join(" ")
        .replace("**", "")
}

/// Builds the start drop for a `w`×`h` window, rows scrolled by `scroll`.
pub fn build(home: &Home, scroll: f32, w: f32, h: f32) -> Scene {
    let mut scene = Scene::default();
    let (cx, cy) = (w / 2.0, h / 2.0);
    let frame = Oval {
        cx,
        cy,
        rx: w / 2.0 * FRAME,
        ry: h / 2.0 * FRAME,
    };
    scene.frame = Some(frame);
    let ry = frame.ry;

    // The search field: typing anywhere goes here.
    let sy = cy - 0.74 * ry;
    let sw = (2.0 * frame.half_chord(sy - cy) * 0.7).min(300.0);
    scene.items.push(Item::Pill {
        x: cx,
        y: sy,
        w: sw,
        h: 32.0,
        tone: 0.0,
        glow: 0.0,
        focus: !home.query.is_empty(),
        alpha: 1.0,
    });
    if home.query.is_empty() {
        centred(&mut scene.items, cx, sy, "Search", 14.0, MID);
    } else {
        let q = fit(&home.query, 14.0, sw - 36.0);
        let qw = width(&q, 14.0);
        text(&mut scene.items, cx - qw / 2.0, sy, &q, 14.0, DARK);
        if home.renaming.is_none() {
            scene.items.push(Item::Bar {
                x: cx + qw / 2.0 + 2.0,
                y: sy,
                w: 1.5,
                h: 17.0,
                grey: DARK,
                alpha: 1.0,
            });
        }
    }

    // Rows of beads, the "+" bead first.
    let top = sy + 42.0;
    let usable = 1.56 * frame.rx;
    let cols = ((usable / CELL_W).floor() as usize).max(1);
    let left = cx - cols as f32 * CELL_W / 2.0 + CELL_W / 2.0;
    let shown = home.shown();
    let count = shown.len() + 1;
    let rows = count.div_ceil(cols);
    let bottom = cy + 0.80 * ry;
    scene.scroll_max = (rows as f32 * CELL_H - (bottom - top)).max(0.0);
    let clip = Oval {
        cx,
        cy,
        rx: frame.rx * 0.98,
        ry: frame.ry * 0.97,
    };
    scene.clip = Some(clip);
    scene.items.push(Item::Clip(Some(clip)));
    let place = |i: usize| {
        let (r, c) = (i / cols, i % cols);
        (
            left + c as f32 * CELL_W,
            top + BEAD / 2.0 + 8.0 + r as f32 * CELL_H - scroll,
        )
    };
    let mut menu_at = None;
    for i in 0..count {
        let (x, y) = place(i);
        if y + CELL_H < top - 20.0 || y - BEAD > bottom + 40.0 {
            continue;
        }
        let area = Area::Rect {
            x: x - CELL_W / 2.0 + 6.0,
            y: y - BEAD / 2.0 - 4.0,
            w: CELL_W - 12.0,
            h: CELL_H - 12.0,
        };
        if i == 0 {
            scene.items.push(Item::Drop {
                x,
                y,
                w: BEAD,
                h: BEAD,
                glow: 0.0,
                alpha: 1.0,
            });
            centred(&mut scene.items, x, y - 2.0, "+", 30.0, MID);
            centred(
                &mut scene.items,
                x,
                y + BEAD / 2.0 + 16.0,
                "New note",
                13.0,
                MID,
            );
            scene.targets.push((area, Act::NewNote, true));
            continue;
        }
        let note = shown[i - 1];
        let pinned = home.is_pinned(&note.path);
        scene.items.push(Item::Drop {
            x,
            y,
            w: BEAD,
            h: BEAD,
            glow: if pinned { 0.35 } else { 0.0 },
            alpha: 1.0,
        });
        if pinned {
            scene.items.push(Item::Bead {
                x: x + BEAD * 0.36,
                y: y - BEAD * 0.36,
                r: 5.0,
                alpha: 1.0,
            });
        }
        let renaming = home.renaming.as_ref().filter(|r| r.0 == note.path);
        if let Some((_, name)) = renaming {
            let ty = y + BEAD / 2.0 + 16.0;
            scene.items.push(Item::Pill {
                x,
                y: ty,
                w: CELL_W - 8.0,
                h: 24.0,
                tone: 0.0,
                glow: 0.0,
                focus: true,
                alpha: 1.0,
            });
            let t = fit(name, 13.0, CELL_W - 24.0);
            let tw = width(&t, 13.0);
            text(&mut scene.items, x - tw / 2.0, ty, &t, 13.0, DARK);
            scene.items.push(Item::Bar {
                x: x + tw / 2.0 + 2.0,
                y: ty,
                w: 1.5,
                h: 15.0,
                grey: DARK,
                alpha: 1.0,
            });
        } else {
            centred(
                &mut scene.items,
                x,
                y + BEAD / 2.0 + 16.0,
                &fit(&title_of_path(&note.path), 13.0, CELL_W - 10.0),
                13.0,
                DARK,
            );
        }
        let sn = fit(&snippet(&note.text), 11.0, CELL_W - 10.0);
        centred(&mut scene.items, x, y + BEAD / 2.0 + 34.0, &sn, 11.0, MID);
        scene
            .targets
            .push((area, Act::Open(note.path.clone()), true));
        if home.menu.as_ref() == Some(&note.path) {
            menu_at = Some((x, y, note.path.clone(), pinned));
        }
    }
    scene.items.push(Item::Clip(None));

    if shown.is_empty() {
        let msg = if home.query.is_empty() {
            NO_NOTES
        } else {
            NO_MATCH
        };
        centred(&mut scene.items, cx, cy + 0.2 * ry, msg, 14.0, MID);
    }

    // The bead menu sits on top of everything.
    if let Some((x, y, p, pinned)) = menu_at {
        let choices = [
            (
                if pinned { "Unpin" } else { "Pin to top" },
                Act::Pin(p.clone()),
            ),
            ("Rename", Act::Rename(p.clone())),
            ("Delete", Act::Delete(p)),
        ];
        for (k, (label, act)) in choices.into_iter().enumerate() {
            let py = y - 22.0 + k as f32 * 34.0;
            scene.items.push(Item::Pill {
                x,
                y: py,
                w: 112.0,
                h: 30.0,
                tone: 1.0,
                glow: 0.0,
                focus: false,
                alpha: 1.0,
            });
            centred(&mut scene.items, x, py, label, 13.0, 0.97);
            scene.targets.push((
                Area::Rect {
                    x: x - 56.0,
                    y: py - 15.0,
                    w: 112.0,
                    h: 30.0,
                },
                act,
                false,
            ));
        }
    }

    if let Some(n) = &home.notice {
        centred(&mut scene.items, cx, cy + 0.88 * ry, n, 13.0, MID);
    }
    scene
}

#[cfg(test)]
mod tests {
    #[test]
    fn snippet_starts_at_the_first_line() {
        assert_eq!(super::snippet("# Heading\n- [ ] milk"), "Heading milk");
    }

    use super::*;
    use crate::{act::Act, home::Home, notes::Folder, scene::hit};
    use std::fs;

    fn home(n: usize) -> (tempfile::TempDir, Home) {
        let d = tempfile::tempdir().unwrap();
        let f = Folder::new(d.path().join("Notes"));
        fs::create_dir_all(&f.root).unwrap();
        for i in 0..n {
            fs::write(
                f.root.join(format!("n{i}.md")),
                format!("Note {i}\nsome words here"),
            )
            .unwrap();
        }
        (d, Home::new(f))
    }

    fn acts(s: &Scene) -> Vec<Act> {
        s.targets.iter().map(|t| t.1.clone()).collect()
    }

    #[test]
    fn new_bead_then_one_bead_per_note() {
        let (_d, h) = home(3);
        let s = build(&h, 0.0, SIZE.0 as f32, SIZE.1 as f32);
        let a = acts(&s);
        assert_eq!(a[0], Act::NewNote);
        assert_eq!(a.iter().filter(|a| matches!(a, Act::Open(_))).count(), 3);
    }

    #[test]
    fn clicking_the_plus_bead_hits_new_note() {
        let (_d, h) = home(0);
        let s = build(&h, 0.0, SIZE.0 as f32, SIZE.1 as f32);
        let (x, y) = s.targets[0].0.centre();
        assert_eq!(hit(&s, x, y), Some(Act::NewNote));
    }

    #[test]
    fn empty_folder_says_no_notes_yet() {
        let (_d, h) = home(0);
        let s = build(&h, 0.0, SIZE.0 as f32, SIZE.1 as f32);
        assert!(
            s.items
                .iter()
                .any(|i| matches!(i, Item::Text { text, .. } if text == NO_NOTES))
        );
    }

    #[test]
    fn menu_shows_three_choices_on_top() {
        let (_d, mut h) = home(1);
        let p = h.folder.root.join("n0.md");
        h.act(Act::Menu(p.clone()));
        let s = build(&h, 0.0, SIZE.0 as f32, SIZE.1 as f32);
        let a = acts(&s);
        assert_eq!(
            &a[a.len() - 3..],
            [Act::Pin(p.clone()), Act::Rename(p.clone()), Act::Delete(p)]
        );
    }

    #[test]
    fn many_notes_scroll() {
        let (_d, h) = home(40);
        let s = build(&h, 0.0, SIZE.0 as f32, SIZE.1 as f32);
        assert!(s.scroll_max > 0.0);
    }
}
