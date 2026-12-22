use crate::clipboard;
use crate::theme;
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, Bounds, Context, FocusHandle, Font,
    FontFeatures, FontStyle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ShapedLine, SharedString, TextRun, Window,
};
use std::ops::Range;

type SubmitCallback = Box<dyn Fn(&str, &mut Window, &mut gpui::App)>;
type ChangeCallback = Box<dyn Fn(&str, &mut gpui::App)>;

/// Browser-grade single-line text input entity supporting:
/// - Mouse click caret placement (`ShapedLine::closest_index_for_x`)
/// - Mouse drag range selection, double-click word select, triple-click select all
/// - `Ctrl+A`, `Shift+Left/Right/Home/End`, `Ctrl+Left/Right` word jump
/// - `Ctrl+C`, `Ctrl+X`, `Ctrl+V`, `Shift+Insert`, `Backspace`, `Delete`
/// - Full UTF-8 / CJK character boundary safety and password masking
pub struct TextInput {
    pub text: String,
    pub placeholder: SharedString,
    pub masked: bool,
    pub cursor: usize,
    pub selection_anchor: Option<usize>,
    pub selecting: bool,
    pub focus_handle: FocusHandle,
    last_text_origin_x: f32,
    last_shaped: Option<ShapedLine>,
    on_submit: Option<SubmitCallback>,
    on_change: Option<ChangeCallback>,
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            placeholder: SharedString::from(""),
            masked: false,
            cursor: 0,
            selection_anchor: None,
            selecting: false,
            focus_handle: cx.focus_handle(),
            last_text_origin_x: 0.0,
            last_shaped: None,
            on_submit: None,
            on_change: None,
        }
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn with_masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self.cursor = self.text.len();
        self.selection_anchor = None;
        self
    }

    #[allow(dead_code)]
    pub fn on_submit(
        mut self,
        cb: impl Fn(&str, &mut Window, &mut gpui::App) + 'static,
    ) -> Self {
        self.on_submit = Some(Box::new(cb));
        self
    }

    #[allow(dead_code)]
    pub fn on_change(mut self, cb: impl Fn(&str, &mut gpui::App) + 'static) -> Self {
        self.on_change = Some(Box::new(cb));
        self
    }

    #[allow(dead_code)]
    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.selection_anchor = None;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.text.clear();
        self.cursor = 0;
        self.selection_anchor = None;
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selected_range(&self) -> Option<Range<usize>> {
        let anchor = self.selection_anchor?;
        if anchor == self.cursor {
            return None;
        }
        let a = anchor.min(self.cursor).min(self.text.len());
        let b = anchor.max(self.cursor).min(self.text.len());
        Some(a..b)
    }

    pub fn select_all(&mut self) {
        if self.text.is_empty() {
            self.selection_anchor = None;
            self.cursor = 0;
        } else {
            self.selection_anchor = Some(0);
            self.cursor = self.text.len();
        }
    }

    pub fn replace_selection(&mut self, replacement: &str) {
        if let Some(range) = self.selected_range() {
            self.text.replace_range(range.clone(), replacement);
            self.cursor = range.start + replacement.len();
            self.selection_anchor = None;
        } else {
            let idx = clamp_to_char_boundary(&self.text, self.cursor);
            self.text.insert_str(idx, replacement);
            self.cursor = idx + replacement.len();
        }
    }

    pub fn delete_backward(&mut self) -> bool {
        if let Some(range) = self.selected_range() {
            self.text.replace_range(range.clone(), "");
            self.cursor = range.start;
            self.selection_anchor = None;
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = prev_char_boundary(&self.text, self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        if let Some(range) = self.selected_range() {
            self.text.replace_range(range.clone(), "");
            self.cursor = range.start;
            self.selection_anchor = None;
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = next_char_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        true
    }

    pub fn move_cursor(&mut self, next: usize, extend_selection: bool) {
        let clamped = clamp_to_char_boundary(&self.text, next);
        if extend_selection {
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(self.cursor);
            }
        } else {
            self.selection_anchor = None;
        }
        self.cursor = clamped;
    }

    pub fn select_word_at(&mut self, byte_idx: usize) {
        let idx = clamp_to_char_boundary(&self.text, byte_idx);
        let (start, end) = word_bounds_at(&self.text, idx);
        self.selection_anchor = (start != end).then_some(start);
        self.cursor = end;
    }

    fn display_text(&self) -> String {
        if self.masked {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        }
    }

    /// Map a logical UTF-8 byte offset in `self.text` to a display byte offset.
    fn logical_to_display_offset(&self, logical_idx: usize) -> usize {
        if !self.masked {
            return logical_idx.min(self.text.len());
        }
        let chars_before = self.text[..clamp_to_char_boundary(&self.text, logical_idx)]
            .chars()
            .count();
        chars_before * '•'.len_utf8()
    }

    /// Map a display byte offset back to a logical UTF-8 byte offset in `self.text`.
    fn display_to_logical_offset(&self, display_idx: usize) -> usize {
        if !self.masked {
            return clamp_to_char_boundary(&self.text, display_idx);
        }
        let bullet_len = '•'.len_utf8();
        let char_pos = display_idx / bullet_len;
        self.text
            .char_indices()
            .nth(char_pos)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    fn index_for_mouse_x(&self, mouse_x: Pixels) -> usize {
        let Some(shaped) = self.last_shaped.as_ref() else {
            return self.text.len();
        };
        let rel_x = px((f32::from(mouse_x) - self.last_text_origin_x).max(0.0));
        let display_idx = shaped.closest_index_for_x(rel_x);
        self.display_to_logical_offset(display_idx)
    }

    fn notify_change(&self, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_change.as_ref() {
            let val = self.text.clone();
            cb(&val, cx);
        }
    }

    fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        // Let Escape bubble up so modals / search bars can close cleanly.
        if ks.key == "escape" {
            return;
        }
        if ks.key == "enter" {
            if let Some(cb) = self.on_submit.as_ref() {
                let val = self.text.clone();
                cb(&val, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" {
            // Allow Tab to bubble to forms if desired
            return;
        }

        if clipboard::is_select_all_keystroke(ks) {
            self.select_all();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if clipboard::is_copy_keystroke(ks) {
            if !self.masked {
                let slice = self
                    .selected_range()
                    .map(|r| &self.text[r])
                    .unwrap_or(&self.text);
                if !slice.is_empty() {
                    clipboard::write_text(slice);
                }
            }
            cx.stop_propagation();
            return;
        }
        if clipboard::is_cut_keystroke(ks) {
            if !self.masked {
                if let Some(range) = self.selected_range() {
                    let cut = self.text[range.clone()].to_string();
                    if clipboard::write_text(&cut) {
                        self.text.replace_range(range.clone(), "");
                        self.cursor = range.start;
                        self.selection_anchor = None;
                        self.notify_change(cx);
                        cx.notify();
                    }
                } else if !self.text.is_empty() && clipboard::write_text(&self.text) {
                    self.text.clear();
                    self.cursor = 0;
                    self.selection_anchor = None;
                    self.notify_change(cx);
                    cx.notify();
                }
            }
            cx.stop_propagation();
            return;
        }
        if clipboard::is_paste_keystroke(ks) {
            if let Some(raw) = clipboard::read_text() {
                let clean = clipboard::sanitize_single_line(&raw);
                if !clean.is_empty() || self.selected_range().is_some() {
                    self.replace_selection(&clean);
                    self.notify_change(cx);
                    cx.notify();
                }
            }
            cx.stop_propagation();
            return;
        }

        let shift = ks.modifiers.shift;
        let ctrl = ks.modifiers.control;
        match ks.key.as_str() {
            "left" => {
                let target = if ctrl {
                    prev_word_boundary(&self.text, self.cursor)
                } else if !shift {
                    if let Some(r) = self.selected_range() {
                        r.start
                    } else {
                        prev_char_boundary(&self.text, self.cursor)
                    }
                } else {
                    prev_char_boundary(&self.text, self.cursor)
                };
                self.move_cursor(target, shift);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            "right" => {
                let target = if ctrl {
                    next_word_boundary(&self.text, self.cursor)
                } else if !shift {
                    if let Some(r) = self.selected_range() {
                        r.end
                    } else {
                        next_char_boundary(&self.text, self.cursor)
                    }
                } else {
                    next_char_boundary(&self.text, self.cursor)
                };
                self.move_cursor(target, shift);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            "home" => {
                self.move_cursor(0, shift);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            "end" => {
                self.move_cursor(self.text.len(), shift);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            "backspace" => {
                if ctrl {
                    if self.selected_range().is_some() {
                        self.delete_backward();
                    } else {
                        let prev = prev_word_boundary(&self.text, self.cursor);
                        self.text.replace_range(prev..self.cursor, "");
                        self.cursor = prev;
                        self.selection_anchor = None;
                    }
                    self.notify_change(cx);
                    cx.notify();
                } else if self.delete_backward() {
                    self.notify_change(cx);
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
            "delete" => {
                if self.delete_forward() {
                    self.notify_change(cx);
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
            _ => {}
        }

        if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
            if let Some(ch) = &ks.key_char {
                let clean: String = ch.chars().filter(|c| !c.is_control()).collect();
                if !clean.is_empty() {
                    self.replace_selection(&clean);
                    self.notify_change(cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let display = self.display_text();
        let show_placeholder = display.is_empty();
        let render_str = if show_placeholder {
            self.placeholder.clone()
        } else {
            SharedString::from(display)
        };
        let render_str_paint = render_str.clone();
        let fg_color = if show_placeholder {
            theme::text_muted()
        } else {
            theme::text_primary()
        };
        let font_px = theme::ui_font_px();
        let sel_range = self.selected_range().map(|r| {
            self.logical_to_display_offset(r.start)..self.logical_to_display_offset(r.end)
        });
        let cursor_display = self.logical_to_display_offset(self.cursor);
        let entity = cx.entity().clone();

        div()
            .id(SharedString::from(format!(
                "ti-{}",
                cx.entity_id().as_u64()
            )))
            .track_focus(&self.focus_handle)
            .w_full()
            .h(px(32.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .bg(theme::bg_base())
            .border_1()
            .border_color(if is_focused {
                theme::accent_mint()
            } else {
                theme::border_subtle()
            })
            .flex()
            .items_center()
            .cursor_text()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus_handle, cx);
                    let idx = this.index_for_mouse_x(ev.position.x);
                    if ev.click_count >= 3 {
                        this.select_all();
                        this.selecting = false;
                    } else if ev.click_count == 2 {
                        this.select_word_at(idx);
                        this.selecting = false;
                    } else {
                        this.move_cursor(idx, ev.modifiers.shift);
                        this.selecting = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                if !this.selecting {
                    return;
                }
                let idx = this.index_for_mouse_x(ev.position.x);
                if idx != this.cursor {
                    if this.selection_anchor.is_none() {
                        this.selection_anchor = Some(this.cursor);
                    }
                    this.cursor = idx;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, _cx| {
                    this.selecting = false;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, _cx| {
                    this.selecting = false;
                }),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let font = Font {
                            family: SharedString::from("Microsoft YaHei UI"),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: FontWeight::NORMAL,
                            style: FontStyle::Normal,
                        };
                        let run = TextRun {
                            len: render_str.len(),
                            font,
                            color: fg_color,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let shaped = window.text_system().shape_line(
                            render_str.clone(),
                            px(font_px),
                            &[run],
                            None,
                        );
                        let origin_x = f32::from(bounds.origin.x);
                        let shaped_clone = shaped.clone();
                        entity.update(cx, |view, _| {
                            view.last_text_origin_x = origin_x;
                            view.last_shaped = if show_placeholder {
                                None
                            } else {
                                Some(shaped_clone)
                            };
                        });
                        shaped
                    },
                    move |bounds: Bounds<Pixels>, shaped: ShapedLine, window, cx| {
                        let line_h = px(font_px + 4.0);
                        let text_y = bounds.origin.y + (bounds.size.height - line_h) / 2.0;

                        // Selection highlight quad
                        if !show_placeholder && is_focused {
                            if let Some(ref range) = sel_range {
                                let x0 = shaped.x_for_index(range.start);
                                let x1 = shaped.x_for_index(range.end);
                                let left = bounds.origin.x + x0.min(x1);
                                let width = (x1 - x0).abs().max(px(2.0));
                                window.paint_quad(fill(
                                    Bounds::new(point(left, text_y), size(width, line_h)),
                                    theme::accent_subtle(),
                                ));
                            }
                        }

                        // Text
                        if !render_str_paint.is_empty() {
                            let _ = shaped.paint(
                                point(bounds.origin.x, text_y),
                                line_h,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                        }

                        // Vertical caret
                        if is_focused {
                            let caret_x = if show_placeholder {
                                bounds.origin.x
                            } else {
                                bounds.origin.x + shaped.x_for_index(cursor_display)
                            };
                            window.paint_quad(fill(
                                Bounds::new(point(caret_x, text_y), size(px(1.5), line_h)),
                                theme::accent_mint(),
                            ));
                        }
                    },
                )
                .size_full(),
            )
    }
}

fn clamp_to_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let idx = clamp_to_char_boundary(s, idx);
    s[..idx]
        .char_indices()
        .next_back()
        .map(|(i, _)| i)
        .unwrap_or(0)
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let idx = clamp_to_char_boundary(s, idx);
    s[idx..]
        .char_indices()
        .nth(1)
        .map(|(off, _)| idx + off)
        .unwrap_or(s.len())
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

fn word_bounds_at(s: &str, idx: usize) -> (usize, usize) {
    if s.is_empty() {
        return (0, 0);
    }
    let idx = clamp_to_char_boundary(s, idx);
    let mut start = idx;
    for (i, c) in s[..idx].char_indices().rev() {
        if is_word_char(c) {
            start = i;
        } else {
            break;
        }
    }
    let mut end = idx;
    for (off, c) in s[idx..].char_indices() {
        if is_word_char(c) {
            end = idx + off + c.len_utf8();
        } else {
            break;
        }
    }
    (start, end)
}

fn prev_word_boundary(s: &str, idx: usize) -> usize {
    let mut i = clamp_to_char_boundary(s, idx);
    while i > 0 {
        let p = prev_char_boundary(s, i);
        let ch = s[p..i].chars().next().unwrap_or(' ');
        if !ch.is_whitespace() {
            break;
        }
        i = p;
    }
    while i > 0 {
        let p = prev_char_boundary(s, i);
        let ch = s[p..i].chars().next().unwrap_or(' ');
        if !is_word_char(ch) {
            break;
        }
        i = p;
    }
    i
}

fn next_word_boundary(s: &str, idx: usize) -> usize {
    let mut i = clamp_to_char_boundary(s, idx);
    while i < s.len() {
        let n = next_char_boundary(s, i);
        let ch = s[i..n].chars().next().unwrap_or(' ');
        if !is_word_char(ch) {
            break;
        }
        i = n;
    }
    while i < s.len() {
        let n = next_char_boundary(s, i);
        let ch = s[i..n].chars().next().unwrap_or(' ');
        if !ch.is_whitespace() {
            break;
        }
        i = n;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_boundaries_and_word_selection_work() {
        let s = "hello 世界 test-123";
        assert_eq!(word_bounds_at(s, 2), (0, 5));
        assert_eq!(word_bounds_at(s, 14), (13, s.len()));
        assert_eq!(prev_char_boundary("你好a", "你好a".len()), "你好".len());
        assert_eq!(next_char_boundary("你好a", 0), "你".len());
        assert_eq!(prev_word_boundary(s, s.len()), 13);
        assert_eq!(next_word_boundary(s, 0), 6);
    }
}
