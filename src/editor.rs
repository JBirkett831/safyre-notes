//! The note editor: cosmic-text does the typing, caret, selection and
//! wrapping; every line is styled from `markup` after each change.

pub use cosmic_text::Motion;
use cosmic_text::{
    Action, Attrs, AttrsList, Buffer, Color, Cursor, Edit as _, Editor, Family, FontSystem,
    LineEnding, Metrics, Selection, Shaping, SwashCache, Weight, fontdb,
};

use crate::markup::{self, LineKind, Style};

/// Inter, the Safyre font, in the weights the notes use.
const FONTS: [&str; 3] = [
    "/usr/share/fonts/rsms-inter-fonts/Inter-Regular.ttf",
    "/usr/share/fonts/rsms-inter-fonts/Inter-SemiBold.ttf",
    "/usr/share/fonts/rsms-inter-fonts/Inter-Bold.ttf",
];

/// Body text size and line height, logical px.
pub const BODY: f32 = 16.0;
const LINE: f32 = 1.45;
const INK: Color = Color::rgba(0x2b, 0x2b, 0x2b, 0xff);
// cosmic-text drops a span colour's alpha on glyph pixels, so faint and
// hidden text are tagged with marker colours and given their alpha in `fill`.
const FAINT: Color = Color::rgba(0x2b, 0x2b, 0x2c, 0xff);
const FAINT_ALPHA: f32 = 0.35;
const HIDDEN: Color = Color::rgba(0x2b, 0x2b, 0x2d, 0xff);

/// One editing step.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Typed or pasted text.
    Insert(String),
    Enter,
    Backspace,
    Delete,
    Move {
        motion: Motion,
        select: bool,
    },
    SelectAll,
    Undo,
    Redo,
}

/// What a click did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    Caret,
    ToggledTask,
}

/// An RGBA picture (straight alpha) of the note, in physical px.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A tick box's place on screen (physical px).
struct TickBox {
    line: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    done: bool,
}

pub struct NoteEditor {
    fonts: FontSystem,
    cache: SwashCache,
    editor: Editor<'static>,
    scale: f32,
    /// Text and caret before each change, newest last.
    undo: Vec<(String, Cursor)>,
    redo: Vec<(String, Cursor)>,
    /// The last change was typing inside a word: the next letter joins it.
    in_word: bool,
    /// Draw the caret (off while typing in the title).
    pub show_caret: bool,
}

/// How many steps Undo can go back.
const UNDO_STEPS: usize = 500;

impl NoteEditor {
    /// An editor holding `text`, wrapping at `width` logical px.
    pub fn new(text: &str, width: f32, scale: f32) -> NoteEditor {
        let mut db = fontdb::Database::new();
        for f in FONTS {
            let _ = db.load_font_file(f);
        }
        if db.is_empty() {
            db.load_system_fonts();
        }
        let mut fonts = FontSystem::new_with_locale_and_db("en-US".into(), db);
        let metrics = Metrics::new(BODY * scale, BODY * LINE * scale);
        let mut buffer = Buffer::new(&mut fonts, metrics);
        let text = text.replace("\r\n", "\n");
        buffer.set_text(&text, &base(), Shaping::Advanced, None);
        buffer.set_size(Some(width * scale), None);
        let mut e = NoteEditor {
            fonts,
            cache: SwashCache::new(),
            editor: Editor::new(buffer),
            scale,
            undo: Vec::new(),
            redo: Vec::new(),
            in_word: false,
            show_caret: true,
        };
        e.restyle();
        e
    }

    /// The note's text, lines joined with `\n`.
    pub fn text(&self) -> String {
        self.editor.with_buffer(|b| {
            b.lines
                .iter()
                .map(|l| l.text())
                .collect::<Vec<_>>()
                .join("\n")
        })
    }

    /// Applies one editing step; true when the text changed.
    pub fn edit(&mut self, edit: Edit) -> bool {
        match edit {
            Edit::Undo => return self.step_back(true),
            Edit::Redo => return self.step_back(false),
            _ => {}
        }
        let before = self.text();
        let caret = self.editor.cursor();
        // A letter typed right after another joins its undo step; a space
        // ends the word.
        let typed = match &edit {
            Edit::Insert(t) if t.chars().count() == 1 => t.chars().next(),
            _ => None,
        };
        match edit {
            Edit::Undo | Edit::Redo => unreachable!(),
            Edit::Insert(s) => {
                self.editor.delete_selection();
                self.editor.insert_string(&s.replace("\r\n", "\n"), None);
            }
            Edit::Enter => self.enter(),
            Edit::Backspace => self.act(Action::Backspace),
            Edit::Delete => self.act(Action::Delete),
            Edit::Move { motion, select } => {
                if select {
                    if self.editor.selection() == Selection::None {
                        self.editor
                            .set_selection(Selection::Normal(self.editor.cursor()));
                    }
                } else {
                    self.editor.set_selection(Selection::None);
                }
                self.act(Action::Motion(motion));
            }
            Edit::SelectAll => {
                self.editor
                    .set_selection(Selection::Normal(Cursor::new(0, 0)));
                let end = self.editor.with_buffer(|b| {
                    let last = b.lines.len().saturating_sub(1);
                    Cursor::new(last, b.lines.get(last).map_or(0, |l| l.text().len()))
                });
                self.editor.set_cursor(end);
            }
        }
        let changed = self.text() != before;
        if changed {
            if !(typed.is_some() && self.in_word) {
                self.remember(before, caret);
            }
            self.restyle();
        }
        self.in_word = changed && typed.is_some_and(|c| !c.is_whitespace());
        changed
    }

    /// Keeps `text` (as it was before a change) for Undo.
    fn remember(&mut self, text: String, caret: Cursor) {
        self.undo.push((text, caret));
        if self.undo.len() > UNDO_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Undo (`back`) or Redo; true when the text changed.
    fn step_back(&mut self, back: bool) -> bool {
        let now = (self.text(), self.editor.cursor());
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some((text, caret)) = from.pop() else {
            return false;
        };
        to.push(now);
        self.editor
            .with_buffer_mut(|b| b.set_text(&text, &base(), Shaping::Advanced, None));
        self.restyle();
        let caret = self.editor.with_buffer(|b| {
            let line = caret.line.min(b.lines.len().saturating_sub(1));
            let len = b.lines.get(line).map_or(0, |l| l.text().len());
            Cursor::new(line, caret.index.min(len))
        });
        self.editor.set_selection(Selection::None);
        self.editor.set_cursor(caret);
        self.in_word = false;
        true
    }

    /// The selected text.
    pub fn copy(&self) -> Option<String> {
        self.editor.copy_selection().filter(|s| !s.is_empty())
    }

    /// Removes and returns the selected text.
    pub fn cut(&mut self) -> Option<String> {
        let s = self.copy()?;
        let (before, caret) = (self.text(), self.editor.cursor());
        self.remember(before, caret);
        self.in_word = false;
        self.editor.delete_selection();
        self.restyle();
        Some(s)
    }

    /// A click at logical (x, y) from the text's top left. A click on a
    /// tick box flips it; anywhere else places the caret (`extend`: shift).
    pub fn click(&mut self, x: f32, y: f32, extend: bool) -> Click {
        if let Some(line) = self.checkbox_at(x, y) {
            let text = self
                .editor
                .with_buffer(|b| b.lines[line].text().to_string());
            if let Some(new) = markup::toggle_task(&text) {
                let (before, caret) = (self.text(), self.editor.cursor());
                self.remember(before, caret);
                self.in_word = false;
                self.set_line(line, &new);
                return Click::ToggledTask;
            }
        }
        let (px, py) = ((x * self.scale) as i32, (y * self.scale) as i32);
        if extend {
            if self.editor.selection() == Selection::None {
                self.editor
                    .set_selection(Selection::Normal(self.editor.cursor()));
            }
            self.act(Action::Drag { x: px, y: py });
        } else {
            self.act(Action::Click { x: px, y: py });
        }
        Click::Caret
    }

    /// Dragging with the button down selects.
    pub fn drag(&mut self, x: f32, y: f32) {
        self.act(Action::Drag {
            x: (x * self.scale) as i32,
            y: (y * self.scale) as i32,
        });
    }

    pub fn double_click(&mut self, x: f32, y: f32) {
        self.act(Action::DoubleClick {
            x: (x * self.scale) as i32,
            y: (y * self.scale) as i32,
        });
    }

    /// Scrolls by `lines` (positive: down).
    pub fn scroll(&mut self, lines: f32) {
        self.act(Action::Scroll {
            pixels: lines * BODY * LINE * self.scale,
        });
    }

    /// Resizes the text area (logical px) and the scale.
    pub fn set_size(&mut self, width: f32, height: f32, scale: f32) {
        if scale != self.scale {
            self.scale = scale;
            let m = Metrics::new(BODY * scale, BODY * LINE * scale);
            self.editor.with_buffer_mut(|b| b.set_metrics(m));
            self.restyle();
        }
        self.editor
            .with_buffer_mut(|b| b.set_size(Some(width * scale), Some(height * scale)));
    }

    /// The centre (logical px) of line `line`'s tick box, if it has one
    /// and it is on screen.
    pub fn checkbox_centre(&mut self, line: usize) -> Option<(f32, f32)> {
        self.shape();
        let s = self.scale;
        self.tick_boxes()
            .into_iter()
            .find(|b| b.line == line)
            .map(|b| ((b.x + b.w / 2.0) / s, (b.y + b.h / 2.0) / s))
    }

    /// Draws the note into a `w`×`h` physical-px picture.
    pub fn draw(&mut self, w: u32, h: u32) -> Image {
        let mut img = Image {
            width: w,
            height: h,
            rgba: vec![0; (w * h * 4) as usize],
        };
        let fonts = &mut self.fonts;
        let caret = if self.show_caret { INK } else { HIDDEN };
        self.editor.draw(
            fonts,
            &mut self.cache,
            INK,
            caret,
            Color::rgba(0x6f, 0xa8, 0xdc, 0x55),
            INK,
            |x, y, cw, ch, c| fill(&mut img, x, y, cw as i32, ch as i32, c),
        );
        for b in self.tick_boxes() {
            let r = b.h.min(b.w).min(BODY * self.scale) * 0.42;
            ring(
                &mut img,
                b.x + b.w / 2.0,
                b.y + b.h / 2.0,
                r,
                1.4 * self.scale,
                b.done,
            );
        }
        img
    }

    fn act(&mut self, action: Action) {
        self.editor.action(&mut self.fonts, action);
    }

    fn shape(&mut self) {
        self.editor
            .with_buffer_mut(|b| b.shape_until_scroll(&mut self.fonts, false));
    }

    /// Enter: carries a list on, or ends it on an empty item.
    fn enter(&mut self) {
        self.editor.delete_selection();
        let c = self.editor.cursor();
        let line = self
            .editor
            .with_buffer(|b| b.lines[c.line].text().to_string());
        match markup::continue_line(&line) {
            Some(prefix) if c.index == line.len() && prefix.is_empty() => {
                self.set_line(c.line, "");
                self.editor.set_cursor(Cursor::new(c.line, 0));
            }
            Some(prefix) if c.index == line.len() => {
                self.act(Action::Enter);
                self.editor.insert_string(&prefix, None);
            }
            _ => self.act(Action::Enter),
        }
    }

    fn set_line(&mut self, line: usize, text: &str) {
        self.editor.with_buffer_mut(|b| {
            let attrs = AttrsList::new(&base());
            b.lines[line].set_text(text, LineEnding::default(), attrs);
        });
        let c = self.editor.cursor();
        if c.line == line && c.index > text.len() {
            self.editor.set_cursor(Cursor::new(line, text.len()));
        }
        self.restyle();
    }

    /// Re-applies the Markdown styling to every line.
    fn restyle(&mut self) {
        let s = self.scale;
        self.editor.with_buffer_mut(|b| {
            for l in b.lines.iter_mut() {
                let text = l.text().to_string();
                let (_, spans) = markup::line(&text);
                let mut list = AttrsList::new(&base());
                for sp in spans {
                    list.add_span(sp.range, &style_attrs(sp.style, s));
                }
                let ending = l.ending();
                l.set_text(&text, ending, list);
            }
        });
    }

    /// Every visible tick box, physical px.
    fn tick_boxes(&self) -> Vec<TickBox> {
        self.editor.with_buffer(|b| {
            let mut out = Vec::new();
            for run in b.layout_runs() {
                let LineKind::Task { done } = markup::line(run.text).0 else {
                    continue;
                };
                let prefix = 6.min(run.text.len());
                let glyphs: Vec<_> = run.glyphs.iter().filter(|g| g.start < prefix).collect();
                if glyphs.first().is_none_or(|g| g.start != 0) {
                    continue; // a wrapped continuation of the line
                }
                let x0 = glyphs.iter().map(|g| g.x).fold(f32::MAX, f32::min);
                let x1 = glyphs.iter().map(|g| g.x + g.w).fold(0.0, f32::max);
                out.push(TickBox {
                    line: run.line_i,
                    x: x0,
                    y: run.line_top,
                    w: x1 - x0,
                    h: run.line_height,
                    done,
                });
            }
            out
        })
    }

    fn checkbox_at(&mut self, x: f32, y: f32) -> Option<usize> {
        self.shape();
        let (px, py) = (x * self.scale, y * self.scale);
        self.tick_boxes()
            .into_iter()
            .find(|b| px >= b.x && px <= b.x + b.w && py >= b.y && py <= b.y + b.h)
            .map(|b| b.line)
    }
}

fn base() -> Attrs<'static> {
    Attrs::new().family(Family::Name("Inter")).color(INK)
}

fn style_attrs(style: Style, scale: f32) -> Attrs<'static> {
    let a = base();
    match style {
        Style::Mark => a.color(FAINT),
        Style::Bold => a.weight(Weight::BOLD),
        Style::Heading(level) => {
            let size = match level {
                1 => 26.0,
                2 => 21.0,
                _ => 18.0,
            } * scale;
            a.weight(Weight::SEMIBOLD)
                .metrics(Metrics::new(size, size * 1.3))
        }
        Style::Checkbox { .. } => a.color(HIDDEN),
    }
}

/// Blends a rectangle of colour `c` over the picture (straight alpha).
fn fill(img: &mut Image, x: i32, y: i32, w: i32, h: i32, c: Color) {
    let rgb = (c.r(), c.g(), c.b());
    let mut a = c.a() as f32 / 255.0;
    if rgb == (HIDDEN.r(), HIDDEN.g(), HIDDEN.b()) {
        return;
    }
    if rgb == (FAINT.r(), FAINT.g(), FAINT.b()) {
        a *= FAINT_ALPHA;
    }
    let (r, g, b) = (rgb.0 as f32, rgb.1 as f32, rgb.2 as f32);
    if a <= 0.0 {
        return;
    }
    for yy in y.max(0)..(y + h).min(img.height as i32) {
        for xx in x.max(0)..(x + w).min(img.width as i32) {
            blend(img, xx as u32, yy as u32, [r, g, b], a);
        }
    }
}

fn blend(img: &mut Image, x: u32, y: u32, rgb: [f32; 3], a: f32) {
    let i = ((y * img.width + x) * 4) as usize;
    let p = &mut img.rgba[i..i + 4];
    let da = p[3] as f32 / 255.0;
    let oa = a + da * (1.0 - a);
    if oa <= 0.0 {
        return;
    }
    for k in 0..3 {
        p[k] = ((rgb[k] * a + p[k] as f32 * da * (1.0 - a)) / oa).round() as u8;
    }
    p[3] = (oa * 255.0).round() as u8;
}

/// A round tick box: a ring, filled when done.
fn ring(img: &mut Image, cx: f32, cy: f32, r: f32, stroke: f32, done: bool) {
    let (x0, x1) = ((cx - r - 2.0).floor() as i32, (cx + r + 2.0).ceil() as i32);
    let (y0, y1) = ((cy - r - 2.0).floor() as i32, (cy + r + 2.0).ceil() as i32);
    for y in y0.max(0)..y1.min(img.height as i32) {
        for x in x0.max(0)..x1.min(img.width as i32) {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let cover = if done {
                (r - d + 0.5).clamp(0.0, 1.0)
            } else {
                ((stroke / 2.0 - (d - (r - stroke / 2.0)).abs()) + 0.5).clamp(0.0, 1.0)
            };
            if cover > 0.0 {
                blend(
                    img,
                    x as u32,
                    y as u32,
                    [0x2b as f32; 3],
                    cover * if done { 0.75 } else { 0.55 },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(text: &str) -> NoteEditor {
        NoteEditor::new(text, 400.0, 1.0)
    }

    #[test]
    fn text_roundtrips() {
        assert_eq!(ed("# Plan\n- one\n\nend").text(), "# Plan\n- one\n\nend");
    }

    #[test]
    fn crlf_is_read_as_lf() {
        assert_eq!(ed("a\r\nb").text(), "a\nb");
    }

    #[test]
    fn typing_inserts_and_reports_change() {
        let mut e = ed("");
        assert!(e.edit(Edit::Insert("Hi".into())));
        assert_eq!(e.text(), "Hi");
        assert!(!e.edit(Edit::Move {
            motion: Motion::Left,
            select: false
        }));
    }

    #[test]
    fn enter_continues_list() {
        let mut e = ed("- milk");
        e.edit(Edit::Move {
            motion: Motion::BufferEnd,
            select: false,
        });
        e.edit(Edit::Enter);
        e.edit(Edit::Insert("eggs".into()));
        assert_eq!(e.text(), "- milk\n- eggs");
    }

    #[test]
    fn enter_continues_tasks_unticked() {
        let mut e = ed("- [x] milk");
        e.edit(Edit::Move {
            motion: Motion::BufferEnd,
            select: false,
        });
        e.edit(Edit::Enter);
        assert_eq!(e.text(), "- [x] milk\n- [ ] ");
    }

    #[test]
    fn enter_on_empty_item_ends_list() {
        let mut e = ed("- milk\n- ");
        e.edit(Edit::Move {
            motion: Motion::BufferEnd,
            select: false,
        });
        e.edit(Edit::Enter);
        assert_eq!(e.text(), "- milk\n");
    }

    #[test]
    fn enter_mid_line_just_splits() {
        let mut e = ed("- milk");
        e.edit(Edit::Move {
            motion: Motion::BufferStart,
            select: false,
        });
        e.edit(Edit::Move {
            motion: Motion::Right,
            select: false,
        });
        e.edit(Edit::Enter);
        assert_eq!(e.text(), "-\n milk");
    }

    #[test]
    fn undo_brings_back_a_replaced_note() {
        let mut e = ed("Long note\nwith lines");
        e.edit(Edit::SelectAll);
        e.edit(Edit::Insert("x".into()));
        assert_eq!(e.text(), "x");
        assert!(e.edit(Edit::Undo));
        assert_eq!(e.text(), "Long note\nwith lines");
        assert!(e.edit(Edit::Redo));
        assert_eq!(e.text(), "x");
    }

    #[test]
    fn typing_a_word_undoes_as_one_step() {
        let mut e = ed("");
        for c in ["h", "i", " ", "y", "o"] {
            e.edit(Edit::Insert(c.into()));
        }
        e.edit(Edit::Undo);
        assert_eq!(e.text(), "hi ");
        e.edit(Edit::Undo);
        assert_eq!(e.text(), "");
        assert!(!e.edit(Edit::Undo), "nothing left to undo");
    }

    #[test]
    fn undo_covers_cut_and_tick_boxes() {
        let mut e = ed("- [ ] a\nbc");
        let (x, y) = e.checkbox_centre(0).unwrap();
        e.click(x, y, false);
        assert_eq!(e.text(), "- [x] a\nbc");
        e.edit(Edit::Undo);
        assert_eq!(e.text(), "- [ ] a\nbc");
        e.edit(Edit::SelectAll);
        e.cut();
        e.edit(Edit::Undo);
        assert_eq!(e.text(), "- [ ] a\nbc");
    }

    #[test]
    fn select_all_and_cut() {
        let mut e = ed("abc");
        e.edit(Edit::SelectAll);
        assert_eq!(e.cut().as_deref(), Some("abc"));
        assert_eq!(e.text(), "");
    }

    #[test]
    fn click_tick_box_toggles() {
        let mut e = ed("- [ ] call mum\nplain");
        let (x, y) = e.checkbox_centre(0).expect("a tick box on line 0");
        assert_eq!(e.click(x, y, false), Click::ToggledTask);
        assert_eq!(e.text(), "- [x] call mum\nplain");
        assert_eq!(e.click(x, y, false), Click::ToggledTask);
        assert_eq!(e.text(), "- [ ] call mum\nplain");
    }

    #[test]
    fn click_on_text_moves_caret() {
        let mut e = ed("- [ ] call mum\nplain");
        let (_, y) = e.checkbox_centre(0).unwrap();
        assert_eq!(e.click(200.0, y + 40.0, false), Click::Caret);
        assert_eq!(e.text(), "- [ ] call mum\nplain");
    }

    /// Max alpha in the picture's rows `y0..y1`.
    fn max_alpha(img: &Image, y0: u32, y1: u32) -> u8 {
        (y0..y1)
            .flat_map(|y| (0..img.width).map(move |x| (x, y)))
            .map(|(x, y)| img.rgba[((y * img.width + x) * 4 + 3) as usize])
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn marks_are_drawn_faint() {
        let mut e = ed("- \nX");
        e.edit(Edit::Move {
            motion: Motion::BufferEnd,
            select: false,
        });
        let img = e.draw(300, 46);
        let a = max_alpha(&img, 0, 20);
        assert!(a > 0 && a < 110, "the '-' mark is faint, got alpha {a}");
    }

    #[test]
    fn tick_box_text_is_hidden_behind_the_circle() {
        let mut e = ed("- [ ] \nX");
        e.edit(Edit::Move {
            motion: Motion::BufferEnd,
            select: false,
        });
        let img = e.draw(300, 46);
        // Only the ring (alpha <= 0.55) is drawn on line 0, not dark glyphs.
        let a = max_alpha(&img, 0, 20);
        assert!(a > 0 && a <= 150, "got alpha {a}");
    }

    #[test]
    fn draw_makes_an_image_of_the_asked_size() {
        let mut e = ed("# Hello\n- [x] done\n**bold**");
        let img = e.draw(300, 200);
        assert_eq!((img.width, img.height), (300, 200));
        assert_eq!(img.rgba.len(), 300 * 200 * 4);
        assert!(img.rgba.chunks(4).any(|p| p[3] > 0), "something drawn");
    }
}
