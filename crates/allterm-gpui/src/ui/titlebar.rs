use crate::app::{ActiveInputField, ActiveSection, AllTermApp};
use crate::i18n::tr;
use crate::icons::{icon, Icon};
use crate::theme;
use gpui::{div, prelude::*, px, Context, MouseButton, Window};
use std::sync::Arc;

/// Standardized 36px flat frameless titlebar following `02-ui-design-system.md` §5.1.
pub fn render_titlebar(
    app: &AllTermApp,
    window: &Window,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let ui_sm = theme::ui_font_sm_px();
    let is_maximized = window.is_maximized();
    let close_hover = theme::close_hover();
    let close_hover_fg = theme::close_hover_fg();

    div()
        .id("custom-titlebar")
        .h(px(36.0))
        .pl(px(12.0))
        .bg(theme::bg_surface())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .id("titlebar-drag-left")
                .flex()
                .items_center()
                .gap(px(8.0))
                .h_full()
                .pr(px(16.0))
                .window_control_area(gpui::WindowControlArea::Drag)
                .child({
                    static LOGO: std::sync::OnceLock<Arc<gpui::Image>> = std::sync::OnceLock::new();
                    gpui::img(
                        LOGO.get_or_init(|| {
                            Arc::new(gpui::Image::from_bytes(
                                gpui::ImageFormat::Png,
                                include_bytes!("../../../../assets/logo-0.3.0.png").to_vec(),
                            ))
                        })
                        .clone(),
                    )
                    .w(px(20.0))
                    .h(px(20.0))
                })
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(theme::text_primary())
                        .child("AllTerm"),
                )
                .child(
                    div()
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme::bg_elevated())
                        .text_size(px(11.0))
                        .text_color(theme::text_muted())
                        .child(env!("CARGO_PKG_VERSION")),
                ),
        )
        .child(
            div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("titlebar-drag-mid-left")
                        .flex_1()
                        .h_full()
                        .window_control_area(gpui::WindowControlArea::Drag),
                )
                .child(
                    div()
                        .id("topbar-palette")
                        .w(px(300.0))
                        .px(px(12.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(theme::bg_base())
                        .hover(|s| s.bg(theme::bg_elevated()))
                        .active(|s| s.bg(theme::bg_active()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(ui_sm))
                        .text_color(theme::text_muted())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(icon(Icon::Search, 13.0, theme::text_muted()))
                                .child(tr("搜索连接与命令…", "Search connections & commands…")),
                        )
                        .child(
                            div()
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(theme::bg_elevated())
                                .text_size(px(11.0))
                                .text_color(theme::text_muted())
                                .child("Ctrl+K"),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.context_menu = None;
                                this.palette_open = true;
                                this.active_input = ActiveInputField::PaletteQuery;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .id("titlebar-drag-mid-right")
                        .flex_1()
                        .h_full()
                        .window_control_area(gpui::WindowControlArea::Drag),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h_full()
                .child(
                    div()
                        .id("titlebar-drag-right")
                        .flex()
                        .items_center()
                        .h_full()
                        .px(px(12.0))
                        .text_size(px(ui_sm))
                        .text_color(theme::text_muted())
                        .window_control_area(gpui::WindowControlArea::Drag)
                        .child(match app.section {
                            ActiveSection::Workspace => tr("连接工作台", "Workbench"),
                            ActiveSection::Monitor => tr("服务器监控", "Server Monitor"),
                        }),
                )
                .child(
                    div()
                        .id("win-min")
                        .w(px(44.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .window_control_area(gpui::WindowControlArea::Min)
                        .child("─"),
                )
                .child(
                    div()
                        .id("win-max")
                        .w(px(44.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .window_control_area(gpui::WindowControlArea::Max)
                        .child(if is_maximized { "❐" } else { "□" }),
                )
                .child(
                    div()
                        .id("win-close")
                        .w(px(44.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .hover(move |s| s.bg(close_hover).text_color(close_hover_fg))
                        .window_control_area(gpui::WindowControlArea::Close)
                        .child("✕"),
                ),
        )
}
