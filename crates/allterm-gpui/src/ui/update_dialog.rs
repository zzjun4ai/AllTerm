use crate::app::AllTermApp;
use crate::i18n::tr;
use crate::theme;
use crate::ui::widgets::{modal_backdrop_sized, setting_pill};
use allterm_core::updater::{SelectableComponent, UpdateChannel, CURRENT_VERSION};
use gpui::{div, prelude::*, px, Context, MouseButton, SharedString};

/// Selective Update Dialog following `07-github-selective-update.md` §4:
/// - Top: target version switcher + channel badge (Stable / Beta)
/// - Middle: scrollable release notes (max-h 180px)
/// - Component checklist: `core` required/locked + optional components with right-aligned size
/// - Progress bar when downloading
/// - Footer: ghost "Skip version" on left; secondary "Later" + single primary "Download & Install" on right
pub fn render_update_dialog(
    app: &AllTermApp,
    cx: &mut Context<AllTermApp>,
) -> gpui::AnyElement {
    let selected_idx = app
        .update_selected_idx
        .min(app.update_releases.len().saturating_sub(1));
    let release = app.update_releases.get(selected_idx);
    let tag_name = release
        .map(|r| r.tag_name.clone())
        .unwrap_or_else(|| format!("v{CURRENT_VERSION}"));
    let notes = release
        .and_then(|r| r.body.clone())
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| tr("暂无更新日志说明。", "No release notes provided.").to_string());
    let channel_label = match app.updater_cfg.channel {
        UpdateChannel::Stable => "Stable",
        UpdateChannel::Beta => "Beta",
    };

    let downloading = app.update_downloading;
    let progress = app.update_progress;
    let status_msg = app.update_status.clone();
    let release_tags: Vec<String> = app
        .update_releases
        .iter()
        .take(4)
        .map(|r| r.tag_name.clone())
        .collect();
    let components: Vec<SelectableComponent> = app.update_components.clone();

    modal_backdrop_sized(
        tr("发现新版本 · 选择性更新", "Software Update · Selective"),
        560.0,
        Some(460.0),
        cx.listener(|this, _, _, cx| {
            this.update_dialog_open = false;
            cx.notify();
        }),
        div()
            .id("update-dialog-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_size(px(theme::ui_font_sm_px()))
            // Top: version selector + channel badge
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .children(release_tags.into_iter().enumerate().map(|(idx, rtag)| {
                                setting_pill(
                                    &format!("upd-ver-{rtag}"),
                                    &rtag,
                                    idx == selected_idx,
                                    cx.listener(move |this, _, _, cx| {
                                        this.select_update_release(idx, cx);
                                    }),
                                )
                            })),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(theme::bg_base())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .text_size(px(11.0))
                            .text_color(theme::text_secondary())
                            .child(format!("{channel_label} · v{CURRENT_VERSION} → {tag_name}")),
                    ),
            )
            // Middle: release notes (max height 180px)
            .child(
                div()
                    .id("upd-notes-box")
                    .max_h(px(180.0))
                    .overflow_y_scroll()
                    .p(px(12.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_base())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .text_color(theme::text_secondary())
                    .child(notes),
            )
            // Selectable components checklist
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .child(tr("选择要更新的模块", "Components to Update")),
                    )
                    .when(components.is_empty(), |el| {
                        el.child(
                            div()
                                .p(px(8.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_base())
                                .text_color(theme::text_muted())
                                .child(tr(
                                    "当前平台未找到匹配的预编译包，请前往 GitHub Release 手动下载。",
                                    "No matching binary asset found for this platform.",
                                )),
                        )
                    })
                    .children(components.into_iter().map(|comp| {
                        let comp_id = comp.id.clone();
                        let required = comp.required;
                        let checked = comp.checked;
                        let size_str = theme::format_bytes(comp.size_bytes as f64);
                        div()
                            .id(SharedString::from(format!("upd-comp-{}", comp.id)))
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(theme::bg_base())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .justify_between()
                            .when(!required, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.toggle_update_component(&comp_id, cx);
                                        }),
                                    )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .w(px(14.0))
                                            .h(px(14.0))
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(if checked {
                                                theme::accent_mint()
                                            } else {
                                                theme::border_subtle()
                                            })
                                            .bg(if checked {
                                                theme::accent_mint()
                                            } else {
                                                theme::bg_surface()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(10.0))
                                            .text_color(theme::bg_base())
                                            .child(if checked { "✓" } else { "" }),
                                    )
                                    .child(
                                        div()
                                            .text_color(theme::text_primary())
                                            .child(comp.label.clone()),
                                    )
                                    .when(required, |el| {
                                        el.child(
                                            div()
                                                .px(px(4.0))
                                                .rounded(px(4.0))
                                                .bg(theme::bg_elevated())
                                                .text_size(px(10.0))
                                                .text_color(theme::text_muted())
                                                .child(tr("必选", "Required")),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_color(theme::text_muted())
                                    .child(format!("v{} · {size_str}", comp.version)),
                            )
                    })),
            )
            // Download progress bar
            .when(downloading, |el| {
                let (done, total) = progress;
                let pct = if total > 0 {
                    ((done as f32 / total as f32) * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(px(11.0))
                                .text_color(theme::text_secondary())
                                .child(format!(
                                    "{} {:.0}%",
                                    tr("正在下载更新...", "Downloading..."),
                                    pct
                                ))
                                .child(format!(
                                    "{} / {}",
                                    theme::format_bytes(done as f64),
                                    theme::format_bytes(total as f64)
                                )),
                        )
                        .child(
                            div()
                                .h(px(6.0))
                                .w_full()
                                .rounded(px(4.0))
                                .bg(theme::bg_base())
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(pct / 100.0))
                                        .rounded(px(4.0))
                                        .bg(theme::accent_mint()),
                                ),
                        ),
                )
            })
            .when_some(status_msg, |el, msg| {
                el.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme::text_secondary())
                        .child(msg),
                )
            })
            // Footer actions: ghost Skip | secondary Later + single primary Download & Install
            .child(
                div()
                    .pt(px(4.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("upd-skip-btn")
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .text_color(theme::text_muted())
                            .child(tr("跳过此版本", "Skip Version"))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.skip_current_update(&tag_name, cx);
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("upd-later-btn")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(theme::bg_base())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .cursor_pointer()
                                    .text_color(theme::text_primary())
                                    .child(tr("稍后提醒", "Remind Later"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.update_dialog_open = false;
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .id("upd-install-btn")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(theme::accent_mint())
                                    .hover(|s| s.opacity(0.92))
                                    .cursor_pointer()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::bg_base())
                                    .child(if downloading {
                                        tr("下载中...", "Downloading...")
                                    } else {
                                        tr("下载并安装", "Download & Install")
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            if !this.update_downloading {
                                                this.start_update_download(cx);
                                            }
                                        }),
                                    ),
                            ),
                    ),
            ),
    )
    .into_any_element()
}
