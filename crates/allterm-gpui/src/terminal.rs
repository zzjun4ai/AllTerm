use crate::bridge::AppBridge;
use crate::terminal_links::{find_line_links, is_web_link};
use crate::theme;
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TermPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::term::{Config as TermConfig, Term};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Processor};
use allterm_core::sessions::{Input, JumpAuth, Sink};
use allterm_core::store::{decrypt, encrypt, Profile, Protocol};
use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, size, Bounds, Context, ElementInputHandler,
    EntityInputHandler, FocusHandle, Font, FontFeatures, FontStyle, FontWeight, Hsla,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent,
    SharedString, StrikethroughStyle, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStatus {
    Connecting,
    Connected,
    Closed,
    Error,
}

impl SessionStatus {
    pub fn color(self) -> Hsla {
        match self {
            Self::Connecting => theme::status_warn(),
            Self::Connected => theme::status_ok(),
            Self::Closed => theme::status_offline(),
            Self::Error => theme::status_crit(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => crate::i18n::tr("正在连接", "Connecting"),
            Self::Connected => crate::i18n::tr("已连接", "Connected"),
            Self::Closed => crate::i18n::tr("已断开", "Disconnected"),
            Self::Error => crate::i18n::tr("连接失败", "Failed"),
        }
    }
}

fn term_cell_metrics() -> (f32, f32, f32) {
    let font_size = theme::terminal_font_px();
    let cell_w = (font_size * 0.6).max(6.0);
    let cell_h = (font_size * 1.38).round().max(14.0);
    (font_size, cell_w, cell_h)
}

/// Real event listener so ConPTY / shell queries (`\x1b[6n` DSR, window size, title)
/// are answered immediately instead of hanging local shell startup.
#[derive(Clone)]
pub struct TermEventListener {
    queue: Arc<Mutex<Vec<TermEvent>>>,
}

impl TermEventListener {
    fn new(queue: Arc<Mutex<Vec<TermEvent>>>) -> Self {
        Self { queue }
    }
}

impl EventListener for TermEventListener {
    fn send_event(&self, event: TermEvent) {
        if let Ok(mut q) = self.queue.lock() {
            q.push(event);
        }
    }
}

struct TermSize {
    cols: usize,
    lines: usize,
}
impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone, Debug)]
struct RenderedLink {
    row: i32,
    start_col: usize,
    end_col: usize,
    url: String,
}

#[derive(Clone, Default)]
pub struct OpenCredentials {
    pub password: String,
    pub passphrase: String,
    pub remember: bool,
    pub jump_auth: HashMap<String, JumpAuth>,
    pub deferred: bool,
    pub local_shell: Option<allterm_core::local_shells::LocalShellSpec>,
}

#[derive(Clone, Debug)]
pub enum TerminalPaneEvent {
    Ready(String),
    OpenSftp(String),
    Reconnect(String),
    Disconnect(String),
}

impl gpui::EventEmitter<TerminalPaneEvent> for TerminalPaneView {}

pub struct TerminalPaneView {
    pub session_id: String,
    pub profile_id: Option<String>,
    pub host_ip: Option<String>,
    pub name: String,
    pub protocol: Protocol,
    pub is_local: bool,
    pub status: SessionStatus,
    pub context_menu: Option<gpui::Point<Pixels>>,
    pub error_message: Option<String>,
    pub bridge: Arc<AppBridge>,
    pub focus_handle: FocusHandle,
    term: Arc<Mutex<Term<TermEventListener>>>,
    term_events: Arc<Mutex<Vec<TermEvent>>>,
    processor: Processor,
    cols: u16,
    rows: u16,
    pub search_open: bool,
    pub search_query: String,
    pub search_select_all: bool,
    pub auth_challenge: Option<Value>,
    selecting: bool,
    last_bounds: Bounds<Pixels>,
    visible_links: Arc<Mutex<Vec<RenderedLink>>>,
    hovered_link: Option<String>,
    pub latency_ms: Option<u64>,
    pub detected_os: Option<String>,
    marked_text: String,
    marked_selection: std::ops::Range<usize>,
    ime_cursor_bounds: Arc<Mutex<Bounds<Pixels>>>,
}

impl TerminalPaneView {
    pub fn new(
        session_id: String,
        profile: Option<Profile>,
        scrollback: usize,
        creds: OpenCredentials,
        bridge: Arc<AppBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let cols = 100_u16;
        let rows = 30_u16;
        let config = TermConfig {
            scrolling_history: scrollback.max(500),
            ..Default::default()
        };
        let term_events = Arc::new(Mutex::new(Vec::new()));
        let term = Arc::new(Mutex::new(Term::new(
            config,
            &TermSize {
                cols: cols as usize,
                lines: rows as usize,
            },
            TermEventListener::new(term_events.clone()),
        )));

        let is_local = profile.is_none();
        let name = profile
            .as_ref()
            .map(|p| p.name.clone())
            .or_else(|| creds.local_shell.as_ref().map(|s| s.name.clone()))
            .unwrap_or_else(|| {
                let prefs = bridge.core.store.read().preferences;
                allterm_core::local_shells::resolve_shell_by_id(&prefs.shell).name
            });
        let protocol = profile.as_ref().map(|p| p.protocol).unwrap_or(Protocol::Ssh);
        let profile_id = profile.as_ref().map(|p| p.id.clone());
        let host_ip = profile
            .as_ref()
            .map(|p| p.host.clone())
            .filter(|h| !h.trim().is_empty());

        let mut view = Self {
            session_id: session_id.clone(),
            profile_id,
            host_ip,
            name,
            protocol,
            is_local,
            status: if creds.deferred {
                SessionStatus::Closed
            } else {
                SessionStatus::Connecting
            },
            context_menu: None,
            error_message: None,
            bridge: bridge.clone(),
            focus_handle: cx.focus_handle(),
            term,
            term_events,
            processor: Processor::new(),
            cols,
            rows,
            search_open: false,
            search_query: String::new(),
            search_select_all: false,
            auth_challenge: None,
            selecting: false,
            last_bounds: Bounds::default(),
            visible_links: Arc::new(Mutex::new(Vec::new())),
            hovered_link: None,
            latency_ms: None,
            detected_os: None,
            marked_text: String::new(),
            marked_selection: 0..0,
            ime_cursor_bounds: Arc::new(Mutex::new(Bounds::default())),
        };

        if creds.deferred {
            view.feed_bytes("已恢复会话布局。点击右上角重连以建立新会话。\r\n".as_bytes());
        } else {
            view.start_session(profile, creds, cx);
        }

        view
    }

    pub fn start_session(
        &mut self,
        profile: Option<Profile>,
        creds: OpenCredentials,
        cx: &mut Context<Self>,
    ) {
        self.status = SessionStatus::Connecting;
        self.error_message = None;
        self.auth_challenge = None;

        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        let sid = self.session_id.clone();
        let bridge = self.bridge.clone();

        let sink: Sink = Arc::new(move |event| tx.send(event).is_ok());
        let profile_id = profile.as_ref().map(|p| p.id.clone());

        let rt = bridge.rt.clone();
        rt.spawn(async move {
            let mut password = creds.password;
            let (loaded_profile, stored_password, restore_epoch) =
                match bridge.core.store.login_snapshot(profile_id.as_deref()) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = sink(serde_json::json!({"id": sid, "type": "error", "data": e}));
                        return;
                    }
                };
            if password.is_empty() {
                if let Some(saved) = stored_password {
                    match decrypt(&saved) {
                        Ok(dec) => password = dec,
                        Err(e) => {
                            let _ =
                                sink(serde_json::json!({"id": sid, "type": "error", "data": e}));
                            return;
                        }
                    }
                }
            }
            let remember = loaded_profile
                .as_ref()
                .is_some_and(|p| p.protocol.password() && !p.keyboard_interactive && !p.ssh_agent)
                && creds.remember;
            let saved = if remember && !password.is_empty() {
                encrypt(&password).ok()
            } else {
                None
            };

            let res = if let Some(spec) = creds.local_shell {
                bridge
                    .core
                    .sessions
                    .open_local_shell(sid.clone(), spec, bridge.core.store.clone(), sink.clone())
                    .await
            } else {
                bridge
                    .core
                    .sessions
                    .open_with_auth(
                        sid.clone(),
                        loaded_profile.clone(),
                        password,
                        creds.passphrase,
                        bridge.core.store.clone(),
                        sink.clone(),
                        creds.jump_auth,
                    )
                    .await
            };

            match res {
                Ok(()) => {
                    if let (Some(p), Some(secret)) = (loaded_profile, saved) {
                        let _ = bridge.core.store.remember_password(&p, restore_epoch, secret);
                    }
                }
                Err(e) => {
                    let _ = sink(serde_json::json!({"id": sid, "type": "error", "data": e}));
                }
            }
        });

        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.recv().await {
                let kind = ev["type"].as_str().unwrap_or("");
                let should_stop = matches!(kind, "exit" | "error");
                let _ = this.update(cx, |view, cx| {
                    match kind {
                        "data" => {
                            if let Some(data) = ev["data"].as_str() {
                                view.feed_bytes(data.as_bytes());
                            }
                            if let Some(bytes) = ev["bytes"].as_u64() {
                                if let Ok(entry) = view.bridge.core.sessions.get(&view.session_id) {
                                    entry.permits.add_permits(bytes as usize);
                                }
                            }
                        }
                        "ready" => {
                            view.status = SessionStatus::Connected;
                            view.auth_challenge = None;
                            view.send_resize();
                            if !view.is_local {
                                if view.protocol == Protocol::Ssh {
                                    view.start_ssh_probes(cx);
                                }
                                if matches!(
                                    view.protocol,
                                    Protocol::Ssh
                                        | Protocol::Ftp
                                        | Protocol::Ftps
                                        | Protocol::FtpsImplicit
                                ) {
                                    cx.emit(TerminalPaneEvent::Ready(view.session_id.clone()));
                                }
                            }
                        }
                        "auth-challenge" | "auth-notice" => {
                            view.auth_challenge = Some(ev.clone());
                        }
                        "error" => {
                            let msg = ev["data"].as_str().unwrap_or("连接错误").to_string();
                            view.feed_bytes(format!("\r\n\x1b[31m{msg}\x1b[0m\r\n").as_bytes());
                            view.error_message = Some(msg);
                            view.status = SessionStatus::Error;
                            view.auth_challenge = None;
                        }
                        "exit" => {
                            let msg = ev["data"].as_str().unwrap_or("会话已结束").to_string();
                            view.feed_bytes(format!("\r\n\x1b[90m{msg}\x1b[0m\r\n").as_bytes());
                            if view.status != SessionStatus::Error {
                                view.status = SessionStatus::Closed;
                            }
                            view.auth_challenge = None;
                        }
                        _ => {}
                    }
                    cx.notify();
                });
                if should_stop {
                    break;
                }
            }
        })
        .detach();
    }

    /// Sends raw PTY reply bytes immediately even while `status == Connecting`
    /// so Windows ConPTY's startup `\x1b[6n` DSR query never deadlocks local shells.
    fn write_pty_reply(&self, data: String) {
        if let Ok(entry) = self.bridge.core.sessions.get(&self.session_id) {
            let input = entry.input.clone();
            self.bridge.rt.spawn(async move {
                let _ = input.send(Input::Data(data)).await;
            });
        }
    }

    fn drain_term_events(&mut self) {
        let pending: Vec<TermEvent> = if let Ok(mut q) = self.term_events.lock() {
            q.drain(..).collect()
        } else {
            Vec::new()
        };
        for ev in pending {
            match ev {
                TermEvent::PtyWrite(text) => {
                    self.write_pty_reply(text);
                }
                TermEvent::TextAreaSizeRequest(formatter) => {
                    let (_, cw, ch) = term_cell_metrics();
                    let resp = formatter(alacritty_terminal::event::WindowSize {
                        num_lines: self.rows,
                        num_cols: self.cols,
                        cell_width: cw.round() as u16,
                        cell_height: ch.round() as u16,
                    });
                    self.write_pty_reply(resp);
                }
                TermEvent::Title(title) => {
                    let trimmed = title.trim();
                    if self.is_local && !trimmed.is_empty() {
                        self.name = trimmed.chars().take(40).collect();
                    }
                }
                _ => {}
            }
        }
    }

    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        if let Ok(mut term) = self.term.lock() {
            self.processor.advance(&mut *term, bytes);
        }
        self.drain_term_events();
    }

    pub fn write_input(&self, data: &str) {
        if self.status != SessionStatus::Connected {
            return;
        }
        if let Ok(entry) = self.bridge.core.sessions.get(&self.session_id) {
            let input = entry.input.clone();
            let payload = data.to_string();
            self.bridge.rt.spawn(async move {
                let _ = input.send(Input::Data(payload)).await;
            });
        }
    }

    pub fn send_resize(&self) {
        if self.status != SessionStatus::Connected {
            return;
        }
        if let Ok(entry) = self.bridge.core.sessions.get(&self.session_id) {
            let input = entry.input.clone();
            let (cols, rows) = (self.cols, self.rows);
            self.bridge.rt.spawn(async move {
                let _ = input.send(Input::Resize(cols, rows)).await;
            });
        }
    }

    pub fn resize_grid(&mut self, cols: u16, rows: u16) {
        let cols = cols.clamp(10, 500);
        let rows = rows.clamp(4, 200);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        if let Ok(mut term) = self.term.lock() {
            term.resize(TermSize {
                cols: cols as usize,
                lines: rows as usize,
            });
        }
        self.send_resize();
    }

    pub fn close_session(&self) {
        self.bridge.core.sessions.close(&self.session_id);
    }

    pub fn grid_size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    /// Starts background first-connect OS detection and periodic SSH round-trip latency probing.
    fn start_ssh_probes(&self, cx: &mut Context<Self>) {
        let sid = self.session_id.clone();
        let pid_opt = self.profile_id.clone();
        let bridge = self.bridge.clone();
        let (os_tx, os_rx) = tokio::sync::oneshot::channel::<String>();
        let (lat_tx, mut lat_rx) = mpsc::unbounded_channel::<u64>();
        let bridge_bg = bridge.clone();
        let sid_bg = sid.clone();
        let pid_bg = pid_opt.clone();

        bridge.rt.spawn(async move {
            let Ok(entry) = bridge_bg.core.sessions.get(&sid_bg) else {
                return;
            };
            // 1. One-shot OS detection on first connect if profile os_icon is unset
            if let Some(pid) = pid_bg {
                let needs_detect = bridge_bg
                    .core
                    .store
                    .inspect(|c| {
                        c.profiles
                            .iter()
                            .find(|p| p.id == pid)
                            .is_some_and(|p| p.os_icon.trim().is_empty())
                    });
                if needs_detect {
                    if let Ok(raw) = entry
                        .exec_ssh(
                            "cat /etc/os-release 2>/dev/null; uname -s 2>/dev/null",
                            std::time::Duration::from_secs(4),
                        )
                        .await
                    {
                        let _ = os_tx.send(raw);
                    }
                }
            }

            // 2. Periodic latency ping every 8 seconds while session remains alive
            loop {
                let Ok(entry) = bridge_bg.core.sessions.get(&sid_bg) else {
                    break;
                };
                if *entry.cancel.borrow() {
                    break;
                }
                if let Ok(ms) = entry.ping_ssh_ms().await {
                    if lat_tx.send(ms).is_err() {
                        break;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(8)).await;
            }
        });

        let bridge_store = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            if let Ok(raw) = os_rx.await {
                if let Some(kind) = crate::icons::OsKind::detect_from_os_release(&raw) {
                    let key = kind.as_key().to_string();
                    if let Some(pid) = pid_opt {
                        let _ = bridge_store.core.store.update(|c| {
                            if let Some(p) = c.profiles.iter_mut().find(|p| p.id == pid) {
                                if p.os_icon.trim().is_empty() {
                                    p.os_icon = key.clone();
                                }
                            }
                            Ok(())
                        });
                    }
                    let _ = this.update(cx, |view, cx| {
                        view.detected_os = Some(key);
                        cx.notify();
                    });
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            while let Some(ms) = lat_rx.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.latency_ms = Some(ms);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn pixel_to_cell_coords(&self, pos: gpui::Point<Pixels>) -> Option<(i32, usize)> {
        let b = self.last_bounds;
        if f32::from(b.size.width) <= 0.0 || f32::from(b.size.height) <= 0.0 {
            return None;
        }
        let (_, cell_w, cell_h) = term_cell_metrics();
        let rel_x = f32::from(pos.x - b.origin.x);
        let rel_y = f32::from(pos.y - b.origin.y);
        if rel_x < 0.0 || rel_y < 0.0 {
            return None;
        }
        let col = (rel_x / cell_w).floor() as usize;
        let row = (rel_y / cell_h).floor() as i32;
        if col >= self.cols as usize || row >= self.rows as i32 {
            return None;
        }
        Some((row, col))
    }

    fn link_at_pos(&self, pos: gpui::Point<Pixels>) -> Option<String> {
        let (row, col) = self.pixel_to_cell_coords(pos)?;
        let links = self.visible_links.lock().ok()?;
        links
            .iter()
            .find(|l| l.row == row && col >= l.start_col && col < l.end_col)
            .map(|l| l.url.clone())
    }

    fn pixel_to_term_point(&self, pos: gpui::Point<Pixels>) -> Option<TermPoint> {
        let b = self.last_bounds;
        if f32::from(b.size.width) <= 0.0 || f32::from(b.size.height) <= 0.0 {
            return None;
        }
        let (_, cell_w, cell_h) = term_cell_metrics();
        let col = ((f32::from(pos.x - b.origin.x) / cell_w).floor() as i32)
            .clamp(0, (self.cols as i32).saturating_sub(1)) as usize;
        let row = ((f32::from(pos.y - b.origin.y) / cell_h).floor() as i32)
            .clamp(0, (self.rows as i32).saturating_sub(1));
        let display_offset = self
            .term
            .lock()
            .ok()
            .map(|t| t.grid().display_offset() as i32)
            .unwrap_or(0);
        Some(TermPoint::new(Line(row - display_offset), Column(col)))
    }

    fn paste_from_clipboard(&self) {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            if let Ok(text) = cb.get_text() {
                if !text.is_empty() {
                    self.write_input(&text);
                }
            }
        }
    }

    fn copy_selection(&self) {
        if let Ok(term) = self.term.lock() {
            if let Some(sel) = term.selection_to_string() {
                if !sel.is_empty() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(sel);
                    }
                }
            }
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Ok(mut term) = self.term.lock() {
            let start = TermPoint::new(Line(0), Column(0));
            let end = TermPoint::new(
                Line((self.rows as i32).saturating_sub(1)),
                Column((self.cols as usize).saturating_sub(1)),
            );
            let mut sel = Selection::new(SelectionType::Simple, start, Side::Left);
            sel.update(end, Side::Right);
            term.selection = Some(sel);
        }
        cx.notify();
    }

    fn clear_screen(&mut self, cx: &mut Context<Self>) {
        if let Ok(mut term) = self.term.lock() {
            use alacritty_terminal::vte::ansi::{ClearMode, Handler};
            term.clear_screen(ClearMode::All);
            term.selection = None;
        }
        self.write_input("\x0c");
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        // Let workbench-level global shortcuts bubble up to AllTermApp
        if ks.modifiers.control && !ks.modifiers.alt {
            if !ks.modifiers.shift && (ks.key.eq_ignore_ascii_case("w") || ks.key == ",") {
                return;
            }
            if ks.modifiers.shift
                && matches!(
                    ks.key.to_ascii_lowercase().as_str(),
                    "t" | "p" | "b" | "s" | "l" | "1" | "2" | "3" | "!" | "@" | "#"
                )
            {
                return;
            }
        }

        if ks.modifiers.control && ks.modifiers.shift {
            match ks.key.as_str() {
                "f" | "F" => {
                    self.search_open = !self.search_open;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "v" | "V" => {
                    self.paste_from_clipboard();
                    cx.stop_propagation();
                    return;
                }
                "c" | "C" => {
                    self.copy_selection();
                    cx.stop_propagation();
                    return;
                }
                "a" | "A" => {
                    self.select_all(cx);
                    cx.stop_propagation();
                    return;
                }
                "k" | "K" => {
                    self.clear_screen(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        if self.search_open {
            if ks.key == "escape" {
                self.search_open = false;
                self.search_select_all = false;
                cx.notify();
            } else if crate::clipboard::handle_single_line_key_with_selection(
                &mut self.search_query,
                &mut self.search_select_all,
                ks,
                false,
            ) {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        let seq: Option<String> = if ks.modifiers.control && !ks.modifiers.alt {
            if ks.key.len() == 1 {
                let b = ks.key.as_bytes()[0].to_ascii_lowercase();
                if b.is_ascii_lowercase() {
                    Some(String::from((b - b'a' + 1) as char))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            match ks.key.as_str() {
                "enter" => Some("\r".into()),
                "backspace" => Some("\x7f".into()),
                "tab" => Some("\t".into()),
                "escape" => Some("\x1b".into()),
                "up" => Some("\x1b[A".into()),
                "down" => Some("\x1b[B".into()),
                "right" => Some("\x1b[C".into()),
                "left" => Some("\x1b[D".into()),
                "home" => Some("\x1b[H".into()),
                "end" => Some("\x1b[F".into()),
                "pageup" => Some("\x1b[5~".into()),
                "pagedown" => Some("\x1b[6~".into()),
                "delete" => Some("\x1b[3~".into()),
                "insert" => Some("\x1b[2~".into()),
                // Printable ASCII & CJK/IME characters are committed via EntityInputHandler::replace_text_in_range
                _ => None,
            }
        };

        if let Some(data) = seq {
            self.write_input(&data);
            cx.stop_propagation();
        }
    }
}

impl EntityInputHandler for TerminalPaneView {
    fn text_for_range(
        &mut self,
        _range: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let len = self.marked_text.encode_utf16().count();
        adjusted_range.replace(0..len);
        Some(self.marked_text.clone())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.marked_selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        (!self.marked_text.is_empty()).then(|| 0..self.marked_text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked_text.clear();
        self.marked_selection = 0..0;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text.clear();
        self.marked_selection = 0..0;
        if !text.is_empty() {
            self.write_input(text);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range_utf16: Option<std::ops::Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = new_text.to_string();
        let len = new_text.encode_utf16().count();
        self.marked_selection = new_selected_range_utf16.unwrap_or(len..len);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.ime_cursor_bounds.lock().ok().map(|b| *b)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.marked_selection.end)
    }
}

fn ansi_to_hsla(color: AnsiColor, is_fg: bool) -> Hsla {
    match color {
        AnsiColor::Named(named) => match named {
            NamedColor::Black => rgb(0x202830).into(),
            NamedColor::Red => rgb(0xf48f91).into(),
            NamedColor::Green => rgb(0x71e0bd).into(),
            NamedColor::Yellow => rgb(0xe4c384).into(),
            NamedColor::Blue => rgb(0x8db6ee).into(),
            NamedColor::Magenta => rgb(0xc9a3ee).into(),
            NamedColor::Cyan => rgb(0x86d9e4).into(),
            NamedColor::White => rgb(0xe8edf2).into(),
            NamedColor::BrightBlack => rgb(0x5b6776).into(),
            NamedColor::BrightRed => rgb(0xffa7a9).into(),
            NamedColor::BrightGreen => rgb(0x94f0d2).into(),
            NamedColor::BrightYellow => rgb(0xf5d9a1).into(),
            NamedColor::BrightBlue => rgb(0xaac8f7).into(),
            NamedColor::BrightMagenta => rgb(0xdcbcf7).into(),
            NamedColor::BrightCyan => rgb(0xa4e6ef).into(),
            NamedColor::BrightWhite => rgb(0xffffff).into(),
            NamedColor::Foreground | NamedColor::BrightForeground => theme::text_primary(),
            NamedColor::Background => theme::bg_base(),
            NamedColor::Cursor => theme::accent_mint(),
            _ => {
                if is_fg {
                    theme::text_primary()
                } else {
                    theme::bg_base()
                }
            }
        },
        AnsiColor::Spec(c) => {
            let val = ((c.r as u32) << 16) | ((c.g as u32) << 8) | (c.b as u32);
            rgb(val).into()
        }
        AnsiColor::Indexed(idx) => match idx {
            0..=15 => {
                let named = match idx {
                    0 => NamedColor::Black,
                    1 => NamedColor::Red,
                    2 => NamedColor::Green,
                    3 => NamedColor::Yellow,
                    4 => NamedColor::Blue,
                    5 => NamedColor::Magenta,
                    6 => NamedColor::Cyan,
                    7 => NamedColor::White,
                    8 => NamedColor::BrightBlack,
                    9 => NamedColor::BrightRed,
                    10 => NamedColor::BrightGreen,
                    11 => NamedColor::BrightYellow,
                    12 => NamedColor::BrightBlue,
                    13 => NamedColor::BrightMagenta,
                    14 => NamedColor::BrightCyan,
                    _ => NamedColor::BrightWhite,
                };
                ansi_to_hsla(AnsiColor::Named(named), is_fg)
            }
            16..=231 => {
                let n = idx - 16;
                let r = (n / 36) * 51;
                let g = ((n % 36) / 6) * 51;
                let b = (n % 6) * 51;
                rgb(((r as u32) << 16) | ((g as u32) << 8) | (b as u32)).into()
            }
            232..=255 => {
                let v = 8 + (idx - 232) * 10;
                rgb(((v as u32) << 16) | ((v as u32) << 8) | (v as u32)).into()
            }
        },
    }
}

#[derive(Clone)]
struct CellStyle {
    col: usize,
    ch: char,
    fg: Hsla,
    bg: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    osc8_url: Option<String>,
}

impl Render for TerminalPaneView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let term = self.term.clone();
        let visible_links = self.visible_links.clone();
        let hovered_link = self.hovered_link.clone();
        let hovered_link_paint = self.hovered_link.clone();
        let search_query = self.search_query.clone();
        let search_open = self.search_open;
        let search_select_all = self.search_select_all;
        let entity = cx.entity().clone();
        let entity_input = cx.entity().clone();
        let focus_for_input = self.focus_handle.clone();
        let ime_bounds_ref = self.ime_cursor_bounds.clone();
        let marked_text_paint = self.marked_text.clone();
        let font_family = theme::terminal_font_family();
        let (display_offset_now, history_size_now, screen_lines_now) = self
            .term
            .lock()
            .ok()
            .map(|t| {
                let g = t.grid();
                (g.display_offset(), g.history_size(), g.screen_lines())
            })
            .unwrap_or((0, 0, self.rows as usize));

        let base_font = Font {
            family: SharedString::from(font_family),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };

        div()
            .id(SharedString::from(format!("term-{}", self.session_id)))
            .track_focus(&self.focus_handle)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(theme::bg_base())
            .when(hovered_link.is_some(), |el| el.cursor_pointer())
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if ev.modifiers.control {
                        if let Some(url) = this.link_at_pos(ev.position) {
                            cx.open_url(&url);
                            cx.stop_propagation();
                            return;
                        }
                    }
                    window.focus(&this.focus_handle, cx);
                    this.selecting = true;
                    if let Some(pt) = this.pixel_to_term_point(ev.position) {
                        if let Ok(mut t) = this.term.lock() {
                            t.selection = Some(Selection::new(SelectionType::Simple, pt, Side::Left));
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if theme::right_click_paste() {
                        this.paste_from_clipboard();
                    } else {
                        this.context_menu = Some(ev.position);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                let next_hover = this.link_at_pos(ev.position);
                let mut changed = false;
                if next_hover != this.hovered_link {
                    this.hovered_link = next_hover;
                    changed = true;
                }
                if this.selecting {
                    if let Some(pt) = this.pixel_to_term_point(ev.position) {
                        if let Ok(mut t) = this.term.lock() {
                            if let Some(sel) = t.selection.as_mut() {
                                sel.update(pt, Side::Right);
                            }
                        }
                        changed = true;
                    }
                }
                if changed {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, _cx| {
                    if this.selecting && theme::copy_on_select() {
                        this.copy_selection();
                    }
                    this.selecting = false;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, _cx| {
                    this.selecting = false;
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
                let delta = ev.delta.pixel_delta(px(20.0)).y;
                let lines = if delta > px(0.0) { 3 } else { -3 };
                if let Ok(mut t) = this.term.lock() {
                    t.scroll_display(Scroll::Delta(lines));
                }
                cx.notify();
            }))
            .when(search_open, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(6.0))
                        .bg(theme::bg_elevated())
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.0))
                                .text_xs()
                                .text_color(theme::text_primary())
                                .child("搜索终端输出: ")
                                .when(!search_query.is_empty(), |el| {
                                    if search_select_all {
                                        el.child(
                                            div()
                                                .px(px(2.0))
                                                .rounded(px(3.0))
                                                .bg(theme::accent_subtle())
                                                .child(search_query.clone()),
                                        )
                                    } else {
                                        el.child(search_query.clone())
                                    }
                                })
                                .child(crate::ui::widgets::input_caret())
                                .when(search_query.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_color(theme::text_muted())
                                            .child("(输入关键字)"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .cursor_pointer()
                                .child("Esc 关闭")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.search_open = false;
                                        cx.notify();
                                    }),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .p(px(8.0))
                    .child(
                        canvas(
                            move |bounds, _window, cx| {
                                let (_, cell_w, cell_h) = term_cell_metrics();
                                let new_cols = (f32::from(bounds.size.width) / cell_w).floor() as u16;
                                let new_rows = (f32::from(bounds.size.height) / cell_h).floor() as u16;
                                entity.update(cx, |view, _cx| {
                                    view.last_bounds = bounds;
                                    view.resize_grid(new_cols, new_rows);
                                });
                                bounds
                            },
                            move |bounds: Bounds<Pixels>, _, window, cx| {
                                window.handle_input(
                                    &focus_for_input,
                                    ElementInputHandler::new(bounds, entity_input.clone()),
                                    cx,
                                );
                                let (fs, cw, ch) = term_cell_metrics();
                                let cell_w = px(cw);
                                let cell_h = px(ch);
                                let font_size = px(fs);
                                let Ok(guard) = term.lock() else {
                                    return;
                                };
                                let content = guard.renderable_content();
                                let display_offset = content.display_offset as i32;
                                let cursor_point = content.cursor.point;
                                let selection = content.selection;
                                let sel_bg = theme::accent_subtle();
                                let base_bg = theme::bg_base();
                                let link_color = theme::accent_mint();

                                let mut line_cells: BTreeMap<i32, Vec<CellStyle>> = BTreeMap::new();
                                for indexed in content.display_iter {
                                    let row = indexed.point.line.0 + display_offset;
                                    if row < 0 {
                                        continue;
                                    }
                                    let col = indexed.point.column.0;
                                    let is_sel = selection.is_some_and(|s| {
                                        s.contains_cell(
                                            &indexed,
                                            cursor_point,
                                            alacritty_terminal::vte::ansi::CursorShape::Block,
                                        )
                                    });
                                    let flags = indexed.flags;
                                    let mut fg = ansi_to_hsla(indexed.fg, true);
                                    let mut bg = ansi_to_hsla(indexed.bg, false);
                                    if flags.contains(CellFlags::INVERSE) {
                                        std::mem::swap(&mut fg, &mut bg);
                                    }
                                    if flags.contains(CellFlags::DIM) {
                                        fg.a = (fg.a * 0.65).max(0.25);
                                    }
                                    if is_sel {
                                        bg = sel_bg;
                                    }
                                    let osc8_url = indexed
                                        .hyperlink()
                                        .filter(|h| is_web_link(h.uri()))
                                        .map(|h| h.uri().to_string());
                                    line_cells.entry(row).or_default().push(CellStyle {
                                        col,
                                        ch: indexed.c,
                                        fg,
                                        bg,
                                        bold: flags.contains(CellFlags::BOLD),
                                        italic: flags.contains(CellFlags::ITALIC),
                                        underline: flags.intersects(CellFlags::ALL_UNDERLINES),
                                        strikethrough: flags.contains(CellFlags::STRIKEOUT),
                                        osc8_url,
                                    });
                                }

                                let query_lower = search_query.to_lowercase();
                                let mut frame_links: Vec<RenderedLink> = Vec::new();

                                for (row, cells) in line_cells {
                                    let y = bounds.origin.y + cell_h * (row as f32);
                                    if y + cell_h > bounds.origin.y + bounds.size.height {
                                        continue;
                                    }

                                    let row_str: String = cells
                                        .iter()
                                        .map(|c| if c.ch == '\0' { ' ' } else { c.ch })
                                        .collect();

                                    // Detect plain-text http(s):// links in this display row
                                    let plain_links = find_line_links(&row_str);
                                    for (s_col, e_col, ref url) in &plain_links {
                                        frame_links.push(RenderedLink {
                                            row,
                                            start_col: *s_col,
                                            end_col: *e_col,
                                            url: url.clone(),
                                        });
                                    }

                                    // Batch contiguous non-base background quads
                                    let mut bg_start: Option<(usize, Hsla, usize)> = None;
                                    for cell in &cells {
                                        if cell.bg != base_bg {
                                            match &mut bg_start {
                                                Some((sc, color, len))
                                                    if *color == cell.bg && cell.col == *sc + *len =>
                                                {
                                                    *len += 1;
                                                }
                                                Some((sc, color, len)) => {
                                                    window.paint_quad(fill(
                                                        Bounds::new(
                                                            point(
                                                                bounds.origin.x
                                                                    + cell_w * (*sc as f32),
                                                                y,
                                                            ),
                                                            size(cell_w * (*len as f32), cell_h),
                                                        ),
                                                        *color,
                                                    ));
                                                    bg_start = Some((cell.col, cell.bg, 1));
                                                }
                                                None => bg_start = Some((cell.col, cell.bg, 1)),
                                            }
                                        } else if let Some((sc, color, len)) = bg_start.take() {
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    point(
                                                        bounds.origin.x + cell_w * (sc as f32),
                                                        y,
                                                    ),
                                                    size(cell_w * (len as f32), cell_h),
                                                ),
                                                color,
                                            ));
                                        }
                                    }
                                    if let Some((sc, color, len)) = bg_start {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(bounds.origin.x + cell_w * (sc as f32), y),
                                                size(cell_w * (len as f32), cell_h),
                                            ),
                                            color,
                                        ));
                                    }

                                    // Build styled TextRuns (including OSC 8 & plain-text link coloring + underline)
                                    let mut runs: Vec<TextRun> = Vec::with_capacity(8);
                                    for (idx, cell) in cells.iter().enumerate() {
                                        let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
                                        let char_bytes = ch.len_utf8();

                                        let mut link_url = cell.osc8_url.as_deref();
                                        if let Some(u) = link_url {
                                            frame_links.push(RenderedLink {
                                                row,
                                                start_col: cell.col,
                                                end_col: cell.col + 1,
                                                url: u.to_string(),
                                            });
                                        } else if let Some((_, _, u)) = plain_links
                                            .iter()
                                            .find(|(sc, ec, _)| idx >= *sc && idx < *ec)
                                        {
                                            link_url = Some(u.as_str());
                                        }

                                        let is_link = link_url.is_some();
                                        let is_hovered = link_url
                                            .is_some_and(|u| hovered_link_paint.as_deref() == Some(u));

                                        let fg = if is_link { link_color } else { cell.fg };
                                        let font = Font {
                                            weight: if cell.bold {
                                                FontWeight::BOLD
                                            } else {
                                                FontWeight::NORMAL
                                            },
                                            style: if cell.italic {
                                                FontStyle::Italic
                                            } else {
                                                FontStyle::Normal
                                            },
                                            ..base_font.clone()
                                        };
                                        let underline = if is_hovered {
                                            Some(UnderlineStyle {
                                                thickness: px(1.5),
                                                color: Some(link_color),
                                                wavy: false,
                                            })
                                        } else if is_link {
                                            let mut uc = link_color;
                                            uc.a = 0.65;
                                            Some(UnderlineStyle {
                                                thickness: px(1.0),
                                                color: Some(uc),
                                                wavy: false,
                                            })
                                        } else if cell.underline {
                                            Some(UnderlineStyle {
                                                thickness: px(1.0),
                                                color: Some(fg),
                                                wavy: false,
                                            })
                                        } else {
                                            None
                                        };
                                        let strikethrough = cell.strikethrough.then_some(
                                            StrikethroughStyle {
                                                thickness: px(1.0),
                                                color: Some(fg),
                                            },
                                        );

                                        if let Some(last) = runs.last_mut() {
                                            if last.color == fg
                                                && last.font.weight == font.weight
                                                && last.font.style == font.style
                                                && last.underline == underline
                                                && last.strikethrough == strikethrough
                                            {
                                                last.len += char_bytes;
                                                continue;
                                            }
                                        }
                                        runs.push(TextRun {
                                            len: char_bytes,
                                            font,
                                            color: fg,
                                            background_color: None,
                                            underline,
                                            strikethrough,
                                        });
                                    }

                                    if !query_lower.is_empty() {
                                        if let Some(match_idx) =
                                            row_str.to_lowercase().find(&query_lower)
                                        {
                                            let match_chars = query_lower.chars().count();
                                            let start_col = row_str[..match_idx].chars().count();
                                            let mut hl = theme::status_warn();
                                            hl.a = 0.28;
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    point(
                                                        bounds.origin.x
                                                            + cell_w * (start_col as f32),
                                                        y,
                                                    ),
                                                    size(cell_w * (match_chars as f32), cell_h),
                                                ),
                                                hl,
                                            ));
                                        }
                                    }

                                    if !row_str.is_empty() {
                                        let shaped = window.text_system().shape_line(
                                            SharedString::from(row_str),
                                            font_size,
                                            &runs,
                                            Some(cell_w),
                                        );
                                        let _ = shaped.paint(
                                            point(bounds.origin.x, y + px(1.5)),
                                            cell_h,
                                            gpui::TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                    }
                                }

                                if let Ok(mut vl) = visible_links.lock() {
                                    *vl = frame_links;
                                }

                                // Cursor rendering honoring user preference (0 = bar, 1 = block, 2 = underline)
                                let c_row = cursor_point.line.0 + display_offset;
                                if c_row >= 0 {
                                    let cx_pos = bounds.origin.x
                                        + cell_w * (cursor_point.column.0 as f32);
                                    let cy_pos = bounds.origin.y + cell_h * (c_row as f32);
                                    if cy_pos + cell_h <= bounds.origin.y + bounds.size.height {
                                        let cursor_color = theme::accent_mint();
                                        let cursor_bounds = match theme::terminal_cursor_style() {
                                            1 => Bounds::new(
                                                point(cx_pos, cy_pos),
                                                size(cell_w, cell_h),
                                            ),
                                            2 => Bounds::new(
                                                point(cx_pos, cy_pos + cell_h - px(2.5)),
                                                size(cell_w, px(2.5)),
                                            ),
                                            _ => Bounds::new(
                                                point(cx_pos, cy_pos),
                                                size(px(2.0), cell_h),
                                            ),
                                        };
                                        let mut c_fill = cursor_color;
                                        if theme::terminal_cursor_style() == 1 {
                                            c_fill.a = 0.42;
                                        }
                                        window.paint_quad(fill(cursor_bounds, c_fill));
                                        if let Ok(mut b) = ime_bounds_ref.lock() {
                                            *b = Bounds::new(
                                                point(cx_pos, cy_pos),
                                                size(cell_w, cell_h),
                                            );
                                        }
                                        // Paint live IME composition (preedit) text at cursor
                                        if !marked_text_paint.is_empty() {
                                            let preedit_len = marked_text_paint.len();
                                            let preedit_w = cell_w
                                                * (marked_text_paint.chars().count() as f32 * 1.6)
                                                    .max(2.0);
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    point(cx_pos, cy_pos),
                                                    size(preedit_w, cell_h),
                                                ),
                                                theme::bg_elevated(),
                                            ));
                                            let run = TextRun {
                                                len: preedit_len,
                                                font: base_font.clone(),
                                                color: theme::text_primary(),
                                                background_color: None,
                                                underline: Some(UnderlineStyle {
                                                    thickness: px(1.5),
                                                    color: Some(theme::accent_mint()),
                                                    wavy: false,
                                                }),
                                                strikethrough: None,
                                            };
                                            let shaped = window.text_system().shape_line(
                                                SharedString::from(marked_text_paint.clone()),
                                                font_size,
                                                &[run],
                                                None,
                                            );
                                            let _ = shaped.paint(
                                                point(cx_pos, cy_pos + px(1.5)),
                                                cell_h,
                                                gpui::TextAlign::Left,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }
                                    }
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
            // Floating URL preview pill on hover
            .when_some(hovered_link, |el, url| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(10.0))
                        .left(px(10.0))
                        .max_w(px(460.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(8.0))
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_xs()
                        .text_color(theme::text_primary())
                        .child(crate::icons::icon(
                            crate::icons::Icon::ExternalLink,
                            12.0,
                            theme::accent_mint(),
                        ))
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child("Ctrl+点击打开:"),
                        )
                        .child(div().truncate().text_color(theme::accent_mint()).child(url)),
                )
            })
            // Visible right-side vertical scrollbar when terminal has scrollback history
            .when(history_size_now > 0, |el| {
                let total = (history_size_now + screen_lines_now).max(1) as f32;
                let thumb_frac = (screen_lines_now as f32 / total).clamp(0.08, 1.0);
                let top_frac = ((history_size_now.saturating_sub(display_offset_now)) as f32 / total)
                    .clamp(0.0, (1.0 - thumb_frac).max(0.0));
                let track_h = f32::from(self.last_bounds.size.height).max(40.0);
                let hist = history_size_now;
                el.child(
                    div()
                        .id(SharedString::from(format!("term-sb-{}", self.session_id)))
                        .absolute()
                        .top(px(6.0))
                        .bottom(px(6.0))
                        .right(px(2.0))
                        .w(px(6.0))
                        .rounded_full()
                        .bg(theme::bg_surface())
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                let rel_y =
                                    f32::from(ev.position.y - this.last_bounds.origin.y).max(0.0);
                                let frac = (rel_y / track_h).clamp(0.0, 1.0);
                                let desired_offset =
                                    ((1.0 - frac) * (hist as f32)).round() as i32;
                                if let Ok(mut t) = this.term.lock() {
                                    t.scroll_display(Scroll::Bottom);
                                    if desired_offset > 0 {
                                        t.scroll_display(Scroll::Delta(desired_offset));
                                    }
                                }
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(gpui::relative(top_frac))
                                .left_0()
                                .right_0()
                                .h(gpui::relative(thumb_frac))
                                .rounded_full()
                                .bg(theme::border_subtle())
                                .hover(|s| s.bg(theme::accent_mint())),
                        ),
                )
            })
            // Floating scroll-to-bottom button when scrolled up in history
            .when(display_offset_now > 0, |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("scroll-bottom-{}", self.session_id)))
                        .absolute()
                        .bottom(px(12.0))
                        .right(px(14.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded_full()
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .hover(|s| s.bg(theme::bg_hover()).border_color(theme::accent_mint()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_xs()
                        .text_color(theme::text_primary())
                        .child(crate::icons::icon(
                            crate::icons::Icon::ArrowDown,
                            12.0,
                            theme::accent_mint(),
                        ))
                        .child("返回底部")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if let Ok(mut t) = this.term.lock() {
                                    t.scroll_display(Scroll::Bottom);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                )
            })
            // Floating right-click context menu
            .when_some(self.context_menu, |el, pos| {
                use crate::icons::{icon, Icon};
                let b = self.last_bounds;
                let menu_w: f32 = 220.0;
                let menu_h: f32 = 300.0;
                let (rel_x, rel_y) =
                    if f32::from(b.size.width) > 1.0 && f32::from(b.size.height) > 1.0 {
                        let max_x = (f32::from(b.size.width) - menu_w - 8.0).max(8.0);
                        let max_y = (f32::from(b.size.height) - menu_h - 8.0).max(8.0);
                        (
                            f32::from(pos.x - b.origin.x).clamp(8.0, max_x),
                            f32::from(pos.y - b.origin.y).clamp(8.0, max_y),
                        )
                    } else {
                        (f32::from(pos.x).max(8.0), f32::from(pos.y).max(8.0))
                    };
                let host_ip = self.host_ip.clone();
                let is_file_proto = !self.is_local
                    && matches!(
                        self.protocol,
                        Protocol::Ssh | Protocol::Ftp | Protocol::Ftps | Protocol::FtpsImplicit
                    );
                type TermMenuAction =
                    Box<dyn Fn(&mut TerminalPaneView, &mut Window, &mut Context<TerminalPaneView>)>;
                let menu_item = |id: &'static str,
                                 ic: Icon,
                                 label: &'static str,
                                 shortcut: &'static str,
                                 action: TermMenuAction,
                                 cx: &mut Context<TerminalPaneView>| {
                    div()
                        .id(SharedString::from(id))
                        .h(px(26.0))
                        .px(px(8.0))
                        .rounded(px(5.0))
                        .hover(|s| s.bg(theme::bg_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .text_size(px(12.0))
                        .text_color(theme::text_primary())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon(ic, 13.0, theme::text_secondary()))
                                .child(label),
                        )
                        .when(!shortcut.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme::text_muted())
                                    .child(shortcut),
                            )
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.context_menu = None;
                                action(this, window, cx);
                                cx.notify();
                            }),
                        )
                };
                el.child(
                    div()
                        .id(SharedString::from(format!("term-ctx-bd-{}", self.session_id)))
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.context_menu = None;
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                this.context_menu = Some(ev.position);
                                cx.notify();
                                cx.stop_propagation();
                            }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("term-ctx-{}", self.session_id)))
                                .absolute()
                                .left(px(rel_x))
                                .top(px(rel_y))
                                .w(px(menu_w))
                                .p(px(6.0))
                                .rounded(px(8.0))
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(menu_item(
                                    "tctx-copy",
                                    Icon::Copy,
                                    crate::i18n::tr("复制", "Copy"),
                                    "Ctrl+Shift+C",
                                    Box::new(|this, _, _| this.copy_selection()),
                                    cx,
                                ))
                                .when_some(host_ip, |el, ip| {
                                    el.child(menu_item(
                                        "tctx-copy-ip",
                                        Icon::Copy,
                                        crate::i18n::tr("复制主机地址", "Copy Host"),
                                        "",
                                        Box::new(move |_, _, _| {
                                            crate::clipboard::write_text(&ip);
                                        }),
                                        cx,
                                    ))
                                })
                                .child(menu_item(
                                    "tctx-paste",
                                    Icon::CopyPlus,
                                    crate::i18n::tr("粘贴", "Paste"),
                                    "Ctrl+Shift+V",
                                    Box::new(|this, _, _| this.paste_from_clipboard()),
                                    cx,
                                ))
                                .child(menu_item(
                                    "tctx-selall",
                                    Icon::ListDetails,
                                    crate::i18n::tr("全选", "Select All"),
                                    "Ctrl+Shift+A",
                                    Box::new(|this, _, cx| this.select_all(cx)),
                                    cx,
                                ))
                                .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                                .child(menu_item(
                                    "tctx-find",
                                    Icon::Search,
                                    crate::i18n::tr("查找...", "Find..."),
                                    "Ctrl+Shift+F",
                                    Box::new(|this, _, _| {
                                        this.search_open = !this.search_open;
                                    }),
                                    cx,
                                ))
                                .child(menu_item(
                                    "tctx-clear",
                                    Icon::Trash,
                                    crate::i18n::tr("清屏", "Clear Screen"),
                                    "Ctrl+Shift+K",
                                    Box::new(|this, _, cx| this.clear_screen(cx)),
                                    cx,
                                ))
                                .when(is_file_proto, |el| {
                                    el.child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                                        .child(menu_item(
                                            "tctx-sftp",
                                            Icon::Folder,
                                            crate::i18n::tr("打开文件传输", "Open SFTP"),
                                            "",
                                            Box::new(|this, _, cx| {
                                                cx.emit(TerminalPaneEvent::OpenSftp(
                                                    this.session_id.clone(),
                                                ));
                                            }),
                                            cx,
                                        ))
                                })
                                .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                                .child(menu_item(
                                    "tctx-reconnect",
                                    Icon::Refresh,
                                    crate::i18n::tr("重新连接", "Reconnect"),
                                    "",
                                    Box::new(|this, _, cx| {
                                        cx.emit(TerminalPaneEvent::Reconnect(
                                            this.session_id.clone(),
                                        ));
                                    }),
                                    cx,
                                ))
                                .child(menu_item(
                                    "tctx-disconnect",
                                    Icon::Plug,
                                    crate::i18n::tr("断开连接", "Disconnect"),
                                    "",
                                    Box::new(|this, _, cx| {
                                        cx.emit(TerminalPaneEvent::Disconnect(
                                            this.session_id.clone(),
                                        ));
                                    }),
                                    cx,
                                )),
                        ),
                )
            })
    }
}
