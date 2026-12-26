use crate::i18n::tr;
use crate::icons::{icon, Icon};
use crate::theme;
use crate::tooltip::{tip, tip_key};
use allterm_core::webdav::SyncStatus;
use gpui::{div, prelude::*, px, Hsla, MouseButton, MouseDownEvent, SharedString, Window};
use std::time::{SystemTime, UNIX_EPOCH};

/// Configuration for an activity rail icon button (avoids >7 function args).
pub struct RailBtnProps<'a> {
    pub id: &'a str,
    pub kind: Icon,
    pub label: &'a str,
    pub tooltip_text: &'static str,
    pub shortcut: Option<&'static str>,
    pub active: bool,
    pub show_label: bool,
}

/// Flat activity rail icon button following `02-ui-design-system.md`:
/// Uses full-row rounded background fill (`6px`) for active state — no Web-style left vertical bar.
pub fn rail_icon_btn(
    props: RailBtnProps<'_>,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let fg = if props.active {
        theme::accent_mint()
    } else {
        theme::text_muted()
    };
    let el = div()
        .id(SharedString::from(format!("rail-{}", props.id)))
        .w(px(if props.show_label { 46.0 } else { 36.0 }))
        .h(px(if props.show_label { 44.0 } else { 36.0 }))
        .rounded(px(8.0))
        .cursor_pointer()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .bg(if props.active {
            theme::accent_subtle()
        } else {
            theme::bg_surface()
        })
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .child(icon(props.kind, 18.0, fg))
        .when(props.show_label, |el| {
            el.child(
                div()
                    .text_size(px(11.0))
                    .text_color(fg)
                    .child(props.label.to_string()),
            )
        })
        .on_mouse_down(MouseButton::Left, on_click);
    match props.shortcut {
        Some(sc) => el.tooltip(tip_key(props.tooltip_text, sc)),
        None => el.tooltip(tip(props.tooltip_text)),
    }
}

pub fn ctx_menu_item(
    id: &str,
    kind: Icon,
    label: &str,
    color: Hsla,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id.to_string()))
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(8.0))
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .text_color(color)
        .child(icon(kind, 13.0, color))
        .child(label.to_string())
        .on_mouse_down(MouseButton::Left, on_click)
}

pub fn setting_row(label: &str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .min_h(px(32.0))
        .child(
            div()
                .text_color(theme::text_secondary())
                .child(label.to_string()),
        )
        .child(control)
}

pub fn setting_pill(
    id: &str,
    label: &str,
    active: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id.to_string()))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .bg(if active {
            theme::accent_mint()
        } else {
            theme::bg_base()
        })
        .hover(|s| {
            if active {
                s.opacity(0.92)
            } else {
                s.bg(theme::bg_hover())
            }
        })
        .active(|s| s.bg(theme::bg_active()))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        })
        .text_color(if active {
            theme::bg_base()
        } else {
            theme::text_primary()
        })
        .child(label.to_string())
        .on_mouse_down(MouseButton::Left, on_click)
}

/// Crisp vertical text input caret shown in focused text inputs.
pub fn input_caret() -> impl IntoElement {
    div()
        .w(px(1.5))
        .h(px(theme::ui_font_px() + 1.0))
        .rounded(px(1.0))
        .bg(theme::accent_mint())
        .flex_shrink_0()
}

pub fn form_field(
    label: &str,
    value: &str,
    focused: bool,
    on_focus: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    form_field_err(label, value, focused, None, on_focus)
}

pub fn form_field_err(
    label: &str,
    value: &str,
    focused: bool,
    error: Option<&str>,
    on_focus: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    form_field_state(label, value, focused, false, error, on_focus)
}

pub fn form_field_state(
    label: &str,
    value: &str,
    focused: bool,
    selected_all: bool,
    error: Option<&str>,
    on_focus: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let has_err = error.is_some();
    div()
        .id(SharedString::from(format!("field-{label}")))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .cursor_text()
        .on_mouse_down(MouseButton::Left, on_focus)
        .child(
            div()
                .text_size(px(theme::ui_font_sm_px()))
                .text_color(theme::text_secondary())
                .child(label.to_string()),
        )
        .child(
            div()
                .min_h(px(32.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(if has_err {
                    theme::status_crit()
                } else if focused {
                    theme::accent_mint()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .items_center()
                .gap(px(1.0))
                .text_size(px(theme::ui_font_px()))
                .text_color(theme::text_primary())
                .when(!value.is_empty(), |el| {
                    if focused && selected_all {
                        el.child(
                            div()
                                .px(px(2.0))
                                .rounded(px(3.0))
                                .bg(theme::accent_subtle())
                                .child(value.to_string()),
                        )
                    } else {
                        el.child(value.to_string())
                    }
                })
                .when(focused, |el| el.child(input_caret()))
                .when(value.is_empty() && !focused, |el| el.child(" ")),
        )
        .when_some(error.map(|s| s.to_string()), |el, err| {
            el.child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme::status_crit())
                    .child(err),
            )
        })
}

#[allow(dead_code)]
pub fn modal_backdrop(
    title: &str,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    body: impl IntoElement,
) -> impl IntoElement {
    modal_backdrop_sized(title, 520.0, None, on_close, body)
}

pub fn modal_backdrop_sized(
    title: &str,
    width: f32,
    height: Option<f32>,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    body: impl IntoElement,
) -> impl IntoElement {
    div()
        .id("modal-overlay")
        .absolute()
        .inset_0()
        .occlude()
        .bg(theme::modal_backdrop())
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .id("modal-card")
                .w(px(width))
                .when_some(height, |el, h| el.h(px(h)))
                .max_h(gpui::relative(0.9))
                .p(px(16.0))
                .rounded(px(8.0))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(12.0))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_shrink_0()
                        .child(
                            div()
                                .text_size(px(theme::ui_font_title_px()))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .id("modal-close")
                                .p(px(4.0))
                                .rounded(px(6.0))
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active()))
                                .cursor_pointer()
                                .tooltip(tip(tr("关闭 (Esc)", "Close (Esc)")))
                                .child(icon(Icon::Close, 14.0, theme::text_muted()))
                                .on_mouse_down(MouseButton::Left, on_close),
                        ),
                )
                .child(body),
        )
}

/// Restrained flat multi-protocol sync badge for the bottom-left status bar.
pub fn sync_badge(
    status: &SyncStatus,
    provider_label: &str,
    is_configured: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let (dot_color, label, tooltip_msg): (Hsla, String, &'static str) = match status {
        SyncStatus::Syncing => (
            theme::accent_blue(),
            format!("{provider_label}: {}", tr("正在上传...", "Syncing...")),
            tr("正在同步配置到云端", "Syncing configuration to cloud"),
        ),
        SyncStatus::Synced { timestamp_secs, .. } => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(*timestamp_secs);
            let mins = now.saturating_sub(*timestamp_secs) / 60;
            let ago = if mins == 0 {
                tr("刚刚", "just now").to_string()
            } else {
                format!("{mins}m")
            };
            (
                theme::status_ok(),
                format!("{provider_label}: {} · {ago}", tr("已同步", "Synced")),
                tr("点击打开云同步设置", "Click to open Cloud Sync settings"),
            )
        }
        SyncStatus::Pending(n) => (
            theme::status_warn(),
            format!("{provider_label}: {} ({n})", tr("待同步", "Pending")),
            tr("有本地变更等待自动上传", "Local changes queued for auto-upload"),
        ),
        SyncStatus::Error(_) => (
            theme::status_crit(),
            format!("{provider_label}: {}", tr("同步失败", "Sync Failed")),
            tr("同步失败或冲突，点击查看设置", "Sync failed or conflicted, click to inspect"),
        ),
        SyncStatus::Idle => (
            theme::text_muted(),
            if is_configured {
                format!("{provider_label}: {}", tr("已就绪", "Ready"))
            } else {
                format!("{provider_label}: {}", tr("未配置", "Off"))
            },
            tr("点击配置或立即同步", "Click to configure or sync now"),
        ),
    };

    div()
        .id("sb-sync-badge")
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .hover(|s| s.bg(theme::bg_hover()))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(4.0))
        .tooltip(tip(tooltip_msg))
        .child(div().w(px(6.0)).h(px(6.0)).rounded(px(99.0)).bg(dot_color))
        .child(label)
        .on_mouse_down(MouseButton::Left, on_click)
}

/// Sleek, always-accessible vertical scrollbar overlay bound to a `gpui::ScrollHandle`.
/// Automatically hides when content fits inside the viewport; supports click-to-jump.
pub fn render_vertical_scrollbar(
    id: &'static str,
    scroll_handle: &gpui::ScrollHandle,
) -> impl IntoElement {
    let sh = scroll_handle.clone();
    let bounds = scroll_handle.bounds();
    let max_off = scroll_handle.max_offset().y;
    let cur_y = (-scroll_handle.offset().y).max(gpui::px(0.0));
    let view_h = f32::from(bounds.size.height).max(0.0);
    let max_f = f32::from(max_off).max(0.0);
    let show = max_f > 2.0 && view_h > 20.0;

    let ratio = if max_f > 0.0 {
        (view_h / (view_h + max_f)).clamp(0.12, 1.0)
    } else {
        1.0
    };
    let thumb_h = (view_h * ratio).max(24.0);
    let travel = (view_h - thumb_h).max(0.0);
    let thumb_y = if max_f > 0.0 {
        (f32::from(cur_y) / max_f).clamp(0.0, 1.0) * travel
    } else {
        0.0
    };

    div()
        .id(SharedString::from(id))
        .when(!show, |el| el.opacity(0.0))
        .when(show, |el| {
            let sh_jump = sh.clone();
            el.absolute()
                .top_0()
                .bottom_0()
                .right(px(2.0))
                .w(px(6.0))
                .rounded_full()
                .bg(theme::bg_base())
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                    cx.stop_propagation();
                    let b = sh_jump.bounds();
                    let vh = f32::from(b.size.height).max(1.0);
                    let mf = f32::from(sh_jump.max_offset().y).max(0.0);
                    if mf > 0.0 {
                        let frac = ((f32::from(ev.position.y) - f32::from(b.origin.y)) / vh)
                            .clamp(0.0, 1.0);
                        let mut off = sh_jump.offset();
                        off.y = px(-(frac * mf));
                        sh_jump.set_offset(off);
                    }
                })
                .child(
                    div()
                        .absolute()
                        .top(px(thumb_y))
                        .left_0()
                        .right_0()
                        .h(px(thumb_h))
                        .rounded_full()
                        .bg(theme::border_subtle())
                        .hover(|s| s.bg(theme::accent_mint())),
                )
        })
}
