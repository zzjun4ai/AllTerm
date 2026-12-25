use crate::app::{ActiveInputField, ActiveSection, AllTermApp, DragGhost, DraggedTab};
use crate::i18n::tr;
use crate::icons::{icon, Icon};
use crate::terminal::{OpenCredentials, SessionStatus};
use crate::theme;
use crate::tooltip::{tip, tip_key};
use crate::ui::widgets::{rail_icon_btn, RailBtnProps};
use gpui::{div, prelude::*, px, Context, MouseButton, MouseDownEvent, SharedString, Window};
use std::sync::Arc;

/// Vertical Left Titlebar / Activity Rail inspired by `shell-rs`:
/// Houses the draggable app emblem, primary navigation, quick search, sidebar toggle,
/// and bottom utility actions (local shell, theme toggle, updates, settings).
pub fn render_left_rail(
    app: &AllTermApp,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let prefs = app.bridge.core.store.read().preferences;
    let has_update = !app.update_releases.is_empty();
    let is_light = theme::is_light();

    div()
        .id("left-title-rail")
        .w(px(52.0))
        .h_full()
        .flex_shrink_0()
        .bg(theme::bg_surface())
        .border_r_1()
        .border_color(theme::border_subtle())
        .py(px(8.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        // Draggable brand emblem at top of left titlebar
        .child(
            div()
                .id("left-rail-brand")
                .w(px(36.0))
                .h(px(36.0))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(gpui::WindowControlArea::Drag)
                .tooltip(tip(concat!("AllTerm v", env!("CARGO_PKG_VERSION"))))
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
                    .w(px(22.0))
                    .h(px(22.0))
                }),
        )
        .child(
            div()
                .w(px(24.0))
                .h(px(1.0))
                .my(px(2.0))
                .bg(theme::border_subtle()),
        )
        .child(rail_icon_btn(
            RailBtnProps {
                id: "workspace",
                kind: Icon::Terminal,
                label: tr("终端", "Shell"),
                tooltip_text: tr("终端", "Terminal"),
                shortcut: Some("Ctrl+Shift+1"),
                active: app.section == ActiveSection::Workspace,
                show_label: prefs.show_rail_labels,
            },
            cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                this.sidebar_host_focused = false;
                this.section = ActiveSection::Workspace;
                cx.notify();
            }),
        ))
        .child(rail_icon_btn(
            RailBtnProps {
                id: "monitor",
                kind: Icon::Activity,
                label: tr("监控", "Monitor"),
                tooltip_text: tr("监控", "Monitor"),
                shortcut: Some("Ctrl+Shift+2"),
                active: app.section == ActiveSection::Monitor,
                show_label: prefs.show_rail_labels,
            },
            cx.listener(|this, _, _, cx| {
                this.open_monitor_section(cx);
            }),
        ))
        .child(rail_icon_btn(
            RailBtnProps {
                id: "files",
                kind: Icon::Folder,
                label: tr("文件", "Files"),
                tooltip_text: tr("文件", "Files"),
                shortcut: Some("Ctrl+Shift+3"),
                active: app.section == ActiveSection::Files,
                show_label: prefs.show_rail_labels,
            },
            cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                this.section = ActiveSection::Files;
                this.aux_open = false;
                if let Some((sid, _)) = app_active_session_pair(this, cx) {
                    this.files_view.update(cx, |fv, fcx| {
                        if fv.session_id.as_deref() != Some(sid.as_str()) {
                            fv.load_dir(sid, ".".into(), fcx);
                        }
                        fv.refresh_jobs(fcx);
                    });
                }
                cx.notify();
            }),
        ))
        .child(
            div()
                .w(px(24.0))
                .h(px(1.0))
                .my(px(2.0))
                .bg(theme::border_subtle()),
        )
        .child(rail_icon_btn(
            RailBtnProps {
                id: "quick-search",
                kind: Icon::Search,
                label: tr("搜索", "Search"),
                tooltip_text: tr("搜索", "Search"),
                shortcut: Some("Ctrl+Shift+P"),
                active: app.palette_open,
                show_label: prefs.show_rail_labels,
            },
            cx.listener(|this, _, window, cx| {
                this.context_menu = None;
                this.palette_open = true;
                this.active_input = ActiveInputField::PaletteQuery;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }),
        ))
        .child(rail_icon_btn(
            RailBtnProps {
                id: "sidebar-toggle",
                kind: Icon::PanelLeft,
                label: tr("侧栏", "Sidebar"),
                tooltip_text: tr("侧栏", "Sidebar"),
                shortcut: Some("Ctrl+Shift+B"),
                active: !app.sidebar_collapsed,
                show_label: prefs.show_rail_labels,
            },
            cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                let next = !this.sidebar_collapsed;
                this.update_preferences(|p| p.sidebar_collapsed = next, cx);
            }),
        ))
        // Flexible draggable spacer
        .child(
            div()
                .id("left-rail-drag-spacer")
                .flex_1()
                .w_full()
                .window_control_area(gpui::WindowControlArea::Drag),
        )
        // Bottom utilities (moved from shell-rs titlebar right controls)
        .when(has_update, |el| {
            el.child(rail_icon_btn(
                RailBtnProps {
                    id: "update-available",
                    kind: Icon::CircleArrowUp,
                    label: tr("更新", "Update"),
                    tooltip_text: tr("更新", "Update"),
                    shortcut: None,
                    active: true,
                    show_label: prefs.show_rail_labels,
                },
                cx.listener(|this, _, _, cx| {
                    this.open_update_dialog(cx);
                }),
            ))
        })
        .child(rail_icon_btn(
            RailBtnProps {
                id: "theme-toggle",
                kind: if is_light { Icon::Moon } else { Icon::Sun },
                label: tr("主题", "Theme"),
                tooltip_text: tr("主题", "Theme"),
                shortcut: Some("Ctrl+Shift+L"),
                active: false,
                show_label: prefs.show_rail_labels,
            },
            cx.listener(move |this, _, _, cx| {
                let next_theme = if is_light { "dark" } else { "light" };
                this.update_preferences(|p| p.ui_theme = next_theme.into(), cx);
            }),
        ))
        .child(rail_icon_btn(
            RailBtnProps {
                id: "settings",
                kind: Icon::Settings,
                label: tr("设置", "Settings"),
                tooltip_text: tr("设置", "Settings"),
                shortcut: Some("Ctrl+Shift+S"),
                active: app.section == ActiveSection::Settings,
                show_label: prefs.show_rail_labels,
            },
            cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                this.section = if this.section == ActiveSection::Settings {
                    ActiveSection::Workspace
                } else {
                    ActiveSection::Settings
                };
                cx.notify();
            }),
        ))
}

fn app_active_session_pair(app: &AllTermApp, cx: &gpui::App) -> Option<(String, String)> {
    app.active_tab.as_ref().and_then(|aid| {
        let tab = app.tabs.iter().find(|t| &t.id == aid)?;
        let p = tab.panes.first()?;
        Some((p.session_id(cx), p.name(cx)))
    })
}

/// Integrated 40px top bar positioned to the right of the left titlebar rail.
/// Combines rounded session tabs (in Workspace mode) or section header with draggable
/// empty space and rounded Windows control buttons.
pub fn render_top_bar(
    app: &AllTermApp,
    window: &Window,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let ui_sm = theme::ui_font_sm_px();
    let is_maximized = window.is_maximized();
    let close_hover = theme::close_hover();
    let close_hover_fg = theme::close_hover_fg();
    let active_tab_ref = app
        .active_tab
        .as_ref()
        .and_then(|id| app.tabs.iter().find(|t| &t.id == id));

    div()
        .id("integrated-top-bar")
        .h(px(if theme::is_compact() { 36.0 } else { 40.0 }))
        .pl(px(8.0))
        .pr(px(8.0))
        .bg(theme::bg_surface())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .gap(px(6.0))
        // Left/Main content: rounded tabs in Workspace, section badge otherwise
        .child(match app.section {
            ActiveSection::Workspace => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .id("tabs-scroll")
                        .min_w_0()
                        .max_w_full()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .overflow_x_scroll()
                        .children(app.tabs.iter().map(|t| {
                            let tid = t.id.clone();
                            let tid_drop = t.id.clone();
                            let tid_close = t.id.clone();
                            let is_active = app.active_tab.as_deref() == Some(&t.id);
                            let first_pane = t.panes.first();
                            let tab_status = first_pane
                                .map(|p| p.status(cx))
                                .unwrap_or(SessionStatus::Closed);
                            let title = t
                                .panes
                                .iter()
                                .map(|p| p.name(cx))
                                .collect::<Vec<_>>()
                                .join(" / ");
                            let title_drag = title.clone();
                            let first_sid = first_pane.map(|p| p.session_id(cx));
                            div()
                                .id(SharedString::from(format!("tab-{}", t.id)))
                                .h(px(if theme::is_compact() { 26.0 } else { 28.0 }))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .bg(if is_active {
                                    theme::bg_elevated()
                                } else {
                                    theme::bg_surface()
                                })
                                .border_1()
                                .border_color(if is_active {
                                    theme::border_subtle()
                                } else {
                                    theme::bg_surface()
                                })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active()))
                                .on_drag(
                                    DraggedTab {
                                        tab_id: tid.clone(),
                                        label: title_drag,
                                    },
                                    |drag, _, _, cx| {
                                        cx.new(|_| DragGhost {
                                            label: drag.label.clone(),
                                        })
                                    },
                                )
                                .drag_over::<DraggedTab>(|s, _, _, _| {
                                    s.border_l_2().border_color(theme::accent_mint())
                                })
                                .on_drop::<DraggedTab>(cx.listener(
                                    move |this, dragged: &DraggedTab, _, cx| {
                                        this.reorder_tab(&dragged.tab_id, &tid_drop, cx);
                                    },
                                ))
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .text_size(px(ui_sm))
                                .font_weight(if is_active {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .text_color(if is_active {
                                    theme::text_primary()
                                } else {
                                    theme::text_muted()
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        if ev.click_count >= 2 {
                                            this.close_tab(&tid, cx);
                                            cx.stop_propagation();
                                            return;
                                        }
                                        this.active_tab = Some(tid.clone());
                                        this.active_input = ActiveInputField::None;
                                        this.sidebar_host_focused = false;
                                        if let Some(sid) = first_sid.clone() {
                                            this.focused_pane = Some(sid.clone());
                                            this.pending_focus_pane = Some(sid);
                                        }
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .w(px(7.0))
                                        .h(px(7.0))
                                        .rounded_full()
                                        .bg(tab_status.color()),
                                )
                                .child(title)
                                .when(
                                    tab_status == SessionStatus::Closed
                                        || tab_status == SessionStatus::Error,
                                    |el| {
                                        el.child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(tab_status.color())
                                                .child(tab_status.label()),
                                        )
                                    },
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tab-close-{}", t.id)))
                                        .p(px(2.0))
                                        .rounded(px(6.0))
                                        .hover(|s| s.bg(theme::bg_active()))
                                        .child(icon(Icon::Close, 12.0, theme::text_muted()))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.close_tab(&tid_close, cx);
                                            }),
                                        ),
                                )
                        })),
                )
                .child(
                    div()
                        .id("tab-add-local")
                        .w(px(26.0))
                        .h(px(26.0))
                        .flex_shrink_0()
                        .rounded(px(8.0))
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(tip_key(
                            tr("新建本地终端标签", "New local terminal tab"),
                            "Ctrl+Shift+T",
                        ))
                        .child(icon(Icon::Plus, 14.0, theme::accent_mint()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.launch_session(None, OpenCredentials::default(), false, cx);
                            }),
                        ),
                )
                .when(active_tab_ref.is_some_and(|t| t.panes.len() < 3), |el| {
                    el.child(
                        div()
                            .id("tab-split")
                            .px(px(8.0))
                            .h(px(26.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .hover(|s| s.bg(theme::bg_hover()))
                            .active(|s| s.bg(theme::bg_active()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(ui_sm))
                            .text_color(theme::text_secondary())
                            .tooltip(tip(tr("在当前标签新增分屏窗格", "Split pane in current tab")))
                            .child(icon(Icon::Split, 13.0, theme::text_muted()))
                            .child(tr("分屏", "Split"))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.split_picker_open = true;
                                    this.context_menu = None;
                                    cx.notify();
                                }),
                            ),
                    )
                })
                .child(
                    div()
                        .id("topbar-drag-fill")
                        .flex_1()
                        .min_w(px(24.0))
                        .h_full()
                        .window_control_area(gpui::WindowControlArea::Drag),
                )
                .into_any_element(),
            other => {
                let (sec_icon, sec_title) = match other {
                    ActiveSection::Files => (Icon::Folder, tr("文件传输", "Files")),
                    ActiveSection::Monitor => (Icon::Activity, tr("服务器监控", "Server Monitor")),
                    ActiveSection::Settings => (Icon::Settings, tr("工作台设置", "Settings")),
                    ActiveSection::Workspace => unreachable!(),
                };
                div()
                    .id("topbar-drag-section")
                    .flex_1()
                    .h_full()
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .child(icon(sec_icon, 15.0, theme::accent_mint()))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(sec_title),
                    )
                    .into_any_element()
            }
        })
        // Rounded Window Control Pill Group
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .child(
                    div()
                        .id("win-min")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .active(|s| s.bg(theme::bg_active()))
                        .window_control_area(gpui::WindowControlArea::Min)
                        .tooltip(tip(tr("最小化", "Minimize")))
                        .child(icon(Icon::Minus, 14.0, theme::text_muted())),
                )
                .child(
                    div()
                        .id("win-max")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(theme::text_muted())
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .active(|s| s.bg(theme::bg_active()))
                        .window_control_area(gpui::WindowControlArea::Max)
                        .tooltip(tip(if is_maximized {
                            tr("还原窗口", "Restore")
                        } else {
                            tr("最大化", "Maximize")
                        }))
                        .child(icon(
                            if is_maximized {
                                Icon::RestoreWindow
                            } else {
                                Icon::Square
                            },
                            12.0,
                            theme::text_muted(),
                        )),
                )
                .child(
                    div()
                        .id("win-close")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(theme::text_muted())
                        .hover(move |s| s.bg(close_hover).text_color(close_hover_fg))
                        .window_control_area(gpui::WindowControlArea::Close)
                        .tooltip(tip(tr("关闭窗口", "Close")))
                        .child(icon(Icon::Close, 14.0, theme::text_muted())),
                ),
        )
}
