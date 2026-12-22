use crate::bridge::AppBridge;
use crate::theme;
use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TermPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config as TermConfig, Term};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, NamedColor, Processor};
use allterm_core::sessions::{Input, JumpAuth, Sink};
use allterm_core::store::{encrypt, decrypt, Profile, Protocol};
use gpui::{
    canvas, div, fill, point, prelude::*, px, rgb, size, Bounds, Context, FocusHandle, Font,
    FontFeatures, FontStyle, FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent, SharedString, TextRun, Window,
};
use serde_json::Value;
use std::collections::HashMap;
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
    let cell_h = (font_size * 1.36).round().max(14.0);
    (font_size, cell_w, cell_h)
}

#[derive(Clone, Default)]
pub struct NullEventListener;
impl EventListener for NullEventListener {
    fn send_event(&self, _event: TermEvent) {}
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

#[derive(Clone, Default)]
pub struct OpenCredentials {
    pub password: String,
    pub passphrase: String,
    pub remember: bool,
    pub jump_auth: HashMap<String, JumpAuth>,
    pub deferred: bool,
}

pub struct TerminalPaneView {
    pub session_id: String,
    pub profile_id: Option<String>,
    pub name: String,
    pub protocol: Protocol,
    pub status: SessionStatus,
    pub error_message: Option<String>,
    pub bridge: Arc<AppBridge>,
    pub focus_handle: FocusHandle,
    term: Arc<Mutex<Term<NullEventListener>>>,
    processor: Processor,
    cols: u16,
    rows: u16,
    pub search_open: bool,
    pub search_query: String,
    pub auth_challenge: Option<Value>,
    selecting: bool,
    last_bounds: Bounds<Pixels>,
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
        let term = Arc::new(Mutex::new(Term::new(
            config,
            &TermSize {
                cols: cols as usize,
                lines: rows as usize,
            },
            NullEventListener,
        )));

        let name = profile
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| {
                let prefs = bridge.core.store.read().preferences;
                match prefs.shell.as_str() {
                    "pwsh" => "PowerShell 7".into(),
                    "cmd" => "Command Prompt".into(),
                    _ => "PowerShell".into(),
                }
            });
        let protocol = profile.as_ref().map(|p| p.protocol).unwrap_or(Protocol::Ssh);
        let profile_id = profile.as_ref().map(|p| p.id.clone());

        let mut view = Self {
            session_id: session_id.clone(),
            profile_id,
            name,
            protocol,
            status: if creds.deferred {
                SessionStatus::Closed
            } else {
                SessionStatus::Connecting
            },
            error_message: None,
            bridge: bridge.clone(),
            focus_handle: cx.focus_handle(),
            term,
            processor: Processor::new(),
            cols,
            rows,
            search_open: false,
            search_query: String::new(),
            auth_challenge: None,
            selecting: false,
            last_bounds: Bounds::default(),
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

            let res = bridge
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
                .await;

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

    pub fn feed_bytes(&mut self, bytes: &[u8]) {
        if let Ok(mut term) = self.term.lock() {
            self.processor.advance(&mut *term, bytes);
        }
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

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        // Let workbench-level global shortcuts bubble up to AllTermApp
        if ks.modifiers.control && !ks.modifiers.alt {
            if !ks.modifiers.shift
                && (ks.key.eq_ignore_ascii_case("k")
                    || ks.key.eq_ignore_ascii_case("b")
                    || ks.key == ",")
            {
                return;
            }
            if ks.modifiers.shift && ks.key.eq_ignore_ascii_case("t") {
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
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        if let Ok(text) = cb.get_text() {
                            self.write_input(&text);
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                "c" | "C" => {
                    if let Ok(term) = self.term.lock() {
                        if let Some(sel) = term.selection_to_string() {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                let _ = cb.set_text(sel);
                            }
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        if self.search_open {
            if ks.key == "escape" {
                self.search_open = false;
                cx.notify();
            } else if crate::clipboard::handle_single_line_key(&mut self.search_query, ks, false) {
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
                "space" => Some(" ".into()),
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
                _ => ks.key_char.clone(),
            }
        };

        if let Some(data) = seq {
            self.write_input(&data);
            cx.stop_propagation();
        }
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

impl Render for TerminalPaneView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let term = self.term.clone();
        let search_query = self.search_query.clone();
        let search_open = self.search_open;
        let entity = cx.entity().clone();

        let mono_font = Font {
            family: SharedString::from("Consolas"),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };

        div()
            .id(SharedString::from(format!("term-{}", self.session_id)))
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg_base())
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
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
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                if !this.selecting {
                    return;
                }
                if let Some(pt) = this.pixel_to_term_point(ev.position) {
                    if let Ok(mut t) = this.term.lock() {
                        if let Some(sel) = t.selection.as_mut() {
                            sel.update(pt, Side::Right);
                        }
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(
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
                                .when(!search_query.is_empty(), |el| el.child(search_query.clone()))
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
                div().flex_1().w_full().p(px(6.0)).child(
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

                            let mut line_cells: HashMap<i32, Vec<(usize, char, Hsla, Hsla)>> =
                                HashMap::new();
                            for indexed in content.display_iter {
                                let row = indexed.point.line.0 + display_offset;
                                if row < 0 {
                                    continue;
                                }
                                let col = indexed.point.column.0;
                                let is_sel = selection.is_some_and(|s| s.contains_cell(&indexed, cursor_point, alacritty_terminal::vte::ansi::CursorShape::Block));
                                let fg = ansi_to_hsla(indexed.fg, true);
                                let bg = if is_sel {
                                    rgb(0x31564e).into()
                                } else {
                                    ansi_to_hsla(indexed.bg, false)
                                };
                                line_cells
                                    .entry(row)
                                    .or_default()
                                    .push((col, indexed.c, fg, bg));
                            }

                            let query_lower = search_query.to_lowercase();

                            for (row, cells) in line_cells {
                                let y = bounds.origin.y + cell_h * (row as f32);
                                if y + cell_h > bounds.origin.y + bounds.size.height {
                                    continue;
                                }
                                let mut row_str = String::with_capacity(cells.len());
                                let mut runs: Vec<TextRun> = Vec::with_capacity(8);

                                // Merge contiguous background quads & TextRuns with identical styles.
                                let mut run_fg: Option<Hsla> = None;
                                let mut run_len = 0_usize;

                                for &(col, ch, fg, bg) in &cells {
                                    let c = if ch == '\0' { ' ' } else { ch };
                                    row_str.push(c);
                                    let char_bytes = c.len_utf8();

                                    if bg != theme::bg_base() {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(
                                                    bounds.origin.x + cell_w * (col as f32),
                                                    y,
                                                ),
                                                size(cell_w, cell_h),
                                            ),
                                            bg,
                                        ));
                                    }

                                    if run_fg == Some(fg) {
                                        run_len += char_bytes;
                                    } else {
                                        if let Some(prev_fg) = run_fg {
                                            runs.push(TextRun {
                                                len: run_len,
                                                font: mono_font.clone(),
                                                color: prev_fg,
                                                background_color: None,
                                                underline: None,
                                                strikethrough: None,
                                            });
                                        }
                                        run_fg = Some(fg);
                                        run_len = char_bytes;
                                    }
                                }
                                if let Some(prev_fg) = run_fg {
                                    runs.push(TextRun {
                                        len: run_len,
                                        font: mono_font.clone(),
                                        color: prev_fg,
                                        background_color: None,
                                        underline: None,
                                        strikethrough: None,
                                    });
                                }

                                if !query_lower.is_empty() {
                                    if let Some(match_idx) =
                                        row_str.to_lowercase().find(&query_lower)
                                    {
                                        let match_chars = query_lower.chars().count();
                                        let start_col = row_str[..match_idx].chars().count();
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(
                                                    bounds.origin.x
                                                        + cell_w * (start_col as f32),
                                                    y,
                                                ),
                                                size(cell_w * (match_chars as f32), cell_h),
                                            ),
                                            rgb(0x4a3d18),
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

                            let c_row = cursor_point.line.0 + display_offset;
                            if c_row >= 0 {
                                let cx_pos = bounds.origin.x
                                    + cell_w * (cursor_point.column.0 as f32);
                                let cy_pos = bounds.origin.y + cell_h * (c_row as f32);
                                if cy_pos + cell_h <= bounds.origin.y + bounds.size.height {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(cx_pos, cy_pos),
                                            size(px(2.5), cell_h),
                                        ),
                                        theme::accent_mint(),
                                    ));
                                }
                            }
                        },
                    )
                    .size_full(),
                ),
            )
    }
}
