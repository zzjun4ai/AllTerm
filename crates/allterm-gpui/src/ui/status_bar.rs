use crate::app::{AllTermApp, AuxTab, SettingsTab};
use crate::i18n::{is_en, tr};
use crate::terminal::SessionStatus;
use crate::theme;
use crate::tooltip::tip;
use crate::ui::widgets::sync_badge;
use allterm_core::store::Protocol;
use gpui::{div, prelude::*, px, Context, MouseButton};

pub type FocusedStatusInfo = (String, Protocol, SessionStatus, Option<(u16, u16)>, bool);

/// Standardized 24px flat status bar following `02-ui-design-system.md`:
/// - Left: SyncBadge (WebDAV / S3 / Gist / GitHub) + Update Available pill + active session / ready summary
/// - Right: GPU summary pill + Server CPU% + terminal grid size + Encoding + Term type
pub fn render_status_bar(
    app: &AllTermApp,
    focused_status_info: Option<&FocusedStatusInfo>,
    active_ssh_count: usize,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let sync_status = app
        .bridge
        .core
        .sync
        .status(&app.bridge.core.dav, &app.bridge.core.store);
    let sync_configured =
        allterm_core::cloud_sync::CloudSync::is_configured(&app.bridge.core.store);
    let provider_label = if sync_configured {
        app.sync_provider.short_label()
    } else {
        tr("同步", "Sync")
    };
    let update_tag = app
        .update_releases
        .first()
        .map(|r| r.tag_name.clone());

    let latest_sample = app
        .active_ssh_monitor_target(cx)
        .and_then(|(pid, _, _)| app.bridge.core.monitor.latest(&pid));

    let gpu_pill = latest_sample.as_ref().and_then(|s| {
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

    let cpu_pill = latest_sample.as_ref().map(|s| {
        let cpu = s.host.cpu_percent;
        let level = if cpu >= 85.0 {
            theme::status_crit()
        } else if cpu >= 60.0 {
            theme::status_warn()
        } else {
            theme::status_ok()
        };
        (level, format!("CPU {cpu:.1}%"))
    });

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
                    &sync_status,
                    provider_label,
                    sync_configured,
                    cx.listener(|this, _, _, cx| {
                        this.section = crate::app::ActiveSection::Settings;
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
                            .rounded(px(6.0))
                            .bg(theme::accent_subtle())
                            .hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_color(theme::accent_mint())
                            .tooltip(tip(tr("点击打开选择性更新窗口", "Click to open selective updater")))
                            .child(crate::icons::icon(
                                crate::icons::Icon::CircleArrowUp,
                                12.0,
                                theme::accent_mint(),
                            ))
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
                .child(match cpu_pill {
                    Some((color, label)) => div()
                        .id("sb-cpu-pill")
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme::bg_elevated())
                        .hover(|s| s.bg(theme::bg_hover()))
                        .cursor_pointer()
                        .text_color(color)
                        .tooltip(tip(tr(
                            "服务器实时 CPU 占用，点击打开监控面板",
                            "Server CPU usage, click to open monitor",
                        )))
                        .child(label)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.open_aux_panel(AuxTab::Monitor, cx);
                            }),
                        )
                        .into_any_element(),
                    None => div().text_color(theme::text_muted()).child("CPU --").into_any_element(),
                })
                .child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme::bg_elevated())
                        .text_color(theme::text_secondary())
                        .child("UTF-8"),
                )
                .child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme::bg_elevated())
                        .text_color(theme::text_muted())
                        .child("xterm-256color"),
                ),
        )
}
