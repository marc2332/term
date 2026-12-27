use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use freya_core::{
    io::timer::timer,
    prelude::{Platform, PlatformWindow, TaskHandle, UseId, spawn_in_window},
};
use freya_engine::prelude::Picture;
use futures_lite::{StreamExt, future};
use keyboard_types::{Key, Modifiers, NamedKey};
use rio_vt::{
    ansi::{CursorShape, mode::NamedPrivateMode},
    crosswords::{
        Crosswords, CrosswordsSize, Mode,
        grid::Scroll,
        pos::{Column, Line, Pos, Side},
    },
    event::{EventListener, RioEvent, WindowId},
    performer::handler::Handler,
    selection::{Selection, SelectionType},
};
use tiny_cache::FifoCache;
use tiny_notify::{ArcNotify, BroadcastNotify};

use crate::{
    backends::{TerminalBackend, TerminalOutput},
    cell::snapshot_row,
    graphics::TerminalImages,
    output::OutputProcessor,
    parser::{
        TerminalMouseButton, encode_mouse_move, encode_mouse_press, encode_mouse_release,
        encode_wheel_event,
    },
    rendering::CachedRow,
    url::url_at,
};

/// Unique identifier for a terminal instance
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TerminalId(pub usize);

impl TerminalId {
    pub fn new() -> Self {
        Self(UseId::<TerminalId>::get_in_hook())
    }
}

impl Default for TerminalId {
    fn default() -> Self {
        Self::new()
    }
}

/// Error type for terminal operations
#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    #[error("Write error: {0}")]
    WriteError(String),

    #[error("Failed to start terminal backend: {0}")]
    StartError(String),

    #[error("Terminal closed")]
    Closed,
}

impl From<std::io::Error> for TerminalError {
    fn from(e: std::io::Error) -> Self {
        TerminalError::WriteError(e.to_string())
    }
}

type SharedBackend = Rc<RefCell<Option<Box<dyn TerminalBackend>>>>;

type TerminalEventHandler = Rc<dyn Fn(RioEvent, WindowId)>;

/// Sends terminal events to the backend and callback.
#[derive(Clone)]
pub struct TerminalEvents {
    backend: SharedBackend,
    on_event: Rc<RefCell<Option<TerminalEventHandler>>>,
    images: Rc<RefCell<TerminalImages>>,
}

impl EventListener for TerminalEvents {
    fn send_event(&self, event: RioEvent, window_id: WindowId) {
        if let RioEvent::PtyWrite(_, text) = &event
            && let Some(backend) = &mut *self.backend.borrow_mut()
        {
            let _ = backend.write(text.as_bytes());
        }
        if let RioEvent::UpdateGraphics { queues, .. } = &event {
            self.images.borrow_mut().apply(queues);
        }

        let on_event = self.on_event.borrow().clone();
        if let Some(on_event) = on_event {
            on_event(event, window_id);
        }
    }
}

/// Drops the backend and the parser task when the last handle is dropped.
pub(crate) struct TerminalCleaner {
    backend: SharedBackend,
    /// Output reader/parser task.
    task: TaskHandle,
    /// Notifier that signals when the terminal should close.
    closer_notifier: ArcNotify,
}

/// Handle-local input tracking.
pub(crate) struct TerminalInner {
    pub(crate) last_write_time: Instant,
    pub(crate) pressed_button: Option<TerminalMouseButton>,
    pub(crate) modifiers: Modifiers,
}

impl Drop for TerminalCleaner {
    fn drop(&mut self) {
        *self.backend.borrow_mut() = None;
        self.task.try_cancel();
        self.closer_notifier.notify();
    }
}

/// Handle to a running terminal instance. Multiple `Terminal` components can share
/// the same handle, and the backend is dropped when the last handle is dropped.
#[derive(Clone)]
pub struct TerminalHandle {
    /// Unique identifier for this terminal instance, used for `PartialEq`.
    pub(crate) id: TerminalId,
    pub(crate) term: Rc<RefCell<Crosswords<TerminalEvents>>>,
    /// Retain the last presented drawing while synchronized output changes the live grid.
    pub(crate) frame: Rc<RefCell<Option<Picture>>>,
    events: TerminalEvents,
    /// Keeps row drawing results alive across layout measurements.
    pub(crate) row_cache: Rc<RefCell<FifoCache<u64, CachedRow>>>,
    /// Program the terminal is attached to, `None` once it has closed.
    pub(crate) backend: SharedBackend,
    /// Handle-local state (input tracking).
    pub(crate) inner: Rc<RefCell<TerminalInner>>,
    /// Notifier that signals when the terminal closes.
    pub(crate) closer_notifier: ArcNotify,
    /// Kept alive purely so its `Drop` runs when the last handle dies.
    #[allow(dead_code)]
    pub(crate) cleaner: Rc<TerminalCleaner>,
    /// Notifier that signals each time new output is received from the backend.
    pub(crate) output_notifier: ArcNotify,
    pub(crate) scrollback_changed: BroadcastNotify,
    window: PlatformWindow,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Scrollback {
    pub(crate) rows: usize,
    pub(crate) history: usize,
    pub(crate) offset: usize,
}

impl Scrollback {
    fn from_grid(term: &Crosswords<TerminalEvents>) -> Self {
        let history = if term.mode().contains(Mode::ALT_SCREEN) {
            0
        } else {
            term.history_size()
        };
        Self {
            rows: term.screen_lines(),
            history,
            offset: term.display_offset().min(history),
        }
    }
}

impl PartialEq for TerminalHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl TerminalHandle {
    /// Start `backend`, using 1000 scrollback lines by default.
    /// Use [`Self::on_event`] to handle title and clipboard requests.
    pub fn new(
        id: TerminalId,
        mut backend: impl TerminalBackend + 'static,
        scrollback_length: Option<usize>,
    ) -> Result<Self, TerminalError> {
        let (sender, mut receiver) = futures_channel::mpsc::unbounded();
        backend.start(TerminalOutput { sender })?;
        let backend: SharedBackend = Rc::new(RefCell::new(Some(Box::new(backend))));

        let closer_notifier = ArcNotify::new();
        let output_notifier = ArcNotify::new();
        let scrollback_changed = BroadcastNotify::new();
        let events = TerminalEvents {
            backend: backend.clone(),
            on_event: Rc::new(RefCell::new(None)),
            images: Rc::new(RefCell::new(TerminalImages::default())),
        };

        let term = Rc::new(RefCell::new(Crosswords::new(
            Self::grid_size(24, 80, 8, 16),
            CursorShape::Block,
            events.clone(),
            WindowId::from(0),
            0,
            scrollback_length.unwrap_or(1000),
        )));

        let row_cache = Rc::new(RefCell::new(FifoCache::new(term.borrow().screen_lines())));

        let inner = Rc::new(RefCell::new(TerminalInner {
            last_write_time: Instant::now(),
            pressed_button: None,
            modifiers: Modifiers::empty(),
        }));

        let window = Platform::get().current_window();
        let task = spawn_in_window({
            let window = window.clone();
            let term = term.clone();
            let backend = backend.clone();
            let closer_notifier = closer_notifier.clone();
            let output_notifier = output_notifier.clone();
            let scrollback_changed = scrollback_changed.clone();
            async move {
                let mut processor = OutputProcessor::default();
                loop {
                    let deadline = term.borrow().sync_update_deadline();
                    let bytes = if let Some(deadline) = deadline {
                        let timeout = async {
                            timer(deadline.saturating_duration_since(Instant::now())).await;
                            None
                        };
                        let Some(bytes) =
                            future::or(timeout, async { Some(receiver.next().await) }).await
                        else {
                            term.borrow_mut().end_sync_update();
                            scrollback_changed.notify();
                            window.request_redraw();
                            continue;
                        };
                        bytes
                    } else {
                        receiver.next().await
                    };
                    let Some(bytes) = bytes else { break };

                    let mut term = term.borrow_mut();
                    let scrollback = Scrollback::from_grid(&term);
                    processor.advance(&mut *term, &bytes);
                    term.send_graphics_updates();
                    let present = !term.synchronized_output();
                    let changed = deadline.is_some() || Scrollback::from_grid(&term) != scrollback;
                    drop(term);

                    output_notifier.notify();
                    if present {
                        if changed {
                            scrollback_changed.notify();
                        }
                        window.request_redraw();
                    }
                }

                term.borrow_mut().end_sync_update();
                scrollback_changed.notify();
                // Output ended, drop the backend and notify observers.
                *backend.borrow_mut() = None;
                closer_notifier.notify();
                window.request_redraw();
            }
        });

        Ok(Self {
            closer_notifier: closer_notifier.clone(),
            cleaner: Rc::new(TerminalCleaner {
                backend: backend.clone(),
                task,
                closer_notifier,
            }),
            id,
            term,
            frame: Rc::default(),
            row_cache,
            events,
            backend,
            inner,
            output_notifier,
            scrollback_changed,
            window,
        })
    }

    /// Set a callback to hook into terminal events.
    ///
    /// ```no_run
    /// use freya::prelude::*;
    /// use freya_terminal::prelude::*;
    ///
    /// # fn configure(handle: TerminalHandle, title: State<Option<String>>) {
    /// let handle = handle.on_event(move |event, _| {
    ///     let mut title = title;
    ///     match event {
    ///         RioEvent::Title(_, value) => title.set(Some(value)),
    ///         RioEvent::ResetTitle => title.set(None),
    ///         _ => {}
    ///     }
    /// });
    /// # }
    /// ```
    pub fn on_event(self, on_event: impl Fn(RioEvent, WindowId) + 'static) -> Self {
        *self.events.on_event.borrow_mut() = Some(Rc::new(on_event));
        self
    }

    /// Write data to the backend. Drops any selection and snaps the viewport to the bottom.
    pub fn write(&self, data: &[u8]) -> Result<(), TerminalError> {
        self.write_raw(data)?;
        let mut term = self.term.borrow_mut();
        term.selection = None;
        if term.display_offset() != 0 {
            term.scroll_display(Scroll::Bottom);
            self.scrollback_changed.notify();
            self.window.request_redraw();
        }
        self.inner.borrow_mut().last_write_time = Instant::now();
        Ok(())
    }

    /// Time since the user last wrote input to the backend.
    pub fn last_write_elapsed(&self) -> Duration {
        self.inner.borrow().last_write_time.elapsed()
    }

    /// Write a key event to the backend as the matching escape sequence. Returns whether it was recognised.
    pub fn write_key(&self, key: &Key, modifiers: Modifiers) -> Result<bool, TerminalError> {
        let shift = modifiers.contains(Modifiers::SHIFT);
        let ctrl = modifiers.contains(Modifiers::CONTROL);
        let alt = modifiers.contains(Modifiers::ALT);

        // CSI u / xterm modifier byte: `1 + shift + alt*2 + ctrl*4`.
        let modifier = || 1 + shift as u8 + (alt as u8) * 2 + (ctrl as u8) * 4;

        let seq: Vec<u8> = match key {
            Key::Character(ch) if ctrl && ch.len() == 1 => vec![ch.as_bytes()[0] & 0x1f],
            Key::Named(NamedKey::Enter) if shift || ctrl => {
                format!("\x1b[13;{}u", modifier()).into_bytes()
            }
            Key::Named(NamedKey::Enter) => b"\r".to_vec(),
            Key::Named(NamedKey::Backspace) if ctrl => vec![0x08],
            Key::Named(NamedKey::Backspace) if alt => vec![0x1b, 0x7f],
            Key::Named(NamedKey::Backspace) => vec![0x7f],
            Key::Named(NamedKey::Delete) if alt || ctrl || shift => {
                format!("\x1b[3;{}~", modifier()).into_bytes()
            }
            Key::Named(NamedKey::Delete) => b"\x1b[3~".to_vec(),
            Key::Named(NamedKey::Tab) if shift => b"\x1b[Z".to_vec(),
            Key::Named(NamedKey::Tab) => b"\t".to_vec(),
            Key::Named(NamedKey::Escape) => vec![0x1b],
            Key::Named(
                dir @ (NamedKey::ArrowUp
                | NamedKey::ArrowDown
                | NamedKey::ArrowLeft
                | NamedKey::ArrowRight),
            ) => {
                let ch = match dir {
                    NamedKey::ArrowUp => 'A',
                    NamedKey::ArrowDown => 'B',
                    NamedKey::ArrowRight => 'C',
                    NamedKey::ArrowLeft => 'D',
                    _ => unreachable!(),
                };
                if shift || ctrl {
                    format!("\x1b[1;{}{ch}", modifier()).into_bytes()
                } else {
                    vec![0x1b, b'[', ch as u8]
                }
            }
            Key::Named(NamedKey::Home) => {
                self.scroll(i32::MAX);
                if self.term.borrow().display_offset() != 0 {
                    return Ok(true);
                }
                if shift || ctrl {
                    format!("\x1b[1;{}H", modifier()).into_bytes()
                } else {
                    b"\x1b[H".to_vec()
                }
            }
            Key::Named(NamedKey::End) => {
                if self.term.borrow().display_offset() != 0 {
                    self.scroll_to_bottom();
                    return Ok(true);
                }
                if shift || ctrl {
                    format!("\x1b[1;{}F", modifier()).into_bytes()
                } else {
                    b"\x1b[F".to_vec()
                }
            }
            Key::Character(ch) => ch.as_bytes().to_vec(),
            Key::Named(NamedKey::Shift) => {
                self.shift_pressed(true);
                return Ok(true);
            }
            _ => return Ok(false),
        };

        self.write(&seq)?;
        Ok(true)
    }

    /// Paste text into the backend, wrapping in bracketed-paste markers if the app enabled them.
    pub fn paste(&self, text: &str) -> Result<(), TerminalError> {
        if self.mode().contains(Mode::BRACKETED_PASTE) {
            let filtered = text.replace(['\x1b', '\x03'], "");
            self.write_raw(b"\x1b[200~")?;
            self.write_raw(filtered.as_bytes())?;
            self.write_raw(b"\x1b[201~")?;
        } else {
            let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
            self.write_raw(normalized.as_bytes())?;
        }
        Ok(())
    }

    /// Report a keyboard focus change to the program if it enabled focus reporting (mode 1004).
    pub fn focus_changed(&self, focused: bool) {
        if self.mode().contains(Mode::FOCUS_IN_OUT) {
            let _ = self.write_raw(if focused { b"\x1b[I" } else { b"\x1b[O" });
        }
    }

    /// Write data to the backend without resetting scroll or selection state.
    fn write_raw(&self, data: &[u8]) -> Result<(), TerminalError> {
        let mut backend = self.backend.borrow_mut();
        let backend = backend.as_mut().ok_or(TerminalError::Closed)?;
        backend.write(data)
    }

    /// Resize the terminal. Lossless: the grid reflows on width, preserves scrollback on height.
    pub fn resize(&self, rows: u16, cols: u16) {
        let (cell_width, cell_height) = {
            let term = self.term();
            (
                term.graphics.cell_width as u16,
                term.graphics.cell_height as u16,
            )
        };
        self.resize_with_cell_size(rows, cols, cell_width, cell_height);
    }

    pub(crate) fn resize_with_cell_size(
        &self,
        rows: u16,
        cols: u16,
        cell_width: u16,
        cell_height: u16,
    ) {
        // Backend first so SIGWINCH reaches the program before we update locally.
        if let Some(backend) = &mut *self.backend.borrow_mut() {
            backend.resize_with_pixels(
                rows,
                cols,
                cols.saturating_mul(cell_width),
                rows.saturating_mul(cell_height),
            );
        }

        let mut term = self.term.borrow_mut();
        let scrollback = Scrollback::from_grid(&term);
        let sync_started = term.sync_update_started;
        term.resize(Self::grid_size(rows, cols, cell_width, cell_height));
        // Rio ends synchronized output on resize, but more chunks of this frame may follow.
        if let Some(started) = sync_started
            && !term.synchronized_output()
        {
            term.set_private_mode(NamedPrivateMode::SyncUpdate.into());
            term.sync_update_started = Some(started);
        }

        term.send_graphics_updates();
        if !term.synchronized_output() && Scrollback::from_grid(&term) != scrollback {
            self.scrollback_changed.notify();
        }
        self.row_cache.borrow_mut().set_capacity(rows as usize);
    }

    fn grid_size(rows: u16, cols: u16, cell_width: u16, cell_height: u16) -> CrosswordsSize {
        let cell_width = u32::from(cell_width);
        let cell_height = u32::from(cell_height);
        CrosswordsSize::new_with_dimensions(
            usize::from(cols),
            usize::from(rows),
            u32::from(cols).saturating_mul(cell_width),
            u32::from(rows).saturating_mul(cell_height),
            cell_width,
            cell_height,
        )
    }

    pub(crate) fn images(&self) -> std::cell::Ref<'_, TerminalImages> {
        self.events.images.borrow()
    }

    /// Scroll by delta. Positive moves up into scrollback (vt100 convention).
    pub fn scroll(&self, delta: i32) {
        self.scroll_to(Scroll::Delta(delta));
    }

    /// Scroll to the bottom of the buffer.
    pub fn scroll_to_bottom(&self) {
        self.scroll_to(Scroll::Bottom);
    }

    fn scroll_to(&self, target: Scroll) {
        let mut term = self.term.borrow_mut();
        if term.mode().contains(Mode::ALT_SCREEN) {
            return;
        }
        let offset = term.display_offset();
        term.scroll_display(target);
        if term.display_offset() != offset {
            self.scrollback_changed.notify();
            self.window.request_redraw();
        }
    }

    pub(crate) fn scrollback(&self) -> Scrollback {
        Scrollback::from_grid(&self.term())
    }

    pub(crate) fn set_scrollback_offset(&self, offset: usize) {
        let scrollback = self.scrollback();
        let offset = offset.min(scrollback.history);
        let delta = offset as i64 - scrollback.offset as i64;
        self.scroll(delta.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
    }

    /// Current working directory reported via OSC 7.
    pub fn cwd(&self) -> Option<PathBuf> {
        self.term.borrow().current_directory.clone()
    }

    /// Snapshot of the active terminal mode bits.
    fn mode(&self) -> Mode {
        self.term.borrow().mode()
    }

    fn pressed_button(&self) -> Option<TerminalMouseButton> {
        self.inner.borrow().pressed_button
    }

    fn set_pressed_button(&self, button: Option<TerminalMouseButton>) {
        self.inner.borrow_mut().pressed_button = button;
    }

    fn is_shift_held(&self) -> bool {
        self.inner.borrow().modifiers.contains(Modifiers::SHIFT)
    }

    /// Handle a mouse move/drag. `row` and `col` are fractional cell units.
    /// The fraction of `col` picks which cell half anchors the selection.
    pub fn mouse_move(&self, row: f32, col: f32) {
        let held = self.pressed_button();

        if self.is_shift_held() && held.is_some() {
            self.update_selection(row, col);
            return;
        }

        let mode = self.mode();
        if mode.contains(Mode::MOUSE_MOTION) {
            // Any-motion mode: report regardless of button state.
            let _ = self
                .write_raw(encode_mouse_move(row as usize, col as usize, held, mode).as_bytes());
        } else if mode.contains(Mode::MOUSE_DRAG)
            && let Some(button) = held
        {
            // Button-motion mode: only while a button is held.
            let _ = self.write_raw(
                encode_mouse_move(row as usize, col as usize, Some(button), mode).as_bytes(),
            );
        } else if !mode.intersects(Mode::MOUSE_MODE) && held.is_some() {
            self.update_selection(row, col);
        }
    }

    /// Handle a mouse button press. `selection_type` picks the selection kind when not in mouse mode:
    /// [`SelectionType::Semantic`] for double-click (word), [`SelectionType::Lines`] for triple-click.
    /// See [`Self::mouse_move`] for the fractional coordinates.
    pub fn mouse_down(
        &self,
        row: f32,
        col: f32,
        button: TerminalMouseButton,
        selection_type: SelectionType,
    ) {
        self.set_pressed_button(Some(button));

        let mode = self.mode();
        if !self.is_shift_held() && mode.intersects(Mode::MOUSE_MODE) {
            let _ = self
                .write_raw(encode_mouse_press(row as usize, col as usize, button, mode).as_bytes());
        } else {
            self.start_selection(row, col, selection_type);
        }
    }

    /// Handle a mouse button release.
    pub fn mouse_up(&self, row: f32, col: f32, button: TerminalMouseButton) {
        self.set_pressed_button(None);

        let mode = self.mode();
        if !self.is_shift_held() && mode.intersects(Mode::MOUSE_MODE) {
            let _ = self.write_raw(
                encode_mouse_release(row as usize, col as usize, button, mode).as_bytes(),
            );
        }
    }

    /// Handle a mouse button release from outside the terminal viewport.
    pub fn release(&self) {
        self.set_pressed_button(None);
    }

    /// Route a wheel event to scrollback, backend mouse, or arrow-key sequences
    /// depending on the active mouse mode and alt-screen state (matches wezterm/kitty).
    pub fn wheel(&self, delta_y: f64, row: f32, col: f32) {
        // Lines per event from the OS delta, capped to keep flings sane.
        let lines = (delta_y.abs().ceil() as i32).clamp(1, 10);
        let scroll_delta = if delta_y > 0.0 { lines } else { -lines };

        let mode = self.mode();

        if self.term.borrow().display_offset() > 0 {
            self.scroll(scroll_delta);
        } else if mode.intersects(Mode::MOUSE_MODE) {
            let _ = self.write_raw(
                encode_wheel_event(row as usize, col as usize, delta_y, mode).as_bytes(),
            );
        } else if mode.contains(Mode::ALT_SCREEN) {
            let app_cursor = mode.contains(Mode::APP_CURSOR);
            let key = match (delta_y > 0.0, app_cursor) {
                (true, true) => "\x1bOA",
                (true, false) => "\x1b[A",
                (false, true) => "\x1bOB",
                (false, false) => "\x1b[B",
            };
            for _ in 0..lines {
                let _ = self.write_raw(key.as_bytes());
            }
        } else {
            self.scroll(scroll_delta);
        }
    }

    /// Borrow the underlying rio-vt `Crosswords` for direct read access.
    pub fn term(&self) -> std::cell::Ref<'_, Crosswords<TerminalEvents>> {
        self.term.borrow()
    }

    /// Future that completes each time new output is received from the backend.
    pub fn output_received(&self) -> impl std::future::Future<Output = ()> + '_ {
        self.output_notifier.notified()
    }

    /// Future that completes when the terminal closes.
    pub fn closed(&self) -> impl std::future::Future<Output = ()> + '_ {
        self.closer_notifier.notified()
    }

    /// Unique identifier for this terminal instance.
    pub fn id(&self) -> TerminalId {
        self.id
    }

    /// Track whether shift is currently pressed.
    pub fn shift_pressed(&self, pressed: bool) {
        let mods = &mut self.inner.borrow_mut().modifiers;
        if pressed {
            mods.insert(Modifiers::SHIFT);
        } else {
            mods.remove(Modifiers::SHIFT);
        }
    }

    /// Start a new selection of `selection_type`. See [`Self::mouse_move`] for the fractional coordinates.
    pub fn start_selection(&self, row: f32, col: f32, selection_type: SelectionType) {
        let (point, side) = self.point_and_side_at(row, col);
        self.term.borrow_mut().selection = Some(Selection::new(selection_type, point, side));
        Platform::get().current_window().request_redraw();
    }

    /// Extend the in-progress selection, if any.
    pub fn update_selection(&self, row: f32, col: f32) {
        let (point, side) = self.point_and_side_at(row, col);
        if let Some(selection) = self.term.borrow_mut().selection.as_mut() {
            selection.update(point, side);
            Platform::get().current_window().request_redraw();
        }
    }

    /// Currently selected text, if any.
    pub fn get_selected_text(&self) -> Option<String> {
        self.term.borrow().selection_to_string()
    }

    /// URI at viewport `row`/`col` if the cell carries an OSC 8 hyperlink or
    /// sits inside a detected plain-text URL. See [`Self::mouse_move`] for the
    /// fractional coordinate convention.
    pub fn hyperlink_at(&self, row: f32, col: f32) -> Option<String> {
        let term = self.term.borrow();
        let viewport_row = (row.max(0.0) as usize).min(term.screen_lines().saturating_sub(1));
        let column = (col.max(0.0) as usize).min(term.columns().saturating_sub(1));
        let square =
            term.grid[Line(viewport_row as i32 - term.display_offset() as i32)][Column(column)];
        if !square.is_bg_only()
            && let Some(hyperlink) = square
                .extras_id()
                .and_then(|id| term.grid.extras_table.get(id))
                .and_then(|extras| extras.hyperlink.as_ref())
        {
            return Some(hyperlink.uri().to_owned());
        }

        let mut cells = Vec::new();
        snapshot_row(&term, viewport_row, &mut cells);
        url_at(&cells, column)
    }

    /// Grid point and cell half (left vs right) for a pointer at fractional cell coordinates.
    fn point_and_side_at(&self, row: f32, col: f32) -> (Pos, Side) {
        let term = self.term.borrow();
        let col = col.max(0.0);
        let row = (row.max(0.0) as usize).min(term.screen_lines().saturating_sub(1));
        let column = (col as usize).min(term.columns().saturating_sub(1));
        let line = row as i32 - term.display_offset() as i32;
        let side = if col.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        (Pos::new(Line(line), Column(column)), side)
    }
}
