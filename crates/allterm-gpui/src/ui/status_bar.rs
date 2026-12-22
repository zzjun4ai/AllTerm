use crate::app::{AllTermApp, AuxTab, SettingsTab};
use crate::i18n::{is_en, tr};
use crate::terminal::SessionStatus;
use crate::theme;
use crate::tooltip::tip;
use crate::ui::widgets::sync_badge;
use allterm_core::store::Protocol;
use allterm_core::updater::CURRENT_VERSION;
use gpui::{div, prelude::*, px, Context, MouseButton};

pub type FocusedStatusInfo = (String, Protocol, SessionStatus, Option<(u16, u16)>, bool);

/// Standardized 24px flat status bar following `02-ui-design-system.md` §5.4:
/// - Left: WebDAV SyncBadge + Update Available pill + active session / ready summary
/// - Right: GPU summary pill + terminal grid size + RAM usage + version
pub fn render_status_bar(
    app: &AllTermApp,
    focused_status_info: Option<&FocusedStatusInfo>,
    active_ssh_count: usize,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let dav_status = app.bridge.core.dav.status();
    let has_webdav = !app.webdav_url.trim().is_empty();
    let update_tag = app
        .update_releases
        .first()
        .map(|r| r.tag_name.clone());

    let gpu_pill = app
        .active_ssh_monitor_target(cx)
        .and_then(|(pid, _, _)| app.bridge.core.monitor.latest(&pid))
        .and_then(|s| {
            let (tot, idle, util, used, _free, vram) = s.gpu_summary();
            if tot == 0 {
                None
            } else {
                let vpct = if vram > 0.0 {
                    (100.0 * used / vram).min(100.0)
                } else {
                    0.0
                };
                Some((
                    idle > 0,
                    format!("GPU 空闲 {idle}/{tot} · 显存 {vpct:.0}% · 算力 {util:.0}%"),
                ))
            }
        });

    let ram_label = app
        .cached_ram_mb
        .map(|mb| format!("RAM {mb}MB"));

    div()
        .h(px(24.0))
        .px(px(12.0))
        .bg(theme::bg_surface())
        .border_t_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(11.0))
        .text_color(theme::text_muted())
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(sync_badge(
                    &dav_status,
                    has_webdav,
                    cx.listener(|this, _, _, cx| {
                        this.settings_open = true;
                        this.settings_tab = SettingsTab::Sync;
                        cx.notify();
                    }),
                ))
                .when_some(update_tag, |el, tag| {
                    el.child(
                        div()
                            .id("sb-update-badge")
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::accent_subtle())
                            .hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_color(theme::accent_mint())
                            .tooltip(tip(tr("点击打开选择性更新窗口", "Click to open selective updater")))
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded(px(99.0))
                                    .bg(theme::accent_mint()),
                            )
                            .child(format!("{} {tag}", tr("更新可用", "Update")))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open_update_dialog(cx);
                                }),
                            ),
                    )
                })
                .child(div().w(px(1.0)).h(px(12.0)).bg(theme::border_subtle()))
                .child(match focused_status_info {
                    Some((name, proto, status, _, is_remote)) => {
                        let proto_str = if *is_remote {
                            format!("{proto:?}").to_uppercase()
                        } else {
                            "LOCAL".into()
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded(px(99.0))
                                    .bg(status.color()),
                            )
                            .child(
                                div()
                                    .text_color(theme::text_primary())
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(name.clone()),
                            )
                            .child(format!("{proto_str} · {}", status.label()))
                    }
                    None => div().flex().items_center().gap(px(6.0)).child(if is_en() {
                        format!(
                            "Ready · {} saved · {} active SSH",
                            app.profiles.len(),
                            active_ssh_count
                        )
                    } else {
                        format!(
                            "就绪 · {} 个连接 · {} 个活跃 SSH",
                            app.profiles.len(),
                            active_ssh_count
                        )
                    }),
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .when_some(gpu_pill, |el, (has_idle, text)| {
                    el.child(
                        div()
                            .id("sb-gpu-pill")
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::bg_elevated())
                            .hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .text_color(if has_idle {
                                theme::status_ok()
                            } else {
                                theme::status_warn()
                            })
                            .tooltip(tip(tr(
                                "点击切换右侧实时 GPU 资源面板",
                                "Toggle live GPU monitor panel",
                            )))
                            .child(text)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open_aux_panel(AuxTab::Monitor, cx);
                                }),
                            ),
                    )
                })
                .when_some(
                    focused_status_info.and_then(|(_, _, _, sz, _)| *sz),
                    |el, (cols, rows)| el.child(format!("{cols} × {rows}")),
                )
                .when_some(ram_label, |el, ram| el.child(ram))
                .child(format!("v{CURRENT_VERSION}")),
        )
}
