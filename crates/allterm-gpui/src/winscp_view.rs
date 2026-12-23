use crate::files_view::{
    available_local_roots, container_bounds_tracker, join_remote, FilesView, QueueContextMenu,
    QueueTab,
};
use crate::i18n::tr;
use crate::icons::{icon, Icon};
use crate::theme::{self, format_bytes};
use crate::tooltip::tip;
use gpui::{div, prelude::*, px, uniform_list, Context, MouseButton, Render, SharedString, Window};

#[derive(Clone)]
struct DraggedFileItem {
    is_local: bool,
    name: String,
}

struct FileDragGhost {
    label: String,
}

impl Render for FileDragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::accent_mint())
            .text_size(px(12.0))
            .text_color(theme::text_primary())
            .child(self.label.clone())
    }
}

/// Symmetric dual-pane file transfer workspace inspired by `since2006/shell-rs`.
/// - Shared slim top bar: host badge, Sync Browsing, Hidden Files, Filter, Queue toggle.
/// - Left pane (Local) and Right pane (Remote) share an identical 2-row header structure:
///   - Row 1: Dropdown (Drive/Root on Local, Bookmarks on Remote) + Path + Navigation icons.
///   - Row 2: Transfer button (`上传 →` / `← 下载`) + equivalent file action icons.
/// - Bottom bar: Collapsible live transfer queue with speed, progress, and clear.
pub fn render_winscp_dual_pane(
    view: &mut FilesView,
    active_session: Option<(String, String)>,
    _window: &mut Window,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let conn_label = active_session
        .as_ref()
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| tr("未选择会话", "No Active Session").into());
    if active_session.is_some() {
        view.sync_remote_host_key(conn_label.clone());
    }
    let has_session = active_session.is_some() || view.session_id.is_some();
    let sid_opt = active_session
        .map(|(id, _)| id)
        .or_else(|| view.session_id.clone());

    let local_entries = view.visible_local_entries();
    let local_len = local_entries.len();
    let local_selected = view.local_selected.clone();
    let local_path_str = view.local_path.display().to_string();
    let local_roots = available_local_roots();
    let local_roots_open = view.local_roots_open;
    let current_drive_label = local_roots
        .iter()
        .filter(|(_, p)| view.local_path.starts_with(p))
        .max_by_key(|(_, p)| p.as_os_str().len())
        .map(|(lbl, _)| lbl.clone())
        .unwrap_or_else(|| tr("本地", "Local").into());
    let can_local_back = !view.local_history_back.is_empty();
    let can_local_fwd = !view.local_history_forward.is_empty();
    let can_modify_local = local_selected.is_some();

    let remote_entries = view.visible_remote_entries();
    let remote_len = remote_entries.len();
    let remote_selected = view.selected.clone();
    let remote_path_str = view.remote_path.clone();
    let can_edit_remote = remote_entries
        .iter()
        .find(|e| remote_selected.as_ref() == Some(&e.name))
        .is_some_and(|e| !e.directory);
    let can_modify_remote = remote_selected.is_some() && has_session;
    let can_back = !view.history_back.is_empty();
    let can_fwd = !view.history_forward.is_empty();
    let show_hidden = view.show_hidden;
    let sync_browsing = view.sync_browsing;
    let filter_open = view.filter_open;
    let filter_query = view.filter_query.clone();
    let bookmarks_open = view.bookmarks_open;
    let is_bookmarked = view.bookmarks.iter().any(|b| b == &view.remote_path);
    let bookmarks = view.bookmarks.clone();
    let info_item = view.info_modal.clone();
    let local_info_item = view.local_info_modal.clone();

    let local_bookmarks_open = view.local_bookmarks_open;
    let is_local_bookmarked = view.local_bookmarks.iter().any(|b| b == &local_path_str);
    let local_bookmarks = view.local_bookmarks.clone();
    let policy_submenu_open = view.policy_submenu_open;
    let queue_height = view.queue_height;
    let jobs = view.jobs.clone();
    let active_jobs_count = jobs
        .iter()
        .filter(|j| matches!(j["status"].as_str(), Some("queued" | "running" | "canceling")))
        .count();

    div()
        .id("files-dual-root")
        .relative()
        .track_focus(&view.panel_focus)
        .on_key_down(cx.listener(FilesView::handle_files_key_down))
        .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
            if this.resizing_queue {
                let delta = this.resize_start_y - f32::from(ev.position.y);
                this.queue_height = (this.resize_start_h + delta).clamp(90.0, 480.0);
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, _cx| {
                this.resizing_queue = false;
            }),
        )
        .flex()
        .flex_col()
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .bg(theme::bg_base())
        // Track container bounds for accurate right-click context menu placement
        .child(container_bounds_tracker(view.container_bounds.clone()))
        // Shared slim top bar (global / cross-pane controls only)
        .child(
            div()
                .h(px(34.0))
                .px(px(12.0))
                .bg(theme::bg_surface())
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .flex_shrink_0()
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(theme::bg_base())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(12.0))
                        .text_color(if has_session {
                            theme::text_primary()
                        } else {
                            theme::text_muted()
                        })
                        .child(icon(
                            Icon::Server,
                            13.0,
                            if has_session {
                                theme::accent_mint()
                            } else {
                                theme::text_muted()
                            },
                        ))
                        .child(div().truncate().max_w(px(220.0)).child(conn_label)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("ws-nav-sync")
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(6.0))
                                .bg(if sync_browsing {
                                    theme::accent_subtle()
                                } else {
                                    theme::bg_surface()
                                })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(tip(tr("同步浏览", "Sync Browsing")))
                                .child(icon(
                                    Icon::Link,
                                    13.0,
                                    if sync_browsing {
                                        theme::accent_mint()
                                    } else {
                                        theme::text_secondary()
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.sync_browsing = !this.sync_browsing;
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("ws-nav-hidden")
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(6.0))
                                .bg(if show_hidden {
                                    theme::accent_subtle()
                                } else {
                                    theme::bg_surface()
                                })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(tip(tr("隐藏文件", "Hidden Files")))
                                .child(icon(
                                    if show_hidden {
                                        Icon::Eye
                                    } else {
                                        Icon::EyeOff
                                    },
                                    13.0,
                                    if show_hidden {
                                        theme::accent_mint()
                                    } else {
                                        theme::text_secondary()
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.toggle_hidden(cx);
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("ws-nav-search")
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(6.0))
                                .bg(if filter_open {
                                    theme::accent_subtle()
                                } else {
                                    theme::bg_surface()
                                })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(tip(tr("筛选文件", "Filter")))
                                .child(icon(
                                    Icon::Search,
                                    13.0,
                                    if filter_open {
                                        theme::accent_mint()
                                    } else {
                                        theme::text_secondary()
                                    },
                                ))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.filter_open = !this.filter_open;
                                        if this.filter_open {
                                            window.focus(&this.filter_focus, cx);
                                        } else {
                                            this.filter_query.clear();
                                        }
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .w(px(1.0))
                                .h(px(16.0))
                                .mx(px(4.0))
                                .bg(theme::border_subtle()),
                        )
                        .child(winscp_btn(
                            "ws-queue",
                            if active_jobs_count > 0 {
                                format!("{} ({active_jobs_count})", tr("队列", "Queue"))
                            } else {
                                format!("{} ({})", tr("队列", "Queue"), jobs.len())
                            }
                            .as_str(),
                            true,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.queue_open = !this.queue_open;
                                this.refresh_jobs(cx);
                            }),
                        )),
                ),
        )
        // Search Filter Bar
        .when(filter_open, |el| {
            el.child(
                div()
                    .id("ws-filter-bar")
                    .track_focus(&view.filter_focus)
                    .px(px(12.0))
                    .py(px(6.0))
                    .bg(theme::bg_elevated())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_xs()
                    .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                        let ks = &ev.keystroke;
                        if ks.key == "escape" {
                            this.filter_open = false;
                            this.filter_query.clear();
                            cx.notify();
                        } else if crate::clipboard::handle_single_line_key_with_selection(
                            &mut this.filter_query,
                            &mut this.filter_select_all,
                            ks,
                            false,
                        ) {
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }))
                    .child(icon(Icon::Search, 13.0, theme::accent_mint()))
                    .child(
                        div()
                            .flex_1()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(5.0))
                            .bg(theme::bg_base())
                            .border_1()
                            .border_color(theme::accent_mint())
                            .flex()
                            .items_center()
                            .gap(px(1.0))
                            .when(!filter_query.is_empty(), |el| {
                                el.text_color(theme::text_primary()).child(filter_query)
                            })
                            .child(crate::ui::widgets::input_caret()),
                    )
                    .child(winscp_btn(
                        "ws-filter-clear",
                        tr("清除", "Clear"),
                        true,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.filter_query.clear();
                            this.filter_open = false;
                            cx.notify();
                        }),
                    )),
            )
        })
        // Local File Properties Card
        .when_some(local_info_item, |el, item| {
            el.child(
                div()
                    .px(px(12.0))
                    .py(px(6.0))
                    .child(crate::files_view::render_local_file_info_card(item, cx)),
            )
        })
        // Remote File Properties Card
        .when_some(info_item, |el, item| {
            let full = join_remote(&view.remote_path, &item.name);
            el.child(
                div()
                    .px(px(12.0))
                    .py(px(6.0))
                    .child(crate::files_view::render_file_info_card(item, full, cx)),
            )
        })
        // Error Banner (if any)
        .when_some(view.error.clone(), |el, err| {
            el.child(
                div()
                    .px(px(12.0))
                    .py(px(6.0))
                    .bg(theme::bg_elevated())
                    .border_b_1()
                    .border_color(theme::status_crit())
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.0))
                    .text_color(theme::status_crit())
                    .child(err)
                    .child(
                        div()
                            .id("ws-err-close")
                            .cursor_pointer()
                            .px(px(6.0))
                            .child("✕")
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.error = None;
                                    cx.notify();
                                }),
                            ),
                    ),
            )
        })
        // Inline mkdir / rename prompt bar with caret & Ctrl+A
        .when_some(view.action_prompt.as_ref(), |el, prompt| {
            let title = match prompt.kind {
                "mkdir" => tr("新建远端目录:", "New Remote Folder:"),
                "mkdir_enter" => tr("新建远端目录并进入:", "Create & Enter Folder:"),
                "touch" => tr("新建远端文件:", "New Remote File:"),
                "local_mkdir" => tr("新建本地目录:", "New Local Folder:"),
                "local_touch" => tr("新建本地文件:", "New Local File:"),
                "local_rename" => tr("本地重命名为:", "Rename Local to:"),
                _ => tr("重命名为:", "Rename to:"),
            };
            el.child(
                div()
                    .id("ws-action-bar")
                    .track_focus(&view.action_focus)
                    .px(px(12.0))
                    .py(px(6.0))
                    .bg(theme::bg_elevated())
                    .border_b_1()
                    .border_color(theme::accent_mint())
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                        let Some(p) = this.action_prompt.as_mut() else {
                            return;
                        };
                        let ks = &ev.keystroke;
                        if ks.key == "escape" {
                            this.action_prompt = None;
                            cx.notify();
                        } else if ks.key == "enter" {
                            let (k, n) = (p.kind, p.name.clone());
                            this.run_file_action(k, n, cx);
                        } else if crate::clipboard::handle_single_line_key_with_selection(
                            &mut p.name,
                            &mut p.select_all,
                            ks,
                            false,
                        ) {
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }))
                    .child(title)
                    .child(
                        div()
                            .flex_1()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .bg(theme::bg_base())
                            .border_1()
                            .border_color(theme::accent_mint())
                            .flex()
                            .items_center()
                            .gap(px(1.0))
                            .when(!prompt.name.is_empty(), |el| {
                                if prompt.select_all {
                                    el.child(
                                        div()
                                            .px(px(2.0))
                                            .rounded(px(3.0))
                                            .bg(theme::accent_subtle())
                                            .child(prompt.name.clone()),
                                    )
                                } else {
                                    el.child(prompt.name.clone())
                                }
                            })
                            .child(crate::ui::widgets::input_caret()),
                    )
                    .child(winscp_btn(
                        "ws-act-ok",
                        tr("确定", "OK"),
                        true,
                        true,
                        cx.listener(|this, _, _, cx| {
                            if let Some(p) = this.action_prompt.as_ref() {
                                let (k, n) = (p.kind, p.name.clone());
                                this.run_file_action(k, n, cx);
                            }
                        }),
                    ))
                    .child(winscp_btn(
                        "ws-act-cancel",
                        tr("取消", "Cancel"),
                        true,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.action_prompt = None;
                            cx.notify();
                        }),
                    )),
            )
        })
        // Symmetric 50/50 Dual-Pane Body
        .child(
            div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_row()
                .gap(px(1.0))
                .bg(theme::border_subtle())
                // ==================== LEFT PANE: LOCAL FILESYSTEM ====================
                .child(
                    div()
                        .id("ws-local-pane")
                        .relative()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .overflow_hidden()
                        .bg(theme::bg_base())
                        .flex()
                        .flex_col()
                        .drag_over::<DraggedFileItem>(|s, _, _, _| {
                            s.border_2().border_color(theme::accent_blue())
                        })
                        .on_drop::<DraggedFileItem>(cx.listener(|this, drag: &DraggedFileItem, _, cx| {
                            if !drag.is_local {
                                this.selected = Some(drag.name.clone());
                                this.download_selected_remote(cx);
                            }
                        }))
                        // Local Header Row 1: Drive Dropdown + Path + Navigation
                        .child(
                            div()
                                .h(px(32.0))
                                .px(px(8.0))
                                .bg(theme::bg_surface())
                                .border_b_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .id("ws-local-roots-btn")
                                                .h(px(22.0))
                                                .px(px(6.0))
                                                .rounded(px(5.0))
                                                .bg(if local_roots_open {
                                                    theme::accent_subtle()
                                                } else {
                                                    theme::bg_elevated()
                                                })
                                                .border_1()
                                                .border_color(if local_roots_open {
                                                    theme::accent_mint()
                                                } else {
                                                    theme::border_subtle()
                                                })
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .flex_shrink_0()
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if local_roots_open {
                                                    theme::accent_mint()
                                                } else {
                                                    theme::text_primary()
                                                })
                                                .tooltip(tip(tr("切换本地盘符", "Switch Drive")))
                                                .child(current_drive_label)
                                                .child(icon(
                                                    Icon::ChevronDown,
                                                    10.0,
                                                    theme::text_muted(),
                                                ))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.local_roots_open =
                                                            !this.local_roots_open;
                                                        this.local_bookmarks_open = false;
                                                        this.bookmarks_open = false;
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("ws-local-bm-btn")
                                                .h(px(22.0))
                                                .px(px(5.0))
                                                .rounded(px(5.0))
                                                .bg(if local_bookmarks_open || is_local_bookmarked {
                                                    theme::accent_subtle()
                                                } else {
                                                    theme::bg_elevated()
                                                })
                                                .border_1()
                                                .border_color(if local_bookmarks_open || is_local_bookmarked {
                                                    theme::accent_mint()
                                                } else {
                                                    theme::border_subtle()
                                                })
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap(px(3.0))
                                                .flex_shrink_0()
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if local_bookmarks_open || is_local_bookmarked {
                                                    theme::accent_mint()
                                                } else {
                                                    theme::text_primary()
                                                })
                                                .tooltip(tip(tr("本地书签", "Local Bookmarks")))
                                                .child(icon(
                                                    Icon::Bookmark,
                                                    11.0,
                                                    if local_bookmarks_open || is_local_bookmarked {
                                                        theme::accent_mint()
                                                    } else {
                                                        theme::text_secondary()
                                                    },
                                                ))
                                                .child(tr("书签", "Marks"))
                                                .child(icon(
                                                    Icon::ChevronDown,
                                                    10.0,
                                                    theme::text_muted(),
                                                ))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.local_bookmarks_open =
                                                            !this.local_bookmarks_open;
                                                        this.local_roots_open = false;
                                                        this.bookmarks_open = false;
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(theme::text_secondary())
                                                .truncate()
                                                .min_w_0()
                                                .child(local_path_str),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .flex_shrink_0()
                                        .child(ws_svg_btn(
                                            "ws-local-up",
                                            Icon::FolderUp,
                                            tr("上级", "Up"),
                                            cx.listener(|this, _, _, cx| {
                                                this.local_go_parent(cx);
                                            }),
                                        ))
                                        .child(ws_svg_btn(
                                            "ws-local-home",
                                            Icon::Home,
                                            tr("主目录", "Home"),
                                            cx.listener(|this, _, _, cx| {
                                                this.local_go_home(cx);
                                            }),
                                        ))
                                        .child(ws_svg_btn_enabled(
                                            "ws-local-back",
                                            Icon::ArrowLeft,
                                            tr("后退", "Back"),
                                            can_local_back,
                                            cx.listener(move |this, _, _, cx| {
                                                if can_local_back {
                                                    this.local_go_back(cx);
                                                }
                                            }),
                                        ))
                                        .child(ws_svg_btn_enabled(
                                            "ws-local-fwd",
                                            Icon::ArrowRight,
                                            tr("前进", "Forward"),
                                            can_local_fwd,
                                            cx.listener(move |this, _, _, cx| {
                                                if can_local_fwd {
                                                    this.local_go_forward(cx);
                                                }
                                            }),
                                        ))
                                        .child(ws_svg_btn(
                                            "ws-local-ref",
                                            Icon::Refresh,
                                            tr("刷新", "Refresh"),
                                            cx.listener(|this, _, _, cx| {
                                                let p = this.local_path.clone();
                                                this.load_local_dir(p, cx);
                                            }),
                                        )),
                                ),
                        )
                        // Local Drive Dropdown Popover (rendered as floating overlay at end of pane)
                        // Local Header Row 2: Upload + File Actions
                        .child(
                            div()
                                .h(px(32.0))
                                .px(px(8.0))
                                .bg(theme::bg_surface())
                                .border_b_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .child(winscp_btn(
                                    "ws-upload",
                                    tr("上传 →", "Upload →"),
                                    can_modify_local && has_session,
                                    true,
                                    cx.listener(|this, _, _, cx| {
                                        this.upload_selected_local(cx);
                                    }),
                                ))
                                .child(
                                    div()
                                        .w(px(1.0))
                                        .h(px(14.0))
                                        .mx(px(2.0))
                                        .bg(theme::border_subtle()),
                                )
                                .child(ws_svg_btn(
                                    "ws-local-mkdir",
                                    Icon::FolderPlus,
                                    tr("新建文件夹", "New Folder"),
                                    cx.listener(|this, _, window, cx| {
                                        this.start_inline_create(true, "local_mkdir", true, window, cx);
                                    }),
                                ))
                                .child(ws_svg_btn(
                                    "ws-local-touch",
                                    Icon::FilePlus,
                                    tr("新建文件", "New File"),
                                    cx.listener(|this, _, window, cx| {
                                        this.start_inline_create(true, "local_touch", false, window, cx);
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-local-ren",
                                    Icon::Edit,
                                    tr("重命名", "Rename"),
                                    can_modify_local,
                                    cx.listener(move |this, _, window, cx| {
                                        if let Some(sel) = this.local_selected.clone() {
                                            this.start_inline_rename(true, sel, window, cx);
                                        }
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-local-open",
                                    Icon::ExternalLink,
                                    tr("本地打开", "Open"),
                                    can_modify_local,
                                    cx.listener(move |this, _, _, cx| {
                                        if can_modify_local {
                                            this.run_local_action("local_open", String::new(), cx);
                                        }
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-local-del",
                                    Icon::Trash,
                                    tr("删除", "Delete"),
                                    can_modify_local,
                                    cx.listener(move |this, _, _, cx| {
                                        if can_modify_local {
                                            this.request_delete(true, cx);
                                        }
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-local-info",
                                    Icon::InfoCircle,
                                    tr("属性", "Properties"),
                                    can_modify_local,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(sel) = this.local_selected.clone() {
                                            if let Some(item) = this
                                                .local_entries
                                                .iter()
                                                .find(|e| e.name == sel)
                                                .cloned()
                                            {
                                                this.open_local_properties(item, cx);
                                            }
                                        }
                                    }),
                                )),
                        )
                        // Local Table Header
                        .child(pane_table_header(
                            tr("名称", "Name"),
                            tr("大小", "Size"),
                        ))
                        .when_some(view.local_error.clone(), |el, err| {
                            el.child(
                                div()
                                    .p(px(8.0))
                                    .text_size(px(12.0))
                                    .text_color(theme::status_crit())
                                    .child(err),
                            )
                        })
                        .child(
                            div()
                                .id("ws-local-list-wrap")
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .overflow_hidden()
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                        this.active_pane_is_local = true;
                                        this.context_menu = Some(crate::files_view::FileContextMenu {
                                            is_local: true,
                                            name: String::new(),
                                            is_dir: true,
                                            position: ev.position,
                                        });
                                        cx.notify();
                                    }),
                                )
                                .when_some(
                                    view.inline_create.as_ref().filter(|c| c.is_local).cloned(),
                                    |el, create| {
                                        el.child(crate::files_view::render_inline_create_row(
                                            &create,
                                            &view.create_focus,
                                            cx,
                                        ))
                                    },
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .w_full()
                                        .child(
                                            uniform_list(
                                        "winscp-local-list",
                                        local_len,
                                        cx.processor(
                                            move |_this, range: std::ops::Range<usize>, _w, cx| {
                                            range
                                                .map(|ix| {
                                                    let item = &local_entries[ix];
                                                    let is_sel =
                                                        local_selected.as_ref() == Some(&item.name);
                                                    let name_c = item.name.clone();
                                                    let path_c = item.path.clone();
                                                    let is_dir = item.directory;
                                                    let sz_txt = if is_dir {
                                                        "<目录>".to_string()
                                                    } else {
                                                        format_bytes(item.size as f64)
                                                    };
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "wsl-row-{}",
                                                            item.name
                                                        )))
                                                        .h(px(theme::file_row_height()))
                                                        .px(px(10.0))
                                                        .bg(if is_sel {
                                                            theme::accent_subtle()
                                                        } else {
                                                            theme::bg_base()
                                                        })
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .text_size(px(theme::file_font_px()))
                                                        .on_drag(
                                                            DraggedFileItem {
                                                                is_local: true,
                                                                name: item.name.clone(),
                                                            },
                                                            |drag, _, _, cx| {
                                                                cx.new(|_| FileDragGhost {
                                                                    label: format!("↑ {}", drag.name),
                                                                })
                                                            },
                                                        )
                                                        .on_mouse_down(
                                                            MouseButton::Right,
                                                            cx.listener({
                                                                let name_ctx = item.name.clone();
                                                                move |this,
                                                                      ev: &gpui::MouseDownEvent,
                                                                      _,
                                                                      cx| {
                                                                    this.local_selected =
                                                                        Some(name_ctx.clone());
                                                                    this.context_menu = Some(
                                                                        crate::files_view::FileContextMenu {
                                                                            is_local: true,
                                                                            name: name_ctx.clone(),
                                                                            is_dir,
                                                                            position: ev.position,
                                                                        },
                                                                    );
                                                                    cx.stop_propagation();
                                                                    cx.notify();
                                                                }
                                                            }),
                                                        )
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(
                                                                move |this,
                                                                      ev: &gpui::MouseDownEvent,
                                                                      window,
                                                                      cx| {
                                                                    this.active_pane_is_local = true;
                                                                    this.inline_create = None;
                                                                    window.focus(&this.panel_focus, cx);
                                                                    if ev.click_count >= 2 {
                                                                        if name_c == ".." {
                                                                            this.local_go_parent(cx);
                                                                        } else if is_dir {
                                                                            this.navigate_local(
                                                                                path_c.clone(),
                                                                                true,
                                                                                cx,
                                                                            );
                                                                        } else {
                                                                            this.local_selected =
                                                                                Some(name_c.clone());
                                                                            this.upload_selected_local(
                                                                                cx,
                                                                            );
                                                                        }
                                                                    } else {
                                                                        this.local_selected =
                                                                            Some(name_c.clone());
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(6.0))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_color(if is_dir {
                                                                            theme::status_warn()
                                                                        } else {
                                                                            theme::text_muted()
                                                                        })
                                                                        .child(if is_dir {
                                                                            "▸"
                                                                        } else {
                                                                            "·"
                                                                        }),
                                                                )
                                                                .child(
                                                                    if let Some(rename) = _this
                                                                        .inline_rename
                                                                        .as_ref()
                                                                        .filter(|r| {
                                                                            r.is_local
                                                                                && r.original_name
                                                                                    == item.name
                                                                        })
                                                                    {
                                                                        crate::files_view::render_inline_rename_input(
                                                                            rename,
                                                                            &_this.rename_focus,
                                                                            cx,
                                                                        )
                                                                        .into_any_element()
                                                                    } else {
                                                                        div()
                                                                            .truncate()
                                                                            .text_color(
                                                                                theme::text_primary(),
                                                                            )
                                                                            .child(item.name.clone())
                                                                            .into_any_element()
                                                                    },
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.0))
                                                                .text_color(theme::text_muted())
                                                                .flex_shrink_0()
                                                                .child(sz_txt),
                                                        )
                                                })
                                                .collect()
                                        },
                                    ),
                                )
                                .track_scroll(&view.local_scroll)
                                .size_full(),
                            )
                            .child(crate::ui::widgets::render_vertical_scrollbar(
                                "wsl-list-sb",
                                &view.local_scroll.0.borrow().base_handle.clone(),
                            )),
                                ),
                        )
                        .when(local_bookmarks_open, |el| {
                            el.child(
                                div()
                                    .id("ws-local-bm-dropdown")
                                    .absolute()
                                    .top(px(31.0))
                                    .left(px(56.0))
                                    .w(px(220.0))
                                    .p(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .occlude()
                                    .child(winscp_btn(
                                        "ws-lbm-star",
                                        if is_local_bookmarked {
                                            tr("取消收藏本地目录", "Remove Local Bookmark")
                                        } else {
                                            tr("★ 收藏当前本地目录", "★ Bookmark Local Dir")
                                        },
                                        true,
                                        true,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_local_bookmark(cx);
                                        }),
                                    ))
                                    .children(local_bookmarks.into_iter().enumerate().map(|(i, bm)| {
                                        let bm_go = std::path::PathBuf::from(bm.clone());
                                        div()
                                            .id(SharedString::from(format!("ws-lbm-{i}")))
                                            .h(px(26.0))
                                            .px(px(8.0))
                                            .rounded(px(5.0))
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .text_size(px(12.0))
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(bm)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.local_bookmarks_open = false;
                                                    this.navigate_local(bm_go.clone(), true, cx);
                                                }),
                                            )
                                    })),
                            )
                        })
                        .when(local_roots_open, |el| {
                            el.child(
                                div()
                                    .id("ws-local-roots-dropdown")
                                    .absolute()
                                    .top(px(31.0))
                                    .left(px(8.0))
                                    .w(px(160.0))
                                    .p(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .occlude()
                                    .children(local_roots.into_iter().map(|(lbl, p)| {
                                        let is_cur = view.local_path.starts_with(&p);
                                        let target = p.clone();
                                        div()
                                            .id(SharedString::from(format!("ws-lroot-{lbl}")))
                                            .h(px(26.0))
                                            .px(px(8.0))
                                            .rounded(px(5.0))
                                            .bg(if is_cur {
                                                theme::accent_subtle()
                                            } else {
                                                theme::bg_elevated()
                                            })
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .text_size(px(12.0))
                                            .text_color(if is_cur {
                                                theme::accent_mint()
                                            } else {
                                                theme::text_primary()
                                            })
                                            .child(lbl)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.local_roots_open = false;
                                                    this.navigate_local(target.clone(), true, cx);
                                                }),
                                            )
                                    })),
                            )
                        }),
                )
                // ==================== RIGHT PANE: REMOTE FILESYSTEM ====================
                .child(
                    div()
                        .id("ws-remote-pane")
                        .relative()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .overflow_hidden()
                        .bg(theme::bg_base())
                        .flex()
                        .flex_col()
                        .drag_over::<DraggedFileItem>(|s, _, _, _| {
                            s.border_2().border_color(theme::accent_mint())
                        })
                        .on_drop::<DraggedFileItem>(cx.listener(|this, drag: &DraggedFileItem, _, cx| {
                            if drag.is_local {
                                this.local_selected = Some(drag.name.clone());
                                this.upload_selected_local(cx);
                            }
                        }))
                        .drag_over::<gpui::ExternalPaths>(|s, _, _, _| {
                            s.border_2().border_color(theme::accent_mint())
                        })
                        .on_drop::<gpui::ExternalPaths>(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                            let list: Vec<std::path::PathBuf> = paths.paths().to_vec();
                            this.upload_external_paths(list, cx);
                        }))
                        // Remote Header Row 1: Bookmarks Dropdown + Path + Navigation
                        .child(
                            div()
                                .h(px(32.0))
                                .px(px(8.0))
                                .bg(theme::bg_surface())
                                .border_b_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .id("ws-bm-btn")
                                                .h(px(22.0))
                                                .px(px(6.0))
                                                .rounded(px(5.0))
                                                .bg(if bookmarks_open || is_bookmarked {
                                                    theme::accent_subtle()
                                                } else {
                                                    theme::bg_elevated()
                                                })
                                                .border_1()
                                                .border_color(if bookmarks_open || is_bookmarked {
                                                    theme::accent_mint()
                                                } else {
                                                    theme::border_subtle()
                                                })
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .flex_shrink_0()
                                                .text_size(px(11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if bookmarks_open || is_bookmarked {
                                                    theme::accent_mint()
                                                } else {
                                                    theme::text_primary()
                                                })
                                                .tooltip(tip(tr("书签", "Bookmarks")))
                                                .child(icon(
                                                    Icon::Bookmark,
                                                    11.0,
                                                    if bookmarks_open || is_bookmarked {
                                                        theme::accent_mint()
                                                    } else {
                                                        theme::text_secondary()
                                                    },
                                                ))
                                                .child(tr("书签", "Marks"))
                                                .child(icon(
                                                    Icon::ChevronDown,
                                                    10.0,
                                                    theme::text_muted(),
                                                ))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.bookmarks_open = !this.bookmarks_open;
                                                        this.local_roots_open = false;
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(theme::text_secondary())
                                                .truncate()
                                                .min_w_0()
                                                .child(remote_path_str.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(2.0))
                                        .flex_shrink_0()
                                        .child(ws_svg_btn(
                                            "ws-nav-up",
                                            Icon::FolderUp,
                                            tr("上级", "Up"),
                                            cx.listener(|this, _, _, cx| {
                                                this.go_up(cx);
                                            }),
                                        ))
                                        .child(ws_svg_btn(
                                            "ws-nav-root",
                                            Icon::Slash,
                                            tr("根目录 /", "Root /"),
                                            cx.listener(|this, _, _, cx| {
                                                this.go_root(cx);
                                            }),
                                        ))
                                        .child(ws_svg_btn(
                                            "ws-nav-home",
                                            Icon::Home,
                                            tr("主目录", "Home"),
                                            cx.listener(|this, _, _, cx| {
                                                this.go_home(cx);
                                            }),
                                        ))
                                        .child(ws_svg_btn_enabled(
                                            "ws-nav-back",
                                            Icon::ArrowLeft,
                                            tr("后退", "Back"),
                                            can_back,
                                            cx.listener(move |this, _, _, cx| {
                                                if can_back {
                                                    this.go_back(cx);
                                                }
                                            }),
                                        ))
                                        .child(ws_svg_btn_enabled(
                                            "ws-nav-fwd",
                                            Icon::ArrowRight,
                                            tr("前进", "Forward"),
                                            can_fwd,
                                            cx.listener(move |this, _, _, cx| {
                                                if can_fwd {
                                                    this.go_forward(cx);
                                                }
                                            }),
                                        ))
                                        .child(ws_svg_btn(
                                            "ws-nav-refresh",
                                            Icon::Refresh,
                                            tr("刷新", "Refresh"),
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(sid) = sid_opt.clone() {
                                                    let cur = this.remote_path.clone();
                                                    this.load_dir(sid, cur, cx);
                                                }
                                            }),
                                        )),
                                ),
                        )
                        // Remote Bookmarks Dropdown Popover (rendered as floating overlay at end of pane)
                        // Remote Header Row 2: Download + File Actions (symmetric to Local)
                        .child(
                            div()
                                .h(px(32.0))
                                .px(px(8.0))
                                .bg(theme::bg_surface())
                                .border_b_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .child(winscp_btn(
                                    "ws-download",
                                    tr("← 下载", "← Download"),
                                    can_modify_remote,
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.download_selected_remote(cx);
                                    }),
                                ))
                                .child(
                                    div()
                                        .w(px(1.0))
                                        .h(px(14.0))
                                        .mx(px(2.0))
                                        .bg(theme::border_subtle()),
                                )
                                .child(ws_svg_btn_enabled(
                                    "ws-rem-mkdir",
                                    Icon::FolderPlus,
                                    tr("新建文件夹", "New Folder"),
                                    has_session,
                                    cx.listener(|this, _, window, cx| {
                                        this.start_inline_create(false, "mkdir", true, window, cx);
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-rem-touch",
                                    Icon::FilePlus,
                                    tr("新建文件", "New File"),
                                    has_session,
                                    cx.listener(|this, _, window, cx| {
                                        this.start_inline_create(false, "touch", false, window, cx);
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-act-rename",
                                    Icon::Edit,
                                    tr("重命名", "Rename"),
                                    can_modify_remote,
                                    cx.listener(move |this, _, window, cx| {
                                        if let Some(sel) = this.selected.clone() {
                                            this.start_inline_rename(false, sel, window, cx);
                                        }
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-act-edit",
                                    Icon::FileCode,
                                    tr("编辑文本", "Edit Text"),
                                    can_edit_remote && has_session,
                                    cx.listener(move |this, _, _, cx| {
                                        if can_edit_remote {
                                            if let Some(name) = this.selected.clone() {
                                                this.open_editor(name, cx);
                                            }
                                        }
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-act-del",
                                    Icon::Trash,
                                    tr("删除", "Delete"),
                                    can_modify_remote,
                                    cx.listener(move |this, _, _, cx| {
                                        if can_modify_remote {
                                            this.request_delete(false, cx);
                                        }
                                    }),
                                ))
                                .child(ws_svg_btn_enabled(
                                    "ws-act-info",
                                    Icon::InfoCircle,
                                    tr("属性", "Properties"),
                                    can_modify_remote,
                                    cx.listener(move |this, _, window, cx| {
                                        if let Some(sel) = this.selected.clone() {
                                            if let Some(item) = this
                                                .entries
                                                .iter()
                                                .find(|e| e.name == sel)
                                                .cloned()
                                            {
                                                this.open_remote_properties(item, window, cx);
                                            }
                                        }
                                    }),
                                )),
                        )
                        // Remote Table Header
                        .child(pane_table_header(
                            tr("名称", "Name"),
                            tr("大小", "Size"),
                        ))
                        .when(!has_session, |el| {
                            el.child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.0))
                                    .text_color(theme::text_muted())
                                    .child(tr(
                                        "请先打开并连接一台 SSH 或 FTP 服务器，即可在此浏览与传输文件。",
                                        "Connect to an SSH or FTP server to browse and transfer files.",
                                    )),
                            )
                        })
                        .when(has_session, |el| {
                            el.child(
                                div()
                                    .id("ws-remote-list-wrap")
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_hidden()
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                            if this.session_id.is_some() {
                                                this.active_pane_is_local = false;
                                                this.context_menu = Some(crate::files_view::FileContextMenu {
                                                    is_local: false,
                                                    name: String::new(),
                                                    is_dir: true,
                                                    position: ev.position,
                                                });
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .when_some(
                                        view.inline_create.as_ref().filter(|c| !c.is_local).cloned(),
                                        |el, create| {
                                            el.child(crate::files_view::render_inline_create_row(
                                                &create,
                                                &view.create_focus,
                                                cx,
                                            ))
                                        },
                                    )
                                    .child(
                                        div()
                                            .relative()
                                            .flex_1()
                                            .min_h_0()
                                            .w_full()
                                            .child(
                                                uniform_list(
                                            "winscp-remote-list",
                                            remote_len,
                                            cx.processor(
                                                move |_this, range: std::ops::Range<usize>, _w, cx| {
                                                range
                                                    .map(|ix| {
                                                        let item = &remote_entries[ix];
                                                        let is_sel = remote_selected.as_ref()
                                                            == Some(&item.name);
                                                        let name_c = item.name.clone();
                                                        let is_dir = item.directory;
                                                        let sz_txt = if is_dir {
                                                            "<目录>".to_string()
                                                        } else {
                                                            format_bytes(item.size as f64)
                                                        };
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "wsr-row-{}",
                                                                item.name
                                                            )))
                                                            .h(px(theme::file_row_height()))
                                                            .px(px(10.0))
                                                            .bg(if is_sel {
                                                                theme::accent_subtle()
                                                            } else {
                                                                theme::bg_base()
                                                            })
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .text_size(px(theme::file_font_px()))
                                                            .on_drag(
                                                                DraggedFileItem {
                                                                    is_local: false,
                                                                    name: item.name.clone(),
                                                                },
                                                                |drag, _, _, cx| {
                                                                    cx.new(|_| FileDragGhost {
                                                                        label: format!("↓ {}", drag.name),
                                                                    })
                                                                },
                                                            )
                                                            .on_mouse_down(
                                                                MouseButton::Right,
                                                                cx.listener({
                                                                    let name_ctx = item.name.clone();
                                                                    move |this,
                                                                          ev: &gpui::MouseDownEvent,
                                                                          _,
                                                                          cx| {
                                                                        this.selected =
                                                                            Some(name_ctx.clone());
                                                                        this.context_menu = Some(
                                                                            crate::files_view::FileContextMenu {
                                                                                is_local: false,
                                                                                name: name_ctx.clone(),
                                                                                is_dir,
                                                                                position: ev.position,
                                                                            },
                                                                        );
                                                                        cx.stop_propagation();
                                                                        cx.notify();
                                                                    }
                                                                }),
                                                            )
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(
                                                                    move |this,
                                                                          ev: &gpui::MouseDownEvent,
                                                                          window,
                                                                          cx| {
                                                                        this.active_pane_is_local = false;
                                                                        this.inline_create = None;
                                                                        window.focus(&this.panel_focus, cx);
                                                                        if ev.click_count >= 2 {
                                                                            if name_c == ".." {
                                                                                this.go_up(cx);
                                                                            } else if is_dir {
                                                                                if let Some(sid) =
                                                                                    this.session_id
                                                                                        .clone()
                                                                                {
                                                                                    let next =
                                                                                        join_remote(
                                                                                            &this.remote_path,
                                                                                            &name_c,
                                                                                        );
                                                                                    this.navigate_to(
                                                                                        sid, next, true, cx,
                                                                                    );
                                                                                }
                                                                            } else {
                                                                                let action = this
                                                                                    .bridge
                                                                                    .core
                                                                                    .store
                                                                                    .read()
                                                                                    .preferences
                                                                                    .sftp_double_click_action;
                                                                                this.selected =
                                                                                    Some(name_c.clone());
                                                                                if action == "edit" {
                                                                                    this.open_editor(name_c.clone(), cx);
                                                                                } else {
                                                                                    this.download_selected_remote(cx);
                                                                                }
                                                                            }
                                                                        } else {
                                                                            this.selected =
                                                                                Some(name_c.clone());
                                                                            cx.notify();
                                                                        }
                                                                    },
                                                                ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(6.0))
                                                                    .min_w_0()
                                                                    .child(
                                                                        div()
                                                                            .text_color(if is_dir {
                                                                                theme::accent_blue()
                                                                            } else {
                                                                                theme::text_muted()
                                                                            })
                                                                            .child(if is_dir {
                                                                                "▸"
                                                                            } else {
                                                                                "·"
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        if let Some(rename) = _this
                                                                            .inline_rename
                                                                            .as_ref()
                                                                            .filter(|r| {
                                                                                !r.is_local
                                                                                    && r.original_name
                                                                                        == item.name
                                                                            })
                                                                        {
                                                                            crate::files_view::render_inline_rename_input(
                                                                                rename,
                                                                                &_this.rename_focus,
                                                                                cx,
                                                                            )
                                                                            .into_any_element()
                                                                        } else {
                                                                            div()
                                                                                .truncate()
                                                                                .text_color(
                                                                                    theme::text_primary(),
                                                                                )
                                                                                .child(item.name.clone())
                                                                                .into_any_element()
                                                                        },
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.0))
                                                                    .text_color(theme::text_muted())
                                                                    .flex_shrink_0()
                                                                    .child(sz_txt),
                                                            )
                                                    })
                                                    .collect()
                                            },
                                        ),
                                    )
                                    .track_scroll(&view.remote_scroll)
                                    .size_full(),
                                )
                                .child(crate::ui::widgets::render_vertical_scrollbar(
                                    "wsr-list-sb",
                                    &view.remote_scroll.0.borrow().base_handle.clone(),
                                )),
                                    ),
                            )
                        })
                        .when(bookmarks_open, |el| {
                            let sid_bm = view.session_id.clone();
                            el.child(
                                div()
                                    .id("ws-bm-dropdown")
                                    .absolute()
                                    .top(px(31.0))
                                    .left(px(8.0))
                                    .w(px(220.0))
                                    .p(px(4.0))
                                    .rounded(px(8.0))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .occlude()
                                    .child(winscp_btn(
                                        "ws-bm-star",
                                        if is_bookmarked {
                                            "取消收藏当前目录"
                                        } else {
                                            "★ 收藏当前目录"
                                        },
                                        has_session,
                                        true,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_bookmark(cx);
                                        }),
                                    ))
                                    .children(bookmarks.into_iter().enumerate().map(|(i, bm)| {
                                        let bm_go = bm.clone();
                                        let s_go = sid_bm.clone();
                                        div()
                                            .id(SharedString::from(format!("ws-bm-{i}")))
                                            .h(px(26.0))
                                            .px(px(8.0))
                                            .rounded(px(5.0))
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .text_size(px(12.0))
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(bm)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.bookmarks_open = false;
                                                    if let Some(s) = s_go.clone() {
                                                        this.navigate_to(s, bm_go.clone(), true, cx);
                                                    }
                                                }),
                                            )
                                    })),
                            )
                        }),
                ),
        )
        // FileZilla-style Bottom Transfer Queue
        .when(view.queue_open, |el| {
            let staged_count = view.staged_queue.len();
            let active_jobs: Vec<_> = jobs
                .iter()
                .filter(|j| matches!(j["status"].as_str(), Some("queued" | "running" | "canceling")))
                .cloned()
                .collect();
            let failed_jobs: Vec<_> = jobs
                .iter()
                .filter(|j| matches!(j["status"].as_str(), Some("failed" | "canceled")))
                .cloned()
                .collect();
            let completed_jobs: Vec<_> = jobs
                .iter()
                .filter(|j| j["status"].as_str() == Some("completed"))
                .cloned()
                .collect();
            let queued_total = staged_count + active_jobs.len();
            let failed_total = failed_jobs.len();
            let done_total = completed_jobs.len();
            let q_tab = view.queue_tab;
            let q_sel = view.selected_queue_id.clone();
            let staged_snapshot = view.staged_queue.clone();

            let tab_btn = |id: &'static str, label: String, tab: QueueTab, cx: &mut Context<FilesView>| {
                let active = q_tab == tab;
                div()
                    .id(SharedString::from(id))
                    .h(px(22.0))
                    .px(px(10.0))
                    .rounded_t(px(4.0))
                    .bg(if active { theme::bg_base() } else { theme::bg_surface() })
                    .border_1()
                    .border_color(if active { theme::accent_mint() } else { theme::border_subtle() })
                    .hover(|s| s.bg(theme::bg_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .font_weight(if active {
                        gpui::FontWeight::SEMIBOLD
                    } else {
                        gpui::FontWeight::NORMAL
                    })
                    .text_color(if active {
                        theme::text_primary()
                    } else {
                        theme::text_secondary()
                    })
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.queue_tab = tab;
                            cx.notify();
                        }),
                    )
            };

            el.child(
                div()
                    .id("ws-queue-panel")
                    .h(px(queue_height))
                    .flex_shrink_0()
                    .bg(theme::bg_base())
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    // Vertical drag resizer handle
                    .child(
                        div()
                            .id("ws-queue-resizer")
                            .h(px(5.0))
                            .w_full()
                            .cursor_row_resize()
                            .bg(theme::bg_surface())
                            .hover(|s| s.bg(theme::accent_mint()))
                            .flex_shrink_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                    this.resizing_queue = true;
                                    this.resize_start_y = f32::from(ev.position.y);
                                    this.resize_start_h = this.queue_height;
                                    cx.stop_propagation();
                                }),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.queue_context_menu = Some(QueueContextMenu {
                                item_id: this.selected_queue_id.clone(),
                                is_staged: this
                                    .selected_queue_id
                                    .as_deref()
                                    .is_some_and(|id| this.staged_queue.iter().any(|s| s.id == id)),
                                position: ev.position,
                            });
                            cx.notify();
                            cx.stop_propagation();
                        }),
                    )
                    // Column Headers (matching Image 1)
                    .child(
                        div()
                            .h(px(22.0))
                            .px(px(8.0))
                            .bg(theme::bg_surface())
                            .border_b_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .flex_shrink_0()
                            .child(div().flex_1().min_w_0().truncate().child(tr("服务器/本地文件", "Local File")))
                            .child(div().w(px(40.0)).flex_shrink_0().child(tr("方向", "Dir")))
                            .child(div().flex_1().min_w_0().truncate().child(tr("远程文件", "Remote File")))
                            .child(div().w(px(72.0)).flex_shrink_0().child(tr("大小", "Size")))
                            .child(div().w(px(130.0)).flex_shrink_0().child(tr("状态", "Status"))),
                    )
                    // Scrollable Body
                    .child(
                        div()
                            .id("ws-q-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .when(q_tab == QueueTab::Queued, |el| {
                                el.children(staged_snapshot.into_iter().map(|st| {
                                    let id_sel = st.id.clone();
                                    let id_ctx = st.id.clone();
                                    let is_sel = q_sel.as_deref() == Some(st.id.as_str());
                                    let dir_str = if st.upload { "→ 上传" } else { "← 下载" };
                                    div()
                                        .id(SharedString::from(format!("qst-{}", st.id)))
                                        .h(px(22.0))
                                        .px(px(8.0))
                                        .bg(if is_sel { theme::accent_subtle() } else { theme::bg_base() })
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .text_size(px(11.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.selected_queue_id = Some(id_sel.clone());
                                                cx.notify();
                                            }),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                                this.selected_queue_id = Some(id_ctx.clone());
                                                this.queue_context_menu = Some(QueueContextMenu {
                                                    item_id: Some(id_ctx.clone()),
                                                    is_staged: true,
                                                    position: ev.position,
                                                });
                                                cx.notify();
                                                cx.stop_propagation();
                                            }),
                                        )
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(st.local_path.display().to_string()))
                                        .child(div().w(px(40.0)).flex_shrink_0().text_color(if st.upload { theme::accent_mint() } else { theme::accent_blue() }).child(dir_str))
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(st.remote_path))
                                        .child(div().w(px(72.0)).flex_shrink_0().text_color(theme::text_muted()).child(format_bytes(st.size as f64)))
                                        .child(div().w(px(130.0)).flex_shrink_0().truncate().text_color(theme::status_warn()).child(tr("待处理", "Pending")))
                                }))
                                .children(active_jobs.into_iter().map(|job| {
                                    let jid = job["id"].as_str().unwrap_or("").to_string();
                                    let jid_sel = jid.clone();
                                    let jid_ctx = jid.clone();
                                    let is_sel = q_sel.as_deref() == Some(jid.as_str());
                                    let upload = job["upload"].as_bool().unwrap_or(false);
                                    let local_p = job["localPath"].as_str().or_else(|| job["label"].as_str()).unwrap_or("-").to_string();
                                    let remote_p = job["remotePath"].as_str().unwrap_or("-").to_string();
                                    let done = job["done"].as_u64().unwrap_or(0);
                                    let total = job["total"].as_u64().unwrap_or(0);
                                    let speed = job["speedBps"].as_u64().unwrap_or(0);
                                    let pct = if total > 0 { format!("{:.0}%", (done as f64 / total as f64 * 100.0).min(100.0)) } else { "…".into() };
                                    let status_txt = if speed > 0 { format!("{pct} · {}", theme::format_rate(speed as f64)) } else { format!("传输中 {pct}") };
                                    div()
                                        .id(SharedString::from(format!("qact-{jid}")))
                                        .h(px(22.0))
                                        .px(px(8.0))
                                        .bg(if is_sel { theme::accent_subtle() } else { theme::bg_base() })
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .text_size(px(11.0))
                                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            this.selected_queue_id = Some(jid_sel.clone());
                                            cx.notify();
                                        }))
                                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                            this.selected_queue_id = Some(jid_ctx.clone());
                                            this.queue_context_menu = Some(QueueContextMenu {
                                                item_id: Some(jid_ctx.clone()),
                                                is_staged: false,
                                                position: ev.position,
                                            });
                                            cx.notify();
                                            cx.stop_propagation();
                                        }))
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(local_p))
                                        .child(div().w(px(40.0)).flex_shrink_0().text_color(if upload { theme::accent_mint() } else { theme::accent_blue() }).child(if upload { "→ 上传" } else { "← 下载" }))
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(remote_p))
                                        .child(div().w(px(72.0)).flex_shrink_0().text_color(theme::text_muted()).child(if total > 0 { format_bytes(total as f64) } else { "-".into() }))
                                        .child(div().w(px(130.0)).flex_shrink_0().truncate().text_color(theme::accent_mint()).child(status_txt))
                                }))
                            })
                            .when(q_tab == QueueTab::Failed, |el| {
                                el.children(failed_jobs.into_iter().map(|job| {
                                    let upload = job["upload"].as_bool().unwrap_or(false);
                                    let local_p = job["localPath"].as_str().or_else(|| job["label"].as_str()).unwrap_or("-").to_string();
                                    let remote_p = job["remotePath"].as_str().unwrap_or("-").to_string();
                                    let total = job["total"].as_u64().unwrap_or(0);
                                    let err = job["error"].as_str().unwrap_or("已取消").to_string();
                                    div()
                                        .h(px(22.0))
                                        .px(px(8.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .text_size(px(11.0))
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(local_p))
                                        .child(div().w(px(40.0)).flex_shrink_0().text_color(theme::status_crit()).child(if upload { "→ 上传" } else { "← 下载" }))
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(remote_p))
                                        .child(div().w(px(72.0)).flex_shrink_0().text_color(theme::text_muted()).child(if total > 0 { format_bytes(total as f64) } else { "-".into() }))
                                        .child(div().w(px(130.0)).flex_shrink_0().truncate().text_color(theme::status_crit()).child(err))
                                }))
                            })
                            .when(q_tab == QueueTab::Completed, |el| {
                                el.children(completed_jobs.into_iter().map(|job| {
                                    let upload = job["upload"].as_bool().unwrap_or(false);
                                    let local_p = job["localPath"].as_str().or_else(|| job["label"].as_str()).unwrap_or("-").to_string();
                                    let remote_p = job["remotePath"].as_str().unwrap_or("-").to_string();
                                    let total = job["total"].as_u64().unwrap_or(0);
                                    div()
                                        .h(px(22.0))
                                        .px(px(8.0))
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .text_size(px(11.0))
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(local_p))
                                        .child(div().w(px(40.0)).flex_shrink_0().text_color(if upload { theme::accent_mint() } else { theme::accent_blue() }).child(if upload { "→ 上传" } else { "← 下载" }))
                                        .child(div().flex_1().min_w_0().truncate().text_color(theme::text_primary()).child(remote_p))
                                        .child(div().w(px(72.0)).flex_shrink_0().text_color(theme::text_muted()).child(if total > 0 { format_bytes(total as f64) } else { "-".into() }))
                                        .child(div().w(px(130.0)).flex_shrink_0().truncate().text_color(theme::accent_mint()).child(tr("已完成", "Completed")))
                                }))
                            }),
                    )
                    // Bottom Tab Strip (matching Image 1)
                    .child(
                        div()
                            .h(px(26.0))
                            .px(px(8.0))
                            .bg(theme::bg_surface())
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(tab_btn("qtab-queued", format!("{} ({queued_total})", tr("列队的文件", "Queued Files")), QueueTab::Queued, cx))
                                    .child(tab_btn("qtab-failed", format!("{} ({failed_total})", tr("传输失败", "Failed Transfers")), QueueTab::Failed, cx))
                                    .child(tab_btn("qtab-done", format!("{} ({done_total})", tr("成功的传输", "Successful Transfers")), QueueTab::Completed, cx)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .when(staged_count > 0, |el| {
                                        el.child(winscp_btn(
                                            "ws-q-process",
                                            tr("处理队列", "Process Queue"),
                                            true,
                                            true,
                                            cx.listener(|this, _, _, cx| {
                                                this.process_staged_queue(cx);
                                            }),
                                        ))
                                    })
                                    .child(winscp_btn(
                                        "ws-q-clear",
                                        tr("停止/清空", "Stop/Clear"),
                                        true,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.stop_and_clear_queue(cx);
                                        }),
                                    )),
                            ),
                    ),
            )
        })
        // Queue Right-Click Context Menu (matching Image 2, without post-queue action)
        .when_some(view.queue_context_menu.clone(), |el, qmenu| {
            let b = view.container_bounds.lock().map(|g| *g).unwrap_or_default();
            let menu_w: f32 = 220.0;
            let menu_h: f32 = 210.0;
            let (rel_x, rel_y) = if b.size.width > px(1.0) && b.size.height > px(1.0) {
                let max_x = (f32::from(b.size.width) - menu_w - 8.0).max(8.0);
                let max_y = (f32::from(b.size.height) - menu_h - 8.0).max(8.0);
                (
                    f32::from(qmenu.position.x - b.origin.x).clamp(8.0, max_x),
                    f32::from(qmenu.position.y - b.origin.y).clamp(8.0, max_y),
                )
            } else {
                (
                    f32::from(qmenu.position.x).max(8.0),
                    f32::from(qmenu.position.y).max(8.0),
                )
            };
            let has_sel = qmenu.item_id.is_some();
            let cur_policy = view.bridge.core.store.read().preferences.sftp_conflict_policy;
            let policy_label = match cur_policy.as_str() {
                "skip" => tr("跳过", "Skip"),
                "ask" => tr("询问", "Ask"),
                _ => tr("覆盖", "Overwrite"),
            };
            type QueueAction = Box<dyn Fn(&mut FilesView, &mut Context<FilesView>)>;
            let qitem = |id: &'static str, label: String, enabled: bool, handler: QueueAction, cx: &mut Context<FilesView>| {
                div()
                    .id(SharedString::from(id))
                    .h(px(26.0))
                    .px(px(10.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .text_size(px(12.0))
                    .text_color(if enabled { theme::text_primary() } else { theme::text_muted() })
                    .when(enabled, |el| {
                        el.hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.queue_context_menu = None;
                                    handler(this, cx);
                                }),
                            )
                    })
                    .child(label)
            };
            el.child(
                div()
                    .id("queue-ctx-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.queue_context_menu = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| {
                            this.queue_context_menu = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id("queue-ctx-card")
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
                            .child(qitem("qctx-proc", tr("处理队列(Q)", "Process Queue").into(), !view.staged_queue.is_empty(), Box::new(|this, cx| this.process_staged_queue(cx)), cx))
                            .child(qitem("qctx-stop", tr("停止并删除所有(A)", "Stop & Remove All").into(), true, Box::new(|this, cx| this.stop_and_clear_queue(cx)), cx))
                            .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                            .child(qitem("qctx-rm", tr("移除选定(R)", "Remove Selected").into(), has_sel, Box::new(|this, cx| this.remove_selected_queue_item(cx)), cx))
                            .child(
                                div()
                                    .id("qctx-policy-wrap")
                                    .relative()
                                    .h(px(26.0))
                                    .px(px(10.0))
                                    .rounded(px(5.0))
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(12.0))
                                    .text_color(theme::text_primary())
                                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                        if *hovered && !this.policy_submenu_open {
                                            this.policy_submenu_open = true;
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.policy_submenu_open = !this.policy_submenu_open;
                                            cx.notify();
                                        }),
                                    )
                                    .child(format!("{}: {policy_label}", tr("对已存在文件", "If Exists")))
                                    .child("▸")
                                    .when(policy_submenu_open, |el| {
                                        let opt = |id: &'static str, key: &'static str, lbl: &'static str, cx: &mut Context<FilesView>| {
                                            let active = cur_policy == key;
                                            div()
                                                .id(SharedString::from(id))
                                                .h(px(24.0))
                                                .px(px(8.0))
                                                .rounded(px(4.0))
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .cursor_pointer()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .text_size(px(12.0))
                                                .text_color(if active { theme::accent_mint() } else { theme::text_primary() })
                                                .child(lbl)
                                                .when(active, |el| el.child("✓"))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let _ = this.bridge.core.store.update(|c| {
                                                            c.preferences.sftp_conflict_policy = key.into();
                                                            Ok(())
                                                        });
                                                        this.bridge.core.transfers.set_conflict_policy(key);
                                                        this.policy_submenu_open = false;
                                                        this.queue_context_menu = None;
                                                        cx.notify();
                                                    }),
                                                )
                                        };
                                        el.child(
                                            div()
                                                .id("qctx-policy-submenu")
                                                .absolute()
                                                .left(px(208.0))
                                                .top(px(-4.0))
                                                .w(px(110.0))
                                                .p(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(theme::bg_elevated())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .occlude()
                                                .child(opt("qpol-overwrite", "overwrite", tr("覆盖", "Overwrite"), cx))
                                                .child(opt("qpol-skip", "skip", tr("跳过", "Skip"), cx))
                                                .child(opt("qpol-ask", "ask", tr("询问", "Ask"), cx)),
                                        )
                                    }),
                            )
                            .child(qitem("qctx-exp", tr("导出(X)...", "Export...").into(), true, Box::new(|this, cx| this.export_queue(cx)), cx)),
                    ),
            )
        })
        .when_some(view.context_menu.clone(), |el, menu| {
            let b = view.container_bounds.lock().map(|g| *g).unwrap_or_default();
            let has_clip = view.file_clipboard.is_some();
            el.child(crate::files_view::render_file_context_menu(menu, b, has_clip, false, cx))
        })
        .when_some(view.props_modal.clone(), |el, modal| {
            el.child(crate::files_view::render_properties_modal(view, modal, cx))
        })
        .when_some(view.delete_confirm.clone(), |el, dm| {
            el.child(crate::files_view::render_delete_confirm_modal(dm, cx))
        })
}

fn pane_table_header(name_label: &'static str, size_label: &'static str) -> impl IntoElement {
    div()
        .h(px(24.0))
        .px(px(10.0))
        .bg(theme::bg_surface())
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(11.0))
        .text_color(theme::text_muted())
        .flex_shrink_0()
        .child(name_label)
        .child(size_label)
}

fn winscp_btn(
    id: &str,
    label: &str,
    enabled: bool,
    primary: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id.to_string()))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .flex_shrink_0()
        .text_size(px(11.0))
        .bg(if primary && enabled {
            theme::accent_mint()
        } else {
            theme::bg_elevated()
        })
        .text_color(if primary && enabled {
            theme::bg_base()
        } else if enabled {
            theme::text_primary()
        } else {
            theme::text_muted()
        })
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| {
                    if primary {
                        s.opacity(0.92)
                    } else {
                        s.bg(theme::bg_hover())
                    }
                })
                .on_mouse_down(MouseButton::Left, on_click)
        })
        .child(label.to_string())
}

fn ws_svg_btn(
    id: &str,
    kind: Icon,
    tooltip_text: &'static str,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    ws_svg_btn_enabled(id, kind, tooltip_text, true, on_click)
}

fn ws_svg_btn_enabled(
    id: &str,
    kind: Icon,
    tooltip_text: &'static str,
    enabled: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let fg = if enabled {
        theme::text_secondary()
    } else {
        theme::border_subtle()
    };
    div()
        .id(SharedString::from(id.to_string()))
        .w(px(24.0))
        .h(px(24.0))
        .rounded(px(5.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .tooltip(tip(tooltip_text))
        .child(icon(kind, 13.0, fg))
        .when(enabled, |el| {
            el.hover(|s| s.bg(theme::bg_hover()))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, on_click)
        })
}
