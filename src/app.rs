//! The event loop: every drop (the start drop and each open note) is a
//! window here, sharing one notes folder.

use std::{
    collections::HashMap,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{OnceLock, mpsc},
    time::{Duration, Instant},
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

use winit::event_loop::EventLoopProxy;

use crate::{
    act::Act,
    editor::{Edit, Motion},
    home::{Cmd, Home},
    home_view,
    note_drop::NoteDrop,
    note_view,
    notes::{Folder, read_note},
    render::{Renderer, gpu::Gpu},
    scene::{Scene, hit},
    single::{self, Ask},
};

pub const APP_ID: &str = "safyre-notes";
const DOUBLE_CLICK_MS: u128 = 400;
/// Said on the start drop when an open note can't be saved before a rename.
const SAVE_FIRST: &str = "That note can't be saved right now, so it wasn't renamed.";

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

struct HomeWin {
    gpu: Gpu,
    renderer: Renderer,
    home: Home,
    scene: Scene,
    scroll: f32,
    cursor: (f32, f32),
}

pub struct App {
    folder: Folder,
    home: Option<HomeWin>,
    notes: HashMap<WindowId, NoteWin>,
    mods: ModifiersState,
    start: Option<Start>,
}

/// Runs Safyre Notes until its last drop closes. A second start hands its
/// request to the first and exits.
pub fn run(start: Start) -> anyhow::Result<()> {
    let ask = match &start {
        Start::Home => Ask::Show,
        Start::NewNote => Ask::New,
        Start::Note(p) => Ask::Open(p.clone()),
    };
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let claim = match &runtime {
        Some(r) => match single::claim(r)? {
            Some(c) => Some(c),
            None => {
                let sock = single::socket_path(r);
                if single::forward_patiently(&sock, &ask, std::time::Duration::from_secs(3)) {
                    return Ok(());
                }
                None
            }
        },
        None => None,
    };
    let el = EventLoop::<Ask>::with_user_event().build()?;
    // Logging out or shutting down: save every note before going.
    let quit = el.create_proxy();
    let mut signals = signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGHUP,
        signal_hook::consts::SIGINT,
    ])?;
    std::thread::spawn(move || {
        if signals.forever().next().is_some() {
            let _ = quit.send_event(Ask::Quit);
        }
    });
    if let Some(c) = claim {
        let proxy: EventLoopProxy<Ask> = el.create_proxy();
        single::listen(c, move |a| {
            let _ = proxy.send_event(a);
        });
    }
    let mut app = App {
        folder: Folder::new(Folder::default_root()),
        home: None,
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
        let file = path.as_deref().and_then(read_note);
        if let Some(p) = &path
            && file.is_none()
            && p.exists()
        {
            eprintln!("safyre-notes: can't open {}", p.display());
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
        let note = match (path, file) {
            (Some(_), Some(n)) => NoteDrop::open(&n, tw, scale),
            // Not there yet: an empty note that is saved there.
            (Some(p), None) => NoteDrop::new_at(p, tw, scale),
            (None, _) => NoteDrop::new_note(tw, scale),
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

    /// Shows the start drop (opening it if closed).
    pub fn show_home(&mut self, el: &ActiveEventLoop) {
        if let Some(h) = &mut self.home {
            h.home.refresh();
            h.gpu.window.focus_window();
            h.gpu.window.request_redraw();
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Safyre Notes")
            .with_name(APP_ID, APP_ID)
            .with_inner_size(LogicalSize::new(home_view::SIZE.0, home_view::SIZE.1));
        match Gpu::create(el, attrs).and_then(|(g, gl)| Ok((g, Renderer::new(gl)?))) {
            Ok((gpu, renderer)) => {
                gpu.window.request_redraw();
                let home = Home::new(self.folder.clone());
                self.home = Some(HomeWin {
                    gpu,
                    renderer,
                    home,
                    scene: Scene::default(),
                    scroll: 0.0,
                    cursor: (0.0, 0.0),
                });
            }
            Err(e) => eprintln!("safyre-notes: no window: {e:#}"),
        }
    }

    fn close(&mut self, id: WindowId, el: &ActiveEventLoop) {
        if let Some(w) = self.notes.get_mut(&id) {
            if !w.note.save_before_leaving(&self.folder) {
                // Couldn't save: keep the drop (and the text) open; it says why.
                w.gpu.window.request_redraw();
                return;
            }
            self.notes.remove(&id);
            self.refresh_home();
        }
        if self.home.as_ref().is_some_and(|h| h.gpu.window.id() == id) {
            self.home = None;
        }
        if self.notes.is_empty() && self.home.is_none() {
            el.exit();
        }
    }

    /// Ctrl+Q: closes every drop. A note that can't be saved stays open
    /// (it says why), so nothing typed is lost.
    fn quit(&mut self, el: &ActiveEventLoop) {
        let ids: Vec<WindowId> = self.notes.keys().copied().collect();
        for id in ids {
            self.close(id, el);
        }
        if let Some(id) = self.home.as_ref().map(|h| h.gpu.window.id()) {
            self.close(id, el);
        }
    }

    /// Saves every open note (the app is going away).
    fn save_all(&mut self) {
        for w in self.notes.values_mut() {
            w.note.leave_title(&self.folder, Instant::now());
            w.note.flush(&self.folder);
        }
    }

    fn refresh_home(&mut self) {
        if let Some(h) = &mut self.home {
            h.home.refresh();
            h.gpu.window.request_redraw();
        }
    }

    /// Carries out what the start drop asked for.
    fn run_cmd(&mut self, cmd: Cmd, el: &ActiveEventLoop) {
        match cmd {
            Cmd::None => {}
            Cmd::Open(p) => self.open(p, el),
            Cmd::Renamed { old, new } => {
                let id = find_open(
                    self.notes
                        .iter()
                        .map(|(id, w)| (*id, w.note.path.as_deref())),
                    &old,
                );
                if let (Some(id), Some(note)) = (id, read_note(&new))
                    && let Some(w) = self.notes.get_mut(&id)
                {
                    let (_, _, tw, _) =
                        note_view::text_rect(note_view::SIZE.0 as f32, note_view::SIZE.1 as f32);
                    w.note = NoteDrop::open(&note, tw, w.gpu.window.scale_factor() as f32);
                    w.gpu.window.request_redraw();
                }
            }
            Cmd::Deleted(p) => {
                // Gone to the Trash: close its drop without saving it back.
                if let Some(id) = find_open(
                    self.notes
                        .iter()
                        .map(|(id, w)| (*id, w.note.path.as_deref())),
                    &p,
                ) {
                    self.notes.remove(&id);
                }
            }
        }
    }

    fn home_act(&mut self, act: Act, el: &ActiveEventLoop) {
        // A rename or delete of an open note: save its drop first.
        if let Act::Rename(p) | Act::Delete(p) = &act
            && let Some(id) = find_open(
                self.notes
                    .iter()
                    .map(|(id, w)| (*id, w.note.path.as_deref())),
                p,
            )
            && let Some(w) = self.notes.get_mut(&id)
            && !w.note.save_before_leaving(&self.folder)
            && matches!(act, Act::Rename(_))
        {
            // Its newest text isn't saved yet: renaming would reload the
            // drop from the file and lose it.
            w.gpu.window.request_redraw();
            if let Some(h) = &mut self.home {
                h.home.menu = None;
                h.home.notice = Some(SAVE_FIRST.into());
                h.gpu.window.request_redraw();
            }
            return;
        }
        let Some(h) = &mut self.home else { return };
        let cmd = h.home.act(act);
        h.gpu.window.request_redraw();
        self.run_cmd(cmd, el);
    }

    fn home_key(&mut self, event: &winit::event::KeyEvent, el: &ActiveEventLoop) {
        let ctrl = self.mods.control_key();
        let Some(h) = &mut self.home else { return };
        h.gpu.window.request_redraw();
        match &event.logical_key {
            Key::Character(c) if ctrl && c == "n" => self.open(None, el),
            Key::Character(c) if ctrl && c == "w" => {
                let id = h.gpu.window.id();
                self.close(id, el);
            }
            Key::Character(c) if ctrl && c == "q" => self.quit(el),
            Key::Character(c) if ctrl && c == "f" => {
                h.home.menu = None;
            }
            Key::Named(NamedKey::Escape) => {
                if h.home.menu.is_none() && h.home.renaming.is_none() && h.home.query.is_empty() {
                    let id = h.gpu.window.id();
                    self.close(id, el);
                } else {
                    self.home_act(Act::Dismiss, el);
                }
            }
            Key::Named(NamedKey::Enter) => {
                if h.home.renaming.is_some() {
                    if let Some((p, _)) = &h.home.renaming
                        && let Some(id) = find_open(
                            self.notes
                                .iter()
                                .map(|(id, w)| (*id, w.note.path.as_deref())),
                            p,
                        )
                        && let Some(w) = self.notes.get_mut(&id)
                        && !w.note.save_before_leaving(&self.folder)
                    {
                        if let Some(h) = &mut self.home {
                            h.home.renaming = None;
                            h.home.notice = Some(SAVE_FIRST.into());
                        }
                        return;
                    }
                    let Some(h) = &mut self.home else { return };
                    let cmd = h.home.commit_rename();
                    self.run_cmd(cmd, el);
                } else if !h.home.query.is_empty() {
                    let first = h.home.shown().first().map(|n| n.path.clone());
                    if let Some(p) = first {
                        self.open(Some(p), el);
                    }
                }
            }
            Key::Named(NamedKey::Backspace) => {
                h.home.backspace();
                h.scroll = 0.0;
            }
            Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::PageDown) => h.scroll += 120.0,
            Key::Named(NamedKey::ArrowUp) | Key::Named(NamedKey::PageUp) => h.scroll -= 120.0,
            _ if !ctrl && !self.mods.alt_key() && !self.mods.super_key() => {
                if let Some(t) = event
                    .text
                    .as_ref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                {
                    h.home.type_text(t);
                    h.scroll = 0.0;
                }
            }
            _ => {}
        }
    }

    fn draw_home(h: &mut HomeWin) {
        h.gpu.make_current();
        let scale = h.gpu.window.scale_factor() as f32;
        let size = h.gpu.window.inner_size();
        let (w, ht) = (size.width as f32 / scale, size.height as f32 / scale);
        h.renderer.set_scale(scale);
        h.scene = home_view::build(&h.home, h.scroll, w, ht);
        h.scroll = h.scroll.clamp(0.0, h.scene.scroll_max);
        h.renderer
            .draw(&h.scene, w, ht, (size.width, size.height), 1.0);
        h.gpu.present();
    }

    fn home_event(&mut self, el: &ActiveEventLoop, event: WindowEvent) {
        let Some(h) = &mut self.home else { return };
        let scale = h.gpu.window.scale_factor() as f32;
        match event {
            WindowEvent::Resized(s) => {
                h.gpu.make_current();
                h.gpu.resize(s.width, s.height);
                h.gpu.window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => h.gpu.window.request_redraw(),
            WindowEvent::RedrawRequested => Self::draw_home(h),
            WindowEvent::Focused(true) => {
                h.home.refresh();
                h.gpu.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                h.cursor = (position.x as f32 / scale, position.y as f32 / scale);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                let target = hit(&h.scene, h.cursor.0, h.cursor.1);
                let act = match (button, target) {
                    (MouseButton::Right, Some(Act::Open(p))) => Act::Menu(p),
                    (MouseButton::Left, Some(a)) => a,
                    (MouseButton::Left | MouseButton::Right, None) => Act::Dismiss,
                    _ => return,
                };
                self.home_act(act, el);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                h.scroll += match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 60.0,
                    MouseScrollDelta::PixelDelta(p) => -(p.y as f32 / scale),
                };
                h.gpu.window.request_redraw();
            }
            _ => {}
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
        if w.note.editing_title {
            match &event.logical_key {
                Key::Character(c) if ctrl => match c.as_str() {
                    "w" => return self.close(id, el),
                    "q" => return self.quit(el),
                    "n" => return self.open(None, el),
                    "f" => return self.show_home(el),
                    "v" => {
                        if let Some(t) = paste_from_clipboard() {
                            w.note.type_title(&t);
                        }
                    }
                    _ => {}
                },
                Key::Named(
                    NamedKey::Enter | NamedKey::Tab | NamedKey::ArrowDown | NamedKey::Escape,
                ) => {
                    if w.note.leave_title(&self.folder, now) {
                        self.refresh_home();
                    }
                }
                Key::Named(NamedKey::Backspace) => w.note.title_backspace(),
                _ if !self.mods.alt_key() && !self.mods.super_key() => {
                    if let Some(t) = event.text.as_ref() {
                        w.note.type_title(t);
                    }
                }
                _ => {}
            }
            let Some(w) = self.notes.get_mut(&id) else {
                return;
            };
            w.gpu.window.request_redraw();
            return;
        }
        let mv = |motion| Edit::Move {
            motion,
            select: shift,
        };
        let edit = match &event.logical_key {
            Key::Named(NamedKey::Escape) => return self.close(id, el),
            Key::Character(c) if ctrl => match c.as_str() {
                "w" => return self.close(id, el),
                "q" => return self.quit(el),
                "n" => return self.open(None, el),
                "f" => return self.show_home(el),
                "a" => Some(Edit::SelectAll),
                "z" if shift => Some(Edit::Redo),
                "Z" | "y" => Some(Edit::Redo),
                "z" => Some(Edit::Undo),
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

/// How long Paste waits for the app holding the clipboard.
const PASTE_WAIT: Duration = Duration::from_secs(1);

/// Copies in the background, so a stuck clipboard never freezes the
/// drops. One worker does every copy, in order, so the last one wins.
fn copy_to_clipboard(s: &str) {
    static WORKER: OnceLock<mpsc::Sender<String>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for s in rx {
                if let Ok(mut c) = Command::new("wl-copy").stdin(Stdio::piped()).spawn() {
                    if let Some(mut i) = c.stdin.take() {
                        let _ = i.write_all(s.as_bytes());
                    }
                    let _ = c.wait();
                }
            }
        });
        tx
    });
    let _ = worker.send(s.to_string());
}

fn paste_from_clipboard() -> Option<String> {
    let mut cmd = Command::new("wl-paste");
    cmd.args(["--no-newline", "--type", "text/plain;charset=utf-8"]);
    run_with_limit(cmd, PASTE_WAIT).filter(|s| !s.is_empty())
}

/// Runs `cmd` and returns what it printed, giving up (and stopping it)
/// after `limit`.
fn run_with_limit(mut cmd: Command, limit: Duration) -> Option<String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = tx.send(out.read_to_end(&mut b).ok().map(|_| b));
    });
    let bytes = rx.recv_timeout(limit).ok().flatten();
    if bytes.is_none() {
        let _ = child.kill();
    }
    let ok = child.wait().ok()?.success();
    ok.then_some(bytes)
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

impl ApplicationHandler<Ask> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        match self.start.take() {
            Some(Start::Note(p)) => self.open(Some(p), el),
            Some(Start::NewNote) => self.open(None, el),
            Some(Start::Home) => self.show_home(el),
            None => {}
        }
        if self.notes.is_empty() && self.home.is_none() {
            el.exit();
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ask: Ask) {
        match ask {
            Ask::Show => self.show_home(el),
            Ask::New => self.open(None, el),
            Ask::Open(p) => self.open(Some(p), el),
            Ask::Quit => {
                self.save_all();
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let WindowEvent::ModifiersChanged(m) = &event {
            self.mods = m.state();
            return;
        }
        if matches!(event, WindowEvent::CloseRequested) {
            return self.close(id, el);
        }
        let is_home = self.home.as_ref().is_some_and(|h| h.gpu.window.id() == id);
        if let WindowEvent::KeyboardInput { event, .. } = &event {
            if event.state == ElementState::Pressed {
                if is_home {
                    self.home_key(event, el);
                } else {
                    self.note_key(id, event, el);
                }
            }
            return;
        }
        if is_home {
            return self.home_event(el, event);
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
                let moved = w.note.leave_title(&self.folder, Instant::now());
                w.gpu.window.request_redraw();
                if w.note.flush(&self.folder).is_some() || moved {
                    self.refresh_home();
                }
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
                if w.pressed && note_view::in_title(lw, lh, w.cursor.1) {
                    w.pressed = false;
                    w.note.edit_title();
                    w.gpu.window.request_redraw();
                    return;
                }
                if w.pressed && w.note.editing_title {
                    if w.note.leave_title(&self.folder, Instant::now()) {
                        self.refresh_home();
                    }
                    let Some(w) = self.notes.get_mut(&id) else {
                        return;
                    };
                    w.gpu.window.request_redraw();
                }
                let Some(w) = self.notes.get_mut(&id) else {
                    return;
                };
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

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.save_all();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        let mut saved = false;
        for w in self.notes.values_mut() {
            if w.note.due().is_some_and(|t| now >= t) {
                saved |= w.note.tick(now, &self.folder).is_some();
                // Redraw either way: a failed save shows its notice.
                w.gpu.window.request_redraw();
            }
        }
        if saved {
            self.refresh_home();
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
    fn paste_gives_up_on_a_stuck_clipboard() {
        let t = Instant::now();
        let mut cmd = Command::new("sleep");
        cmd.arg("10");
        assert_eq!(run_with_limit(cmd, Duration::from_millis(200)), None);
        assert!(t.elapsed() < Duration::from_secs(2));
        let mut cmd = Command::new("printf");
        cmd.arg("hi");
        assert_eq!(run_with_limit(cmd, PASTE_WAIT).as_deref(), Some("hi"));
    }

    #[test]
    fn open_twice_focuses_existing() {
        let a = WindowId::dummy();
        let p = PathBuf::from("/n/A.md");
        assert_eq!(find_open([(a, Some(p.as_path()))], &p), Some(a));
        assert_eq!(find_open([(a, None)], &p), None);
    }
}
