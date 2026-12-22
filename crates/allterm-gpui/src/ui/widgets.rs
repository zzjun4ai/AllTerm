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
        .rounded(px(6.0))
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
                .when(!value.is_empty(), |el| el.child(value.to_string()))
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

pub fn modal_backdrop(
    title: &str,
    on_close: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    body: impl IntoElement,
) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .bg(theme::modal_backdrop())
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(520.0))
                .p(px(16.0))
                .rounded(px(8.0))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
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

/// Restrained flat WebDAV sync badge for the bottom-left status bar (`06-webdav-auto-sync.md` §7).
pub fn sync_badge(
    status: &SyncStatus,
    has_webdav: bool,
    on_click: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let (dot_color, label, tooltip_msg): (Hsla, String, &'static str) = match status {
        SyncStatus::Syncing => (
            theme::accent_blue(),
            tr("WebDAV: 正在上传...", "WebDAV: Syncing...").to_string(),
            tr("正在同步配置到 WebDAV", "Syncing configuration to WebDAV"),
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
                format!("WebDAV: {} · {ago}", tr("已同步", "Synced")),
                tr("点击打开 WebDAV 同步设置", "Click to open WebDAV sync settings"),
            )
        }
        SyncStatus::Pending(n) => (
            theme::status_warn(),
            format!("WebDAV: {} ({n})", tr("待同步", "Pending")),
            tr("有本地变更等待自动上传", "Local changes queued for auto-upload"),
        ),
        SyncStatus::Error(_) => (
            theme::status_crit(),
            tr("WebDAV: 同步失败", "WebDAV: Sync Failed").to_string(),
            tr("同步失败或冲突，点击查看设置", "Sync failed or conflicted, click to inspect"),
        ),
        SyncStatus::Idle => (
            theme::text_muted(),
            if has_webdav {
                tr("WebDAV: 已就绪", "WebDAV: Ready").to_string()
            } else {
                tr("WebDAV: 未配置", "WebDAV: Off").to_string()
            },
            tr("点击配置或立即同步 WebDAV", "Click to configure or sync WebDAV"),
        ),
    };

    div()
        .id("sb-webdav-badge")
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
