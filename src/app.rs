//! The event loop: every drop (the start drop and each open note) is a
//! window here, sharing one notes folder.

use std::{
    collections::HashMap,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, ModifiersState, NamedKey},
    platform::wayland::WindowAttributesExtWayland,
    window::{Window, WindowId},
};

use crate::{
    editor::{Edit, Motion},
    note_drop::NoteDrop,
    note_view,
    notes::{Folder, read_note},
    render::{Renderer, gpu::Gpu},
};

pub const APP_ID: &str = "safyre-notes";
const DOUBLE_CLICK_MS: u128 = 400;

/// What to open first.
#[derive(Debug, Clone, PartialEq)]
pub enum Start {
    /// The start drop (Task 5).
    Home,
    NewNote,
    Note(PathBuf),
}

struct NoteWin {
    gpu: Gpu,
    renderer: Renderer,
    note: NoteDrop,
    cursor: (f32, f32),
    pressed: bool,
    last_click: Option<Instant>,
}

pub struct App {
    folder: Folder,
    notes: HashMap<WindowId, NoteWin>,
    mods: ModifiersState,
    start: Option<Start>,
}

/// Runs Safyre Notes until its last drop closes.
pub fn run(start: Start) -> anyhow::Result<()> {
    let el = EventLoop::new()?;
    let mut app = App {
        folder: Folder::new(Folder::default_root()),
        notes: HashMap::new(),
        mods: ModifiersState::empty(),
        start: Some(start),
    };
    el.run_app(&mut app)?;
    Ok(())
}

/// The open note drop already showing `path`, if any.
pub fn find_open<'a>(
    open: impl IntoIterator<Item = (WindowId, Option<&'a Path>)>,
    path: &Path,
) -> Option<WindowId> {
    open.into_iter()
        .find(|(_, p)| *p == Some(path))
        .map(|(id, _)| id)
}

impl App {
    /// Opens a note drop (`None`: a new note), or brings forward the drop
    /// already showing that note.
    pub fn open(&mut self, path: Option<PathBuf>, el: &ActiveEventLoop) {
        if let Some(p) = &path
            && let Some(id) = find_open(
                self.notes
                    .iter()
                    .map(|(id, w)| (*id, w.note.path.as_deref())),
                p,
            )
        {
            self.notes[&id].gpu.window.focus_window();
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Safyre Notes")
            .with_name(APP_ID, APP_ID)
            .with_inner_size(LogicalSize::new(note_view::SIZE.0, note_view::SIZE.1));
        let (gpu, renderer) =
            match Gpu::create(el, attrs).and_then(|(g, gl)| Ok((g, Renderer::new(gl)?))) {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("safyre-notes: no window: {e:#}");
                    return;
                }
            };
        let scale = gpu.window.scale_factor() as f32;
        let (_, _, tw, _) =
            note_view::text_rect(note_view::SIZE.0 as f32, note_view::SIZE.1 as f32);
        let note = match path.as_deref().and_then(read_note) {
            Some(n) => NoteDrop::open(&n, tw, scale),
            None => NoteDrop::new_note(tw, scale),
        };
        gpu.window.set_title(&note.title());
        gpu.window.request_redraw();
        self.notes.insert(
            gpu.window.id(),
            NoteWin {
                gpu,
                renderer,
                note,
                cursor: (0.0, 0.0),
                pressed: false,
                last_click: None,
            },
        );
    }

    fn close(&mut self, id: WindowId, el: &ActiveEventLoop) {
        if let Some(mut w) = self.notes.remove(&id) {
            w.note.flush(&self.folder);
        }
        if self.notes.is_empty() {
            el.exit();
        }
    }

    fn draw(w: &mut NoteWin) {
        w.gpu.make_current();
        let scale = w.gpu.window.scale_factor() as f32;
        let size = w.gpu.window.inner_size();
        let (lw, lh) = (size.width as f32 / scale, size.height as f32 / scale);
        let (_, _, tw, th) = note_view::text_rect(lw, lh);
        w.note.editor.set_size(tw, th, scale);
        let img = w
            .note
            .editor
            .draw((tw * scale).round() as u32, (th * scale).round() as u32);
        w.renderer.set_scale(scale);
        w.renderer.set_picture(&img);
        let scene = note_view::build(&w.note, lw, lh);
        w.renderer
            .draw(&scene, lw, lh, (size.width, size.height), 1.0);
        w.gpu.present();
        w.gpu.window.set_title(&w.note.title());
    }

    fn note_key(&mut self, id: WindowId, event: &winit::event::KeyEvent, el: &ActiveEventLoop) {
        let ctrl = self.mods.control_key();
        let shift = self.mods.shift_key();
        let now = Instant::now();
        let Some(w) = self.notes.get_mut(&id) else {
            return;
        };
        let mv = |motion| Edit::Move {
            motion,
            select: shift,
        };
        let edit = match &event.logical_key {
            Key::Named(NamedKey::Escape) => return self.close(id, el),
            Key::Character(c) if ctrl => match c.as_str() {
                "w" | "q" => return self.close(id, el),
                "n" => return self.open(None, el),
                "a" => Some(Edit::SelectAll),
                "c" => {
                    if let Some(s) = w.note.editor.copy() {
                        copy_to_clipboard(&s);
                    }
                    None
                }
                "x" => {
                    if let Some(s) = w.note.cut(now) {
                        copy_to_clipboard(&s);
                    }
                    None
                }
                "v" => paste_from_clipboard().map(Edit::Insert),
                _ => None,
            },
            Key::Named(NamedKey::Enter) => Some(Edit::Enter),
            Key::Named(NamedKey::Backspace) => Some(Edit::Backspace),
            Key::Named(NamedKey::Delete) => Some(Edit::Delete),
            Key::Named(NamedKey::Tab) => Some(Edit::Insert("    ".into())),
            Key::Named(NamedKey::ArrowLeft) => {
                Some(mv(if ctrl { Motion::LeftWord } else { Motion::Left }))
            }
            Key::Named(NamedKey::ArrowRight) => Some(mv(if ctrl {
                Motion::RightWord
            } else {
                Motion::Right
            })),
            Key::Named(NamedKey::ArrowUp) => Some(mv(Motion::Up)),
            Key::Named(NamedKey::ArrowDown) => Some(mv(Motion::Down)),
            Key::Named(NamedKey::Home) => Some(mv(if ctrl {
                Motion::BufferStart
            } else {
                Motion::Home
            })),
            Key::Named(NamedKey::End) => {
                Some(mv(if ctrl { Motion::BufferEnd } else { Motion::End }))
            }
            Key::Named(NamedKey::PageUp) => Some(mv(Motion::PageUp)),
            Key::Named(NamedKey::PageDown) => Some(mv(Motion::PageDown)),
            _ if !self.mods.alt_key() && !self.mods.super_key() => event
                .text
                .as_ref()
                .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                .map(|t| Edit::Insert(t.to_string())),
            _ => None,
        };
        if let Some(e) = edit {
            w.note.edit(e, now);
        }
        w.gpu.window.request_redraw();
    }
}

fn copy_to_clipboard(s: &str) {
    if let Ok(mut c) = Command::new("wl-copy").stdin(Stdio::piped()).spawn() {
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(s.as_bytes());
        }
        let _ = c.wait();
    }
}

fn paste_from_clipboard() -> Option<String> {
    let out = Command::new("wl-paste")
        .args(["--no-newline", "--type", "text/plain;charset=utf-8"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        .filter(|s| !s.is_empty())
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        match self.start.take() {
            Some(Start::Note(p)) => self.open(Some(p), el),
            Some(Start::NewNote) | Some(Start::Home) => self.open(None, el),
            None => {}
        }
        if self.notes.is_empty() {
            el.exit();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let WindowEvent::KeyboardInput { event, .. } = &event {
            if event.state == ElementState::Pressed {
                self.note_key(id, event, el);
            }
            return;
        }
        if let WindowEvent::ModifiersChanged(m) = &event {
            self.mods = m.state();
            return;
        }
        if matches!(event, WindowEvent::CloseRequested) {
            return self.close(id, el);
        }
        let Some(w) = self.notes.get_mut(&id) else {
            return;
        };
        let scale = w.gpu.window.scale_factor() as f32;
        let size = w.gpu.window.inner_size();
        let (lw, lh) = (size.width as f32 / scale, size.height as f32 / scale);
        let (tx, ty, _, _) = note_view::text_rect(lw, lh);
        match event {
            WindowEvent::Resized(s) => {
                w.gpu.make_current();
                w.gpu.resize(s.width, s.height);
                w.gpu.window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => w.gpu.window.request_redraw(),
            WindowEvent::RedrawRequested => Self::draw(w),
            WindowEvent::Focused(false) => {
                w.note.flush(&self.folder);
                w.gpu.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                w.cursor = (position.x as f32 / scale, position.y as f32 / scale);
                if w.pressed {
                    w.note.editor.drag(w.cursor.0 - tx, w.cursor.1 - ty);
                    w.gpu.window.request_redraw();
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                w.pressed = state == ElementState::Pressed;
                if w.pressed {
                    let now = Instant::now();
                    let (x, y) = (w.cursor.0 - tx, w.cursor.1 - ty);
                    if w.last_click
                        .is_some_and(|t| now.duration_since(t).as_millis() < DOUBLE_CLICK_MS)
                    {
                        w.note.editor.double_click(x, y);
                        w.last_click = None;
                    } else {
                        w.note.click(x, y, self.mods.shift_key(), now);
                        w.last_click = Some(now);
                    }
                }
                w.gpu.window.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 3.0,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32 / scale) / 23.0,
                };
                w.note.editor.scroll(lines);
                w.gpu.window.request_redraw();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        for w in self.notes.values_mut() {
            if w.note.tick(now, &self.folder).is_some() {
                w.gpu.window.request_redraw();
            }
        }
        match self.notes.values().filter_map(|w| w.note.due()).min() {
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_open_matches_path() {
        let a = WindowId::dummy();
        let p = PathBuf::from("/n/A.md");
        assert_eq!(find_open([(a, Some(p.as_path()))], &p), Some(a));
        assert_eq!(find_open([(a, None)], &p), None);
    }
}
