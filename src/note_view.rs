//! The note drop's layout: its title at the top, the text in the middle,
//! a one-line notice under it. Logical px.

use crate::{
    note_drop::NoteDrop,
    scene::{Item, Oval, Scene},
    text::fit,
};

/// The window's oval inside the window (as Saf Store).
const FRAME: f32 = 0.96;
const DARK: f32 = 0.17;
const MID: f32 = 0.45;
pub const SIZE: (f64, f64) = (520.0, 640.0);

/// Where the note's text goes: (x, y, w, h).
pub fn text_rect(w: f32, h: f32) -> (f32, f32, f32, f32) {
    let (rx, ry) = (w / 2.0 * FRAME, h / 2.0 * FRAME);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let left = cx - 0.70 * rx;
    let top = cy - 0.66 * ry;
    (left, top, 1.40 * rx, 1.36 * ry)
}

/// The title's line, logical px from the top.
pub fn title_y(h: f32) -> f32 {
    h / 2.0 - 0.80 * (h / 2.0 * FRAME)
}

/// True for a point in the title's band, above the text.
pub fn in_title(w: f32, h: f32, y: f32) -> bool {
    y < text_rect(w, h).1
}

pub fn build(note: &NoteDrop, w: f32, h: f32) -> Scene {
    let mut scene = Scene::default();
    let (cx, cy) = (w / 2.0, h / 2.0);
    let frame = Oval {
        cx,
        cy,
        rx: w / 2.0 * FRAME,
        ry: h / 2.0 * FRAME,
    };
    scene.frame = Some(frame);
    // The title field: the file's name, typed into like a line of text.
    let ty = title_y(h);
    let (shown, grey) = match (note.editing_title, note.title.is_empty()) {
        (true, true) => ("Title".to_string(), MID),
        (true, false) => (note.title.clone(), DARK),
        (false, _) => (note.title(), DARK),
    };
    let title = fit(&shown, 17.0, 1.2 * frame.rx);
    let tw = crate::text::width(&title, 17.0);
    if note.editing_title {
        scene.items.push(Item::Pill {
            x: cx,
            y: ty,
            w: (tw + 36.0).max(140.0).min(1.3 * frame.rx),
            h: 30.0,
            tone: 0.0,
            glow: 0.0,
            focus: true,
            alpha: 1.0,
        });
    }
    scene.items.push(Item::Text {
        x: cx - tw / 2.0,
        y: ty,
        text: title,
        size: 17.0,
        grey,
        alpha: 0.9,
    });
    if note.editing_title {
        let bar_x = if note.title.is_empty() {
            cx - tw / 2.0 - 2.0
        } else {
            cx + tw / 2.0 + 2.0
        };
        scene.items.push(Item::Bar {
            x: bar_x,
            y: ty,
            w: 1.5,
            h: 19.0,
            grey: DARK,
            alpha: 1.0,
        });
    }
    // The text fades out at the drop's edge.
    scene.items.push(Item::Clip(Some(Oval {
        rx: frame.rx * 0.98,
        ry: frame.ry * 0.98,
        ..frame
    })));
    let (x, y, tw, th) = text_rect(w, h);
    scene.items.push(Item::Picture {
        x,
        y,
        w: tw,
        h: th,
        alpha: 1.0,
    });
    scene.items.push(Item::Clip(None));
    if let Some(n) = &note.notice {
        let n = fit(n, 13.0, 1.3 * frame.rx);
        let nw = crate::text::width(&n, 13.0);
        scene.items.push(Item::Text {
            x: cx - nw / 2.0,
            y: cy + 0.82 * frame.ry,
            text: n,
            size: 13.0,
            grey: MID,
            alpha: 1.0,
        });
    }
    scene
}
