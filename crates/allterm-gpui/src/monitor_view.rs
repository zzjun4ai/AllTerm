use crate::bridge::AppBridge;
use crate::i18n::{is_en, tr};
use crate::icons::{icon, Icon};
use crate::theme::{self, format_bytes, format_rate, format_uptime, status_color, status_icon};
use crate::tooltip::tip;
use allterm_core::monitor::{ServerSample, StatusLevel, WorkloadKind};
use allterm_core::store::{Profile, Protocol};
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, Bounds, Context, Hsla, MouseButton,
    PathBuilder, Pixels, SharedString, Window,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailTab {
    Disks,
    Processes,
    Docker,
    Systemd,
    Gpu,
    Scripts,
}

impl DetailTab {
    fn label(self) -> &'static str {
        match self {
            Self::Disks => tr("磁盘", "Disks"),
            Self::Processes => tr("进程", "Processes"),
            Self::Docker => tr("Docker 容器", "Docker"),
            Self::Systemd => tr("Systemd 服务", "Systemd"),
            Self::Gpu => tr("显卡 GPU", "GPUs"),
            Self::Scripts => tr("占用脚本", "Scripts"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickScriptMode {
    GpuMem,
    GpuBurn,
    CpuBurn,
    MemHold,
}

pub struct MonitorView {
    pub bridge: Arc<AppBridge>,
    pub selected_server_id: Option<String>,
    pub detail_tab: DetailTab,
    pub collecting_ids: BTreeSet<String>,
    pub auto_poll: bool,
    pub last_error: Option<String>,
    pub quick_script_mode: QuickScriptMode,
    pub workload_gpu_indices: BTreeSet<u32>,
    pub workload_mem_mib: u32,
    pub workload_duration_secs: u32,
    pub workload_cpu_workers: u32,
    pub workload_busy: bool,
    pub workload_output: Option<String>,
}

impl MonitorView {
    pub fn new(bridge: Arc<AppBridge>) -> Self {
        Self {
            bridge,
            selected_server_id: None,
            detail_tab: DetailTab::Gpu,
            collecting_ids: BTreeSet::new(),
            auto_poll: true,
            last_error: None,
            quick_script_mode: QuickScriptMode::GpuMem,
            workload_gpu_indices: BTreeSet::from([0]),
            workload_mem_mib: 4096,
            workload_duration_secs: 0,
            workload_cpu_workers: 4,
            workload_busy: false,
            workload_output: None,
        }
    }

    pub fn run_workload(
        &mut self,
        session_id: Option<String>,
        kind: WorkloadKind,
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = session_id else {
            self.workload_output = Some("请先打开并连接该服务器的 SSH 终端会话".into());
            cx.notify();
            return;
        };
        let Ok(entry) = self.bridge.core.sessions.get(&sid) else {
            self.workload_output = Some("SSH 会话已断开".into());
            cx.notify();
            return;
        };
        if self.workload_busy { return; }
        let kinds = kind.for_gpu_indices(&self.workload_gpu_indices.iter().copied().collect::<Vec<_>>());
        if kinds.is_empty() {
            self.workload_output = Some("请至少选择一张 GPU（可多选）".into());
            cx.notify();
            return;
        }
        self.workload_busy = true;
        self.workload_output = Some("正在远端执行脚本…".into());
        cx.notify();

        let bridge = self.bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let rt = bridge.rt.clone();
        rt.spawn(async move {
            let mut outputs = Vec::new();
            for kind in kinds {
                match bridge.core.monitor.run_workload_on_entry(&entry, &kind).await {
                    Ok(out) => outputs.push(out),
                    Err(error) => outputs.push(format!("执行失败：{error}")),
                }
            }
            let res: Result<String, String> = Ok(outputs.join("\n"));
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |view, cx| {
                view.workload_busy = false;
                view.workload_output = Some(match res {
                    Ok(Ok(out)) => {
                        let trimmed = out.trim();
                        if trimmed.is_empty() {
                            "脚本已执行完成".into()
                        } else {
                            trimmed.to_string()
                        }
                    }
                    Ok(Err(e)) => format!("执行失败：{e}"),
                    Err(_) => "脚本执行任务异常中止".into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn toggle_auto_poll(&mut self, cx: &mut Context<Self>) {
        self.auto_poll = !self.auto_poll;
        cx.notify();
    }

    pub fn is_collecting(&self, server_id: &str) -> bool {
        self.collecting_ids.contains(server_id)
    }

    pub fn collect_all_connected(
        &mut self,
        active_ssh: &std::collections::HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<(String, String)> = active_ssh
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (server_id, sid) in targets {
            if !self.collecting_ids.contains(&server_id) {
                self.trigger_collect(server_id, Some(sid), cx);
            }
        }
    }

    pub fn trigger_collect(
        &mut self,
        server_id: String,
        session_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = session_id else {
            self.last_error = Some("请先打开并连接该服务器的 SSH 终端会话，再采集资源指标".into());
            cx.notify();
            return;
        };

        let Ok(entry) = self.bridge.core.sessions.get(&sid) else {
            self.last_error = Some("SSH 会话已断开".into());
            cx.notify();
            return;
        };

        if !self.collecting_ids.insert(server_id.clone()) {
            return;
        }
        self.last_error = None;
        cx.notify();

        let bridge = self.bridge.clone();
        let server_id_task = server_id.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let rt = bridge.rt.clone();
        rt.spawn(async move {
            let res = bridge
                .core
                .monitor
                .collect_from_entry(&server_id_task, &entry)
                .await;
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |view, cx| {
                view.collecting_ids.remove(&server_id);
                match res {
                    Ok(Ok(_sample)) => {
                        view.last_error = None;
                    }
                    Ok(Err(e)) => {
                        view.last_error = Some(e);
                    }
                    Err(_) => {
                        view.last_error = Some("采集任务异常中止".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

pub fn render_monitor_panel(
    view: &mut MonitorView,
    active_ssh_sessions: &std::collections::HashMap<String, String>,
    on_open_terminal: impl Fn(&Profile, &mut Window, &mut Context<MonitorView>) + Clone + 'static,
    _window: &mut Window,
    cx: &mut Context<MonitorView>,
) -> impl IntoElement {
    let profiles: Vec<Profile> = view
        .bridge
        .core
        .store
        .read()
        .profiles
        .into_iter()
        .filter(|p| p.protocol == Protocol::Ssh)
        .collect();

    let latest_map = view.bridge.core.monitor.all_latest();

    if let Some(server_id) = view.selected_server_id.clone() {
        let profile = profiles.iter().find(|p| p.id == server_id).cloned();
        let sample = latest_map.get(&server_id).cloned();
        let history = view.bridge.core.monitor.history(&server_id);
        let session_id = active_ssh_sessions.get(&server_id).cloned();

        return render_server_detail(
            view,
            server_id,
            profile,
            sample,
            history,
            session_id,
            on_open_terminal,
            cx,
        )
        .into_any_element();
    }

    // Fleet Overview
    let mut grouped: BTreeMap<String, Vec<Profile>> = BTreeMap::new();
    for p in profiles {
        grouped.entry(p.group.clone()).or_default().push(p);
    }

    div()
        .id("monitor-overview")
        .flex()
        .flex_col()
        .size_full()
        .p(px(20.0))
        .gap(px(16.0))
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(tr("服务器资源概览", "Server Fleet Overview")),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme::text_muted())
                                .child(tr(
                                    "基于已有 SSH 会话免安装实时采集 CPU、内存、磁盘、进程、Docker、Systemd 与 GPU",
                                    "Agentless live telemetry over active SSH sessions: GPU, CPU, Memory, Disk, Processes, Docker & Systemd",
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .text_xs()
                                .text_color(theme::text_primary())
                                .child(format!(
                                    "已连接 SSH 会话: {}",
                                    active_ssh_sessions.len()
                                )),
                        ),
                ),
        )
        .when_some(view.last_error.clone(), |el, err| {
            el.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb_alpha(0xf48f91, 0.14))
                    .border_1()
                    .border_color(theme::status_crit())
                    .text_xs()
                    .text_color(theme::status_crit())
                    .child(err),
            )
        })
        .when(grouped.is_empty(), |el| {
            el.child(
                div()
                    .p(px(24.0))
                    .rounded(px(8.0))
                    .bg(theme::bg_surface())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .text_sm()
                    .text_color(theme::text_muted())
                    .child("暂无已保存的 SSH 服务器配置。请先在左侧添加 SSH 连接。"),
            )
        })
        .children(grouped.into_iter().map(|(group, items)| {
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_muted())
                        .child(format!("分组 · {group}")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(12.0))
                        .children(items.into_iter().map(|p| {
                            let sample = latest_map.get(&p.id).cloned();
                            let active_sid = active_ssh_sessions.get(&p.id).cloned();
                            let level = sample
                                .as_ref()
                                .map(ServerSample::overall_level)
                                .unwrap_or(if active_sid.is_some() {
                                    StatusLevel::Normal
                                } else {
                                    StatusLevel::Offline
                                });

                            let pid_detail = p.id.clone();
                            let pid_collect = p.id.clone();
                            let sid_collect = active_sid.clone();
                            let prof_open = p.clone();
                            let on_open = on_open_terminal.clone();

                            div()
                                .w(px(320.0))
                                .p(px(14.0))
                                .rounded(px(8.0))
                                .bg(theme::bg_surface())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(theme::text_primary())
                                                        .child(p.name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_muted())
                                                        .child(format!(
                                                            "{}@{}:{}",
                                                            p.username, p.host, p.port
                                                        )),
                                                ),
                                        )
                                        .child(status_badge(level, active_sid.is_some(), sample.is_some())),
                                )
                                .child(match &sample {
                                    Some(s) if s.host.online => {
                                        let (g_tot, g_idle, g_util, g_used, g_free, g_vram) =
                                            s.gpu_summary();
                                        let g_vram_pct = if g_vram > 0.0 {
                                            (100.0 * g_used / g_vram).min(100.0)
                                        } else {
                                            0.0
                                        };
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.0))
                                            .when(g_tot > 0, |el| {
                                                el.child(metric_bar_row(
                                                    &format!("GPU显存 (空闲{g_idle}/{g_tot})"),
                                                    g_vram_pct,
                                                    85.0,
                                                    95.0,
                                                ))
                                            })
                                            .child(metric_bar_row("CPU", s.host.cpu_percent, 85.0, 95.0))
                                            .child(metric_bar_row("内存", s.host.mem_percent, 85.0, 95.0))
                                            .child(metric_bar_row("磁盘", s.max_disk_percent(), 80.0, 90.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .justify_between()
                                                    .text_xs()
                                                    .text_color(theme::text_muted())
                                                    .child(if g_tot > 0 {
                                                        format!(
                                                            "GPU算力 {g_util:.0}% · 空闲 {:.1}G",
                                                            g_free / 1024.0
                                                        )
                                                    } else {
                                                        format!("Load {:.2} · 无 GPU", s.host.load1)
                                                    })
                                                    .child(format!(
                                                        "↓{} ↑{}",
                                                        format_rate(s.host.net_rx),
                                                        format_rate(s.host.net_tx)
                                                    )),
                                            )
                                    }
                                    Some(s) => div()
                                        .text_xs()
                                        .text_color(theme::status_crit())
                                        .child(
                                            s.host
                                                .error
                                                .clone()
                                                .unwrap_or_else(|| "采集失败".into()),
                                        ),
                                    None => div().text_xs().text_color(theme::text_muted()).child(
                                        if active_sid.is_some() {
                                            "SSH 已连接，点击「采集」获取资源快照"
                                        } else {
                                            "未连接终端，打开终端后即可实时采集"
                                        },
                                    ),
                                })
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .pt(px(4.0))
                                        .child(
                                            small_btn("详情", true).on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.selected_server_id =
                                                        Some(pid_detail.clone());
                                                    cx.notify();
                                                }),
                                            ),
                                        )
                                        .when(active_sid.is_some(), |el| {
                                            el.child(
                                                small_btn(
                                                    if view.is_collecting(&pid_collect) {
                                                        "采集中…"
                                                    } else {
                                                        "采集"
                                                    },
                                                    false,
                                                )
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.trigger_collect(
                                                            pid_collect.clone(),
                                                            sid_collect.clone(),
                                                            cx,
                                                        );
                                                    }),
                                                ),
                                            )
                                        })
                                        .when(active_sid.is_none(), |el| {
                                            el.child(
                                                small_btn("连接终端", false).on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |_this, _, window, cx| {
                                                        on_open(&prof_open, window, cx);
                                                    }),
                                                ),
                                            )
                                        }),
                                )
                        })),
                )
        }))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_server_detail(
    view: &mut MonitorView,
    server_id: String,
    profile: Option<Profile>,
    sample: Option<ServerSample>,
    history: Vec<ServerSample>,
    session_id: Option<String>,
    on_open_terminal: impl Fn(&Profile, &mut Window, &mut Context<MonitorView>) + 'static,
    cx: &mut Context<MonitorView>,
) -> impl IntoElement {
    let title = profile
        .as_ref()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| server_id.clone());
    let subtitle = profile
        .as_ref()
        .map(|p| format!("{}@{}:{}", p.username, p.host, p.port))
        .unwrap_or_default();

    let level = sample
        .as_ref()
        .map(ServerSample::overall_level)
        .unwrap_or(if session_id.is_some() {
            StatusLevel::Normal
        } else {
            StatusLevel::Offline
        });

    let sid_collect = session_id.clone();
    let server_id_collect = server_id.clone();

    div()
        .id("monitor-detail")
        .flex()
        .flex_col()
        .size_full()
        .p(px(20.0))
        .gap(px(14.0))
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(
                            small_btn("← 返回概览", false).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.selected_server_id = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text_primary())
                                                .child(title),
                                        )
                                        .child(status_badge(
                                            level,
                                            session_id.is_some(),
                                            sample.is_some(),
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_muted())
                                        .child(subtitle),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when_some(profile.clone(), |el, prof| {
                            el.child(small_btn("打开终端", false).on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_this, _, window, cx| {
                                    on_open_terminal(&prof, window, cx);
                                }),
                            ))
                        })
                        .child(
                            small_btn(
                                if view.auto_poll {
                                    "自动采集: 开"
                                } else {
                                    "自动采集: 关"
                                },
                                view.auto_poll,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_auto_poll(cx);
                                }),
                            ),
                        )
                        .child(
                            small_btn(
                                if view.is_collecting(&server_id_collect) {
                                    "采集中…"
                                } else {
                                    "刷新采集"
                                },
                                true,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.trigger_collect(
                                        server_id_collect.clone(),
                                        sid_collect.clone(),
                                        cx,
                                    );
                                }),
                            ),
                        ),
                ),
        )
        .when_some(view.last_error.clone(), |el, err| {
            el.child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb_alpha(0xf48f91, 0.14))
                    .border_1()
                    .border_color(theme::status_crit())
                    .text_xs()
                    .text_color(theme::status_crit())
                    .child(err),
            )
        })
        .child(match sample {
            None => div()
                .p(px(24.0))
                .rounded(px(8.0))
                .bg(theme::bg_surface())
                .border_1()
                .border_color(theme::border_subtle())
                .text_sm()
                .text_color(theme::text_muted())
                .child("尚未采集该服务器的资源快照。请确保 SSH 会话已连接，然后点击右上角「刷新采集」。")
                .into_any_element(),
            Some(s) => div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                // Top Summary Cards (GPU-first!)
                .child({
                    let (g_tot, g_idle, g_util, g_used, g_free, g_vram) = s.gpu_summary();
                    let g_vram_pct = if g_vram > 0.0 {
                        (100.0 * g_used / g_vram).min(100.0)
                    } else {
                        0.0
                    };
                    let gpu_val = if g_tot == 0 {
                        tr("无 GPU", "No GPU").to_string()
                    } else if is_en() {
                        format!("{g_idle} / {g_tot} Idle")
                    } else {
                        format!("空闲 {g_idle} / {g_tot} 张")
                    };
                    let gpu_sub = if g_tot == 0 {
                        s.gpu
                            .error
                            .clone()
                            .unwrap_or_else(|| tr("未检测到 NVIDIA 显卡", "No NVIDIA GPU detected").into())
                    } else if is_en() {
                        format!(
                            "VRAM {g_vram_pct:.1}% · Free {:.1}/{:.1} GiB · Util {g_util:.0}%",
                            g_free / 1024.0,
                            g_vram / 1024.0
                        )
                    } else {
                        format!(
                            "显存 {g_vram_pct:.1}% · 空闲 {:.1}/{:.1} GiB · 算力 {g_util:.0}%",
                            g_free / 1024.0,
                            g_vram / 1024.0
                        )
                    };
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(summary_card(tr("GPU 占用与空闲", "GPU Usage & Idle"), gpu_val, gpu_sub))
                        .child(summary_card(
                            tr("CPU 使用率", "CPU Usage"),
                            format!("{:.1}%", s.host.cpu_percent),
                            format!(
                                "Load {:.2} / {:.2} / {:.2}",
                                s.host.load1, s.host.load5, s.host.load15
                            ),
                        ))
                        .child(summary_card(
                            tr("内存使用", "Memory Usage"),
                            format!("{:.1}%", s.host.mem_percent),
                            format!(
                                "{} / {}",
                                format_bytes(s.host.mem_used as f64),
                                format_bytes(s.host.mem_total as f64)
                            ),
                        ))
                        .child(summary_card(
                            tr("网络吞吐", "Network I/O"),
                            format!("↓ {}", format_rate(s.host.net_rx)),
                            format!("↑ {}", format_rate(s.host.net_tx)),
                        ))
                        .child(summary_card(
                            tr("系统信息", "System"),
                            format_uptime(s.host.uptime),
                            if is_en() {
                                format!(
                                    "{} · {} Procs · {} Containers",
                                    s.host.arch.as_deref().unwrap_or("Linux"),
                                    s.host.process_count,
                                    s.host.container_count
                                )
                            } else {
                                format!(
                                    "{} · 进程 {} · 容器 {}",
                                    s.host.arch.as_deref().unwrap_or("Linux"),
                                    s.host.process_count,
                                    s.host.container_count
                                )
                            },
                        ))
                })
                // Trend Charts Row
                .child(
                    div()
                        .flex()
                        .gap(px(12.0))
                        .child(trend_chart_card(
                            "CPU & 内存趋势 (%)",
                            "CPU",
                            "内存",
                            &history,
                            |pt| (pt.host.cpu_percent / 100.0).clamp(0.0, 1.0) as f32,
                            |pt| (pt.host.mem_percent / 100.0).clamp(0.0, 1.0) as f32,
                            theme::accent_mint(),
                            theme::accent_blue(),
                        ))
                        .child({
                            let net_max = history
                                .iter()
                                .map(|x| x.host.net_rx.max(x.host.net_tx))
                                .fold(1024.0_f64, f64::max);
                            trend_chart_card(
                                "网络吞吐趋势",
                                "RX",
                                "TX",
                                &history,
                                move |pt| (pt.host.net_rx / net_max).clamp(0.0, 1.0) as f32,
                                move |pt| (pt.host.net_tx / net_max).clamp(0.0, 1.0) as f32,
                                theme::accent_mint(),
                                theme::status_warn(),
                            )
                        }),
                )
                // Sub-tabs
                .child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .pb(px(8.0))
                        .children([
                            DetailTab::Disks,
                            DetailTab::Processes,
                            DetailTab::Docker,
                            DetailTab::Systemd,
                            DetailTab::Gpu,
                            DetailTab::Scripts,
                        ]
                        .into_iter()
                        .map(|tab| {
                            let active = view.detail_tab == tab;
                            div()
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .bg(if active {
                                    theme::bg_elevated()
                                } else {
                                    theme::bg_base()
                                })
                                .border_1()
                                .border_color(if active {
                                    theme::accent_mint()
                                } else {
                                    theme::border_subtle()
                                })
                                .text_xs()
                                .text_color(if active {
                                    theme::accent_mint()
                                } else {
                                    theme::text_primary()
                                })
                                .child(tab.label())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.detail_tab = tab;
                                        cx.notify();
                                    }),
                                )
                        })),
                )
                // Detail Table Content
                .child(match view.detail_tab {
                    DetailTab::Disks => render_disks(&s).into_any_element(),
                    DetailTab::Processes => render_processes(&s).into_any_element(),
                    DetailTab::Docker => render_docker(&s).into_any_element(),
                    DetailTab::Systemd => render_systemd(&s).into_any_element(),
                    DetailTab::Gpu => render_gpu(&s).into_any_element(),
                    DetailTab::Scripts => {
                        render_scripts_panel(view, session_id.clone(), &s, cx).into_any_element()
                    }
                })
                .into_any_element(),
        })
}

fn render_disks(s: &ServerSample) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .when(s.disks.is_empty(), |el| {
            el.child(div().text_xs().text_color(theme::text_muted()).child("无磁盘数据"))
        })
        .children(s.disks.iter().map(|d| {
            let pct = d.percent();
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .text_color(theme::text_primary())
                                .child(format!("{} ({})", d.mount, d.fs)),
                        )
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(format!(
                                    "{} / {} ({:.1}%)",
                                    format_bytes(d.used as f64),
                                    format_bytes(d.total as f64),
                                    pct
                                )),
                        ),
                )
                .child(progress_bar(pct, 80.0, 90.0))
        }))
}

fn render_processes(s: &ServerSample) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_muted())
                .pb(px(4.0))
                .border_b_1()
                .border_color(theme::border_subtle())
                .child(div().w(px(64.0)).child("PID"))
                .child(div().w(px(90.0)).child("用户"))
                .child(div().w(px(70.0)).child("CPU%"))
                .child(div().w(px(70.0)).child("MEM%"))
                .child(div().w(px(90.0)).child("RSS"))
                .child(div().flex_1().child("命令")),
        )
        .children(s.processes.iter().map(|p| {
            div()
                .flex()
                .text_xs()
                .py(px(3.0))
                .text_color(theme::text_primary())
                .child(div().w(px(64.0)).text_color(theme::text_muted()).child(p.pid.to_string()))
                .child(div().w(px(90.0)).child(p.user.clone()))
                .child(
                    div()
                        .w(px(70.0))
                        .text_color(if p.cpu_percent >= 80.0 {
                            theme::status_warn()
                        } else {
                            theme::accent_mint()
                        })
                        .child(format!("{:.1}%", p.cpu_percent)),
                )
                .child(div().w(px(70.0)).child(format!("{:.1}%", p.mem_percent)))
                .child(div().w(px(90.0)).child(format_bytes(p.rss as f64)))
                .child(div().flex_1().truncate().child(p.command.clone()))
        }))
}

fn render_docker(s: &ServerSample) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .when(!s.docker_available, |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("远端主机未安装 Docker 或当前用户无权限访问 Docker Daemon"),
            )
        })
        .when(s.docker_available && s.containers.is_empty(), |el| {
            el.child(div().text_xs().text_color(theme::text_muted()).child("暂无容器"))
        })
        .children(s.containers.iter().map(|c| {
            let state_col = match c.state.as_str() {
                "running" => theme::accent_mint(),
                "exited" => theme::status_offline(),
                _ => theme::status_warn(),
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .py(px(4.0))
                .border_b_1()
                .border_color(theme::border_subtle())
                .text_xs()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_color(theme::text_primary())
                                .child(format!(
                                    "{} {}",
                                    c.name,
                                    c.compose_project
                                        .as_deref()
                                        .map(|p| format!("[{p}]"))
                                        .unwrap_or_default()
                                )),
                        )
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(format!("{} · {}", c.image, c.status_text)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(div().text_color(state_col).child(c.state.clone()))
                        .child(
                            div()
                                .text_color(theme::text_primary())
                                .child(format!("CPU {:.1}%", c.cpu_percent)),
                        )
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(format_bytes(c.mem_used)),
                        ),
                )
        }))
}

fn render_systemd(s: &ServerSample) -> impl IntoElement {
    let mut sorted: Vec<_> = s.services.iter().collect();
    sorted.sort_by_key(|u| match u.active.as_str() {
        "failed" => 0,
        "active" => 1,
        _ => 2,
    });
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .when(sorted.is_empty(), |el| {
            el.child(div().text_xs().text_color(theme::text_muted()).child("无 Systemd 服务数据"))
        })
        .children(sorted.into_iter().take(40).enumerate().map(|(ix, u)| {
            let is_failed = u.active == "failed";
            let col = if is_failed {
                theme::status_crit()
            } else if u.active == "active" {
                theme::accent_mint()
            } else {
                theme::text_muted()
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .bg(if is_failed {
                    rgb_alpha(0xf48f91, 0.12)
                } else if ix % 2 == 1 {
                    theme::bg_base()
                } else {
                    theme::bg_surface()
                })
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().text_color(col).child(u.active.clone()))
                        .child(div().text_color(theme::text_primary()).child(u.unit.clone())),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .text_color(theme::text_muted())
                        .child(
                            u.cpu_percent
                                .map(|c| format!("CPU {c:.1}%"))
                                .unwrap_or_else(|| "CPU —".into()),
                        )
                        .child(
                            u.memory_bytes
                                .map(|m| format_bytes(m as f64))
                                .unwrap_or_else(|| "Mem —".into()),
                        )
                        .child(
                            u.tasks
                                .map(|t| format!("Tasks {t}"))
                                .unwrap_or_default(),
                        ),
                )
        }))
}

fn render_gpu(s: &ServerSample) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .when(s.gpu.devices.is_empty(), |el| {
            let msg = match s.gpu.error.as_deref() {
                Some(err) => format!("NVIDIA GPU 查询失败（状态: {}）：{err}", s.gpu.status),
                None => format!("未检测到 NVIDIA GPU（状态: {}）", s.gpu.status),
            };
            el.child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(msg),
            )
        })
        .children(s.gpu.devices.iter().map(|g| {
            let vram_pct = g.vram_percent().unwrap_or(0.0);
            let util_pct = g.utilization.unwrap_or(0.0);
            let temp_color = match g.temperature_c {
                Some(t) if t >= 85.0 => theme::status_crit(),
                Some(t) if t >= 75.0 => theme::status_warn(),
                _ => theme::text_muted(),
            };
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(12.0))
                .rounded(px(6.0))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child(format!("GPU {} · {}", g.index, g.name)),
                                )
                                .child({
                                    let idle = g.is_idle();
                                    let lbl = g.status_label();
                                    let badge_col = if idle {
                                        theme::status_ok()
                                    } else if lbl == "高负载" {
                                        theme::status_crit()
                                    } else {
                                        theme::accent_blue()
                                    };
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme::bg_base())
                                        .text_color(badge_col)
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(lbl)
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div().text_color(temp_color).child(
                                        g.temperature_c
                                            .map(|v| format!("{v:.0}°C"))
                                            .unwrap_or_else(|| "—".into()),
                                    ),
                                )
                                .child(
                                    div().text_color(theme::text_muted()).child(
                                        g.power_w
                                            .map(|v| format!("{v:.0}W"))
                                            .unwrap_or_else(|| "—".into()),
                                    ),
                                ),
                        ),
                )
                .child(metric_bar_row("核心利用率", util_pct, 85.0, 95.0))
                .child(metric_bar_row("显存占用", vram_pct, 85.0, 95.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div().text_color(theme::text_muted()).child(format!(
                                "已用 {} / 总计 {} MiB",
                                g.memory_used_mib
                                    .map(|v| format!("{v:.0}"))
                                    .unwrap_or_else(|| "—".into()),
                                g.memory_total_mib
                                    .map(|v| format!("{v:.0}"))
                                    .unwrap_or_else(|| "—".into()),
                            )),
                        )
                        .child(
                            div()
                                .text_color(if g.is_idle() {
                                    theme::status_ok()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(format!(
                                    "空闲 {}",
                                    g.free_mib()
                                        .map(|v| format!("{v:.0} MiB ({:.1} GiB)", v / 1024.0))
                                        .unwrap_or_else(|| "—".into())
                                )),
                        ),
                )
        }))
        .when(!s.gpu.processes.is_empty(), |el| {
            el.child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .pt(px(6.0))
                    .child("GPU 计算进程"),
            )
            .children(s.gpu.processes.iter().map(|p| {
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(theme::text_primary())
                    .child(format!(
                        "PID {} ({}) · {}",
                        p.pid,
                        p.user.as_deref().unwrap_or("?"),
                        p.name
                    ))
                    .child(
                        p.memory_mib
                            .map(|m| format!("{m:.0} MiB"))
                            .unwrap_or_else(|| "—".into()),
                    )
            }))
        })
}

fn status_badge(level: StatusLevel, has_session: bool, has_sample: bool) -> impl IntoElement {
    let effective = if has_sample || has_session {
        level
    } else {
        StatusLevel::Offline
    };
    let col = status_color(effective);
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(999.0))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(col)
        .text_xs()
        .text_color(col)
        .child(format!("{} {}", status_icon(effective), effective.label()))
}

fn metric_bar_row(label: &str, pct: f64, warn: f64, crit: f64) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .flex()
                .justify_between()
                .text_xs()
                .child(div().text_color(theme::text_muted()).child(label.to_string()))
                .child(div().text_color(theme::text_primary()).child(format!("{pct:.1}%"))),
        )
        .child(progress_bar(pct, warn, crit))
}

fn progress_bar(pct: f64, warn: f64, crit: f64) -> impl IntoElement {
    let clamped = (pct / 100.0).clamp(0.0, 1.0) as f32;
    let color = if pct >= crit {
        theme::status_crit()
    } else if pct >= warn {
        theme::status_warn()
    } else {
        theme::accent_mint()
    };
    div()
        .w_full()
        .h(px(6.0))
        .rounded(px(3.0))
        .bg(theme::bg_elevated())
        .child(div().h_full().w(gpui::relative(clamped)).rounded(px(3.0)).bg(color))
}

fn summary_card(title: &str, value: String, sub: String) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(180.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(div().text_xs().text_color(theme::text_muted()).child(title.to_string()))
        .child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(theme::text_primary())
                .child(value),
        )
        .child(div().text_xs().text_color(theme::text_muted()).child(sub))
}

#[allow(clippy::too_many_arguments)]
fn trend_chart_card(
    title: &str,
    label_a: &str,
    label_b: &str,
    history: &[ServerSample],
    series_a: impl Fn(&ServerSample) -> f32 + 'static,
    series_b: impl Fn(&ServerSample) -> f32 + 'static,
    color_a: Hsla,
    color_b: Hsla,
) -> impl IntoElement {
    let pts_a: Vec<f32> = history.iter().map(&series_a).collect();
    let pts_b: Vec<f32> = history.iter().map(&series_b).collect();

    div()
        .flex_1()
        .h(px(164.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .child(div().text_color(theme::text_primary()).child(title.to_string()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_color(theme::text_muted())
                                .child(div().w(px(7.0)).h(px(7.0)).rounded(px(99.0)).bg(color_a))
                                .child(label_a.to_string()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_color(theme::text_muted())
                                .child(div().w(px(7.0)).h(px(7.0)).rounded(px(99.0)).bg(color_b))
                                .child(label_b.to_string()),
                        )
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(format!("· {} 点", history.len())),
                        ),
                ),
        )
        .child(
            div().flex_1().w_full().child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds: Bounds<Pixels>, _, window, _cx| {
                        // Grid lines
                        for i in 1..4 {
                            let y = bounds.origin.y + bounds.size.height * (i as f32 / 4.0);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.origin.x, y),
                                    size(bounds.size.width, px(1.0)),
                                ),
                                theme::border_subtle(),
                            ));
                        }
                        paint_line_series(&pts_a, bounds, color_a, window);
                        paint_line_series(&pts_b, bounds, color_b, window);
                    },
                )
                .size_full(),
            ),
        )
}

fn paint_line_series(pts: &[f32], bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    if pts.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(1.8));
    let n = (pts.len() - 1) as f32;
    for (idx, val) in pts.iter().enumerate() {
        let x = bounds.origin.x + bounds.size.width * (idx as f32 / n);
        let y = bounds.origin.y + bounds.size.height * (1.0 - val.clamp(0.0, 1.0));
        if idx == 0 {
            builder.move_to(point(x, y));
        } else {
            builder.line_to(point(x, y));
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn small_btn(label: &str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("btn-{label}")))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .bg(if primary {
            theme::accent_mint()
        } else {
            theme::bg_elevated()
        })
        .border_1()
        .border_color(if primary {
            theme::accent_mint()
        } else {
            theme::border_subtle()
        })
        .text_xs()
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if primary {
            theme::bg_base()
        } else {
            theme::text_primary()
        })
        .child(label.to_string())
}

fn rgb_alpha(hex: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = gpui::rgb(hex).into();
    c.a = alpha;
    c
}

fn render_scripts_panel(
    view: &mut MonitorView,
    session_id: Option<String>,
    sample: &ServerSample,
    cx: &mut Context<MonitorView>,
) -> impl IntoElement {
    let gpu_vram_pcts: BTreeMap<u32, f64> = sample
        .gpu
        .devices
        .iter()
        .map(|g| (g.index, g.vram_percent().unwrap_or(0.0)))
        .collect();
    let recommended_gpus: Vec<u32> = sample
        .gpu
        .devices
        .iter()
        .filter(|g| g.vram_percent().unwrap_or(0.0) < 50.0)
        .map(|g| g.index)
        .collect();
    let gpu_indices: Vec<u32> = sample.gpu.devices.iter().map(|g| g.index).filter(|i| *i < 32).collect();
    let cur_gpu = view.workload_gpu_indices.iter().next().copied().unwrap_or(0);
    let cur_mem = view.workload_mem_mib;
    let cur_dur = view.workload_duration_secs;
    let cur_cpu = view.workload_cpu_workers;
    let busy = view.workload_busy;

    let sid_gpu_mem = session_id.clone();
    let sid_gpu_burn = session_id.clone();
    let sid_cpu = session_id.clone();
    let sid_mem = session_id.clone();
    let sid_status = session_id.clone();
    let sid_stop = session_id.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .text_size(px(theme::ui_font_sm_px()))
        .child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(theme::ui_font_px()))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child("资源占用与压测脚本（带超时保护与 PID 追踪）"),
                        )
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child("所有脚本均写入 /tmp/allterm_*.pid 并在到期后自动释放，支持一键精准停止，不会影响业务进程。"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child({
                            let sid_susp = sid_status.clone();
                            div()
                                .id("wk-suspend-all")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(rgb_alpha(0xe4c384, 0.16))
                                .hover(|s| s.bg(rgb_alpha(0xe4c384, 0.28)))
                                .cursor_pointer()
                                .text_color(theme::status_warn())
                                .child("挂起全部")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_workload(sid_susp.clone(), WorkloadKind::SuspendAll, cx);
                                    }),
                                )
                        })
                        .child({
                            let sid_res = sid_status.clone();
                            div()
                                .id("wk-resume-all")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(theme::accent_subtle())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .text_color(theme::status_ok())
                                .child("恢复全部")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_workload(sid_res.clone(), WorkloadKind::ResumeAll, cx);
                                    }),
                                )
                        })
                        .child(
                            div()
                                .id("wk-check-status")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(theme::bg_elevated())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active()))
                                .cursor_pointer()
                                .text_color(theme::text_primary())
                                .child("查看运行中脚本")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_workload(sid_status.clone(), WorkloadKind::CheckStatus, cx);
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("wk-stop-all")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(rgb_alpha(0xf27d80, 0.18))
                                .hover(|s| s.bg(rgb_alpha(0xf27d80, 0.28)))
                                .cursor_pointer()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::status_crit())
                                .child("一键停止全部")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_workload(sid_stop.clone(), WorkloadKind::StopAll, cx);
                                    }),
                                ),
                        ),
                ),
        )
        // Parameter Selectors
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(14.0))
                .p(px(10.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                // GPU index selector with color-coded VRAM usage & occupancy suggestion
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().text_color(theme::text_muted()).child("GPU 卡号（可多选）:"))
                        .children(gpu_indices.into_iter().map(|idx| {
                            let active = view.workload_gpu_indices.contains(&idx);
                            let pct = gpu_vram_pcts.get(&idx).copied().unwrap_or(0.0);
                            let dot_color = if pct < 50.0 {
                                theme::status_ok()
                            } else if pct < 80.0 {
                                theme::status_warn()
                            } else {
                                theme::status_crit()
                            };
                            div()
                                .id(SharedString::from(format!("wk-gpu-{idx}")))
                                .relative()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .bg(if active { theme::accent_subtle() } else { theme::bg_base() })
                                .border_1()
                                .border_color(if active { theme::accent_mint() } else { dot_color })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .text_size(px(11.0))
                                .text_color(if active { theme::text_primary() } else { dot_color })
                                .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(dot_color))
                                .child(format!("GPU {idx} ({pct:.0}%)"))
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .top(px(-5.0))
                                            .right(px(-5.0))
                                            .w(px(14.0))
                                            .h(px(14.0))
                                            .rounded_full()
                                            .bg(theme::accent_mint())
                                            .text_size(px(9.0))
                                            .text_color(theme::bg_base())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child("✓"),
                                    )
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if !this.workload_gpu_indices.remove(&idx) {
                                            this.workload_gpu_indices.insert(idx);
                                        }
                                        cx.notify();
                                    }),
                                )
                        }))
                        .when(!recommended_gpus.is_empty(), |el| {
                            let rec_label = recommended_gpus
                                .iter()
                                .map(|i| format!("#{i}"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            let rec_set: BTreeSet<u32> = recommended_gpus.iter().copied().collect();
                            let all_rec_selected = rec_set
                                .iter()
                                .all(|i| view.workload_gpu_indices.contains(i));
                            let rec_set_click = rec_set.clone();
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme::status_ok())
                                    .child(format!("建议占用: {rec_label} (<50% 显存)")),
                            )
                            .child(
                                script_pill(
                                    "wk-gpu-pick-free",
                                    if all_rec_selected {
                                        tr("取消推荐", "Clear Free")
                                    } else {
                                        tr("选推荐卡", "Pick Free")
                                    },
                                    all_rec_selected,
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let already_all = rec_set_click
                                            .iter()
                                            .all(|i| this.workload_gpu_indices.contains(i));
                                        if already_all {
                                            for i in &rec_set_click {
                                                this.workload_gpu_indices.remove(i);
                                            }
                                        } else {
                                            this.workload_gpu_indices = rec_set_click.clone();
                                        }
                                        cx.notify();
                                    }),
                                ),
                            )
                        })
                        .when(recommended_gpus.is_empty() && !gpu_vram_pcts.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme::status_warn())
                                    .child(tr("当前无低占用卡 (显存均 ≥50%)", "No low-VRAM GPUs (<50%)")),
                            )
                        }),
                )
                // Memory MiB
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().text_color(theme::text_muted()).child("显存/内存:"))
                        .children(
                            [
                                (2048_u32, "2 GiB"),
                                (4096, "4 GiB"),
                                (8192, "8 GiB"),
                                (16384, "16 GiB"),
                                (24576, "24 GiB"),
                            ]
                                .into_iter()
                                .map(|(mib, lbl)| {
                                    script_pill(&format!("wk-mem-{mib}"), lbl, cur_mem == mib)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.workload_mem_mib = mib;
                                                cx.notify();
                                            }),
                                        )
                                }),
                        ),
                )
                // Duration (0 = 无截止)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().text_color(theme::text_muted()).child("自动释放:"))
                        .children(
                            [
                                (0_u32, "无截止"),
                                (300, "5 分钟"),
                                (1800, "30 分钟"),
                                (3600, "1 小时"),
                            ]
                                .into_iter()
                                .map(|(dur, lbl)| {
                                    script_pill(&format!("wk-dur-{dur}"), lbl, cur_dur == dur)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.workload_duration_secs = dur;
                                                cx.notify();
                                            }),
                                        )
                                }),
                        ),
                )
                // CPU workers
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().text_color(theme::text_muted()).child("CPU 线程:"))
                        .children([2_u32, 4, 8, 16].into_iter().map(|w| {
                            script_pill(&format!("wk-cpu-{w}"), &format!("{w} 核"), cur_cpu == w)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.workload_cpu_workers = w;
                                        cx.notify();
                                    }),
                                )
                        })),
                ),
        )
        // Action Cards
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(10.0))
                .child({
                    let dur_txt = if cur_dur == 0 {
                        "无截止（手动停止）".to_string()
                    } else {
                        format!("{cur_dur}s")
                    };
                    workload_card(
                        "wk-run-gpu-mem",
                        "GPU 显存占用",
                        &format!("在所选 GPU 上各分配 {cur_mem} MiB 显存，时长：{dur_txt}（CUDA 驱动）"),
                        if busy { "执行中…" } else { "启动 GPU 显存占用" },
                        true,
                        cx.listener(move |this, _, _, cx| {
                            this.run_workload(
                                sid_gpu_mem.clone(),
                                WorkloadKind::GpuMemoryHold {
                                    gpu_index: cur_gpu,
                                    memory_mib: cur_mem,
                                    duration_secs: cur_dur,
                                },
                                cx,
                            );
                        }),
                    )
                })
                .child({
                    let dur_txt = if cur_dur == 0 {
                        "无截止（手动停止）".to_string()
                    } else {
                        format!("{cur_dur}s")
                    };
                    workload_card(
                        "wk-run-gpu-burn",
                        "GPU 算力压测",
                        &format!("在所选 GPU 上运行 CUDA 算力负载，时长：{dur_txt}"),
                        "启动 GPU 算力压测",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.run_workload(
                                sid_gpu_burn.clone(),
                                WorkloadKind::GpuComputeBurn {
                                    gpu_index: cur_gpu,
                                    duration_secs: cur_dur,
                                },
                                cx,
                            );
                        }),
                    )
                })
                .child({
                    let dur_txt = if cur_dur == 0 {
                        "无截止（手动停止）".to_string()
                    } else {
                        format!("{cur_dur}s")
                    };
                    workload_card(
                        "wk-run-cpu-burn",
                        "CPU 多核压测",
                        &format!("启动 {cur_cpu} 个计算进程满载运行，时长：{dur_txt}"),
                        "启动 CPU 压测",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.run_workload(
                                sid_cpu.clone(),
                                WorkloadKind::CpuBurn {
                                    workers: cur_cpu,
                                    duration_secs: cur_dur,
                                },
                                cx,
                            );
                        }),
                    )
                })
                .child({
                    let dur_txt = if cur_dur == 0 {
                        "无截止（手动停止）".to_string()
                    } else {
                        format!("{cur_dur}s")
                    };
                    workload_card(
                        "wk-run-mem-hold",
                        "内存占用测试",
                        &format!("分配 {cur_mem} MiB 常驻内存，时长：{dur_txt}"),
                        "启动内存占用",
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.run_workload(
                                sid_mem.clone(),
                                WorkloadKind::MemoryHold {
                                    memory_mib: cur_mem,
                                    duration_secs: cur_dur,
                                },
                                cx,
                            );
                        }),
                    )
                }),
        )
        .when_some(view.workload_output.clone(), |el, out| {
            el.child(
                div()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_base())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .text_color(theme::text_primary())
                    .child(out),
            )
        })
}

fn script_pill(id: &str, label: &str, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.to_string()))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(if active {
            theme::accent_mint()
        } else {
            theme::bg_elevated()
        })
        .hover(|s| if active { s.opacity(0.92) } else { s.bg(theme::bg_hover()) })
        .text_color(if active {
            theme::bg_base()
        } else {
            theme::text_primary()
        })
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        })
        .child(label.to_string())
}

fn workload_card(
    id: &str,
    title: &str,
    desc: &str,
    btn_label: &str,
    primary: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .w(px(260.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(theme::bg_base())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_color(theme::text_muted())
                        .child(desc.to_string()),
                ),
        )
        .child(
            div()
                .id(SharedString::from(id.to_string()))
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .bg(if primary {
                    theme::accent_mint()
                } else {
                    theme::bg_elevated()
                })
                .hover(|s| if primary { s.opacity(0.92) } else { s.bg(theme::bg_hover()) })
                .active(|s| s.bg(theme::bg_active()))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if primary {
                    theme::bg_base()
                } else {
                    theme::text_primary()
                })
                .child(btn_label.to_string())
                .on_mouse_down(MouseButton::Left, on_click),
        )
}

/// Compact resource panel rendered in the Shell/Workspace right auxiliary area (same size as Files panel).
pub fn render_compact_monitor_panel(
    view: &mut MonitorView,
    active_target: Option<(String, String, String)>, // (profile_id, session_id, display_name)
    pinned: bool,
    on_toggle_pin: impl Fn(&mut Window, &mut gpui::App) + 'static,
    on_open_full: impl Fn(Option<String>, &mut Window, &mut gpui::App) + 'static,
    _window: &mut Window,
    cx: &mut Context<MonitorView>,
) -> impl IntoElement {
    let _ui_fs = theme::ui_font_px();
    let ui_sm = theme::ui_font_sm_px();
    let conn_label = active_target
        .as_ref()
        .map(|(_, _, n)| n.clone())
        .unwrap_or_else(|| tr("未连接 SSH", "No Active SSH").into());
    let sample = active_target
        .as_ref()
        .and_then(|(pid, _, _)| view.bridge.core.monitor.latest(pid));
    let pid_opt = active_target.as_ref().map(|(pid, _, _)| pid.clone());
    let sid_opt = active_target.as_ref().map(|(_, sid, _)| sid.clone());
    let pid_full = pid_opt.clone();
    let sid_run = sid_opt.clone();
    let sid_status = sid_opt.clone();
    let sid_stop = sid_opt.clone();
    let mode = view.quick_script_mode;
    let gpu_indices: Vec<u32> = sample.as_ref().map(|s| s.gpu.devices.iter().map(|g| g.index).filter(|i| *i < 32).collect()).unwrap_or_default();
    let cur_gpu = view.workload_gpu_indices.iter().next().copied().unwrap_or(0);
    let cur_mem = view.workload_mem_mib;
    let cur_dur = view.workload_duration_secs;
    let cur_cpu = view.workload_cpu_workers;
    let gpu_vram_pcts: BTreeMap<u32, f64> = sample
        .as_ref()
        .map(|s| {
            s.gpu
                .devices
                .iter()
                .map(|g| (g.index, g.vram_percent().unwrap_or(0.0)))
                .collect()
        })
        .unwrap_or_default();
    let recommended_gpus: Vec<u32> = sample
        .as_ref()
        .map(|s| {
            s.gpu
                .devices
                .iter()
                .filter(|g| g.vram_percent().unwrap_or(0.0) < 50.0)
                .map(|g| g.index)
                .collect()
        })
        .unwrap_or_default();

    let _ = (pinned, on_toggle_pin);
    div()
        .id("compact-monitor-panel")
        .flex()
        .flex_col()
        .size_full()
        .bg(theme::bg_surface())
        .p(px(theme::pad_md()))
        .gap(px(10.0))
        .overflow_y_scroll()
        // Compact Action Strip (single unified header lives in right drawer switcher)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(ui_sm))
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(conn_label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .when_some(pid_opt.clone().zip(sid_opt.clone()), |el, (pid, sid)| {
                            el.child(
                                div()
                                    .id("cmon-refresh")
                                    .h(px(24.0))
                                    .w(px(24.0))
                                    .rounded(px(5.0))
                                    .bg(theme::bg_elevated())
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .active(|s| s.bg(theme::bg_active()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(tip("立即刷新资源数据"))
                                    .child(icon(
                                        Icon::Refresh,
                                        12.0,
                                        if pid_opt.as_deref().is_some_and(|id| view.is_collecting(id)) {
                                            theme::accent_mint()
                                        } else {
                                            theme::text_secondary()
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.trigger_collect(pid.clone(), Some(sid.clone()), cx);
                                        }),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("cmon-expand")
                                .h(px(24.0))
                                .px(px(6.0))
                                .rounded(px(5.0))
                                .bg(theme::bg_elevated())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .text_size(px(11.0))
                                .text_color(theme::accent_mint())
                                .tooltip(tip(tr("展开完整服务器监控视图", "Open full server monitor")))
                                .child(tr("详情", "Full"))
                                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                    on_open_full(pid_full.clone(), w, cx);
                                }),
                        ),
                ),
        )
        .when_some(view.last_error.clone(), |el, err| {
            el.child(
                div()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(rgb_alpha(0xf27d80, 0.14))
                    .text_size(px(11.0))
                    .text_color(theme::status_crit())
                    .child(err),
            )
        })
        .child(match sample {
            None => div()
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(theme::bg_base())
                .flex()
                .flex_col()
                .gap(px(8.0))
                .text_size(px(ui_sm))
                .text_color(theme::text_muted())
                .child(if active_target.is_some() {
                    if pid_opt.as_deref().is_some_and(|id| view.is_collecting(id)) {
                        tr("正在采集当前 SSH 服务器资源指标…", "Collecting telemetry from active SSH server…")
                    } else {
                        tr(
                            "暂无采样数据，点击上方刷新按钮立即采集 CPU、内存与 GPU 指标。",
                            "No telemetry yet. Click Refresh above to sample GPU, Memory & CPU.",
                        )
                    }
                } else {
                    tr(
                        "请先打开并连接到一台 Linux SSH 服务器，即可在此实时查看 GPU、内存与 CPU 占用。",
                        "Connect to a Linux SSH server to view live GPU, Memory & CPU metrics here.",
                    )
                })
                .into_any_element(),
            Some(s) => {
                let max_disk = s.max_disk_percent();
                let (g_tot, g_idle, _g_util, _g_used, g_free, g_vram) = s.gpu_summary();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    // GPU Section FIRST (primary focus: idle count, idle badge, free VRAM)
                    .child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(theme::bg_base())
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .text_size(px(ui_sm))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_primary())
                                                    .child(format!("GPU ({g_tot})")),
                                            )
                                            .when(g_tot > 0, |el| {
                                                el.child(
                                                    div()
                                                        .px(px(6.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(if g_idle > 0 {
                                                            theme::accent_subtle()
                                                        } else {
                                                            theme::bg_elevated()
                                                        })
                                                        .text_size(px(11.0))
                                                        .text_color(if g_idle > 0 {
                                                            theme::status_ok()
                                                        } else {
                                                            theme::status_warn()
                                                        })
                                                        .child(format!("空闲 {g_idle}/{g_tot}")),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(theme::text_muted())
                                            .child(if g_tot == 0 {
                                                "未检测到 GPU".to_string()
                                            } else {
                                                format!(
                                                    "空闲 {:.1}/{:.1}G",
                                                    g_free / 1024.0,
                                                    g_vram / 1024.0
                                                )
                                            }),
                                    ),
                            )
                            .children(s.gpu.devices.iter().map(|g| {
                                let vram_pct = g.vram_percent().unwrap_or(0.0);
                                let util = g.utilization.unwrap_or(0.0);
                                let used = g.memory_used_mib.unwrap_or(0.0);
                                let free = g.free_mib().unwrap_or(0.0);
                                let total = g.memory_total_mib.unwrap_or(0.0);
                                let idle = g.is_idle();
                                let status_lbl = g.status_label();
                                let badge_col = if idle {
                                    theme::status_ok()
                                } else if status_lbl == "高负载" {
                                    theme::status_crit()
                                } else {
                                    theme::accent_blue()
                                };
                                let temp = g
                                    .temperature_c
                                    .map(|t| format!("{t:.0}°C"))
                                    .unwrap_or_else(|| "-".into());
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.0))
                                    .pt(px(6.0))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.0))
                                            .text_size(px(11.0))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(3.0))
                                                            .bg(theme::bg_elevated())
                                                            .text_color(badge_col)
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .child(status_lbl),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(theme::text_primary())
                                                            .truncate()
                                                            .child(format!("#{} {}", g.index, g.name)),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .flex_shrink_0()
                                                    .child(format!("{util:.0}% · {temp}")),
                                            ),
                                    )
                                    .child(compact_metric_bar(
                                        "显存",
                                        format!("{vram_pct:.0}%"),
                                        format!("空 {:.1}G ({used:.0}/{total:.0}M)", free / 1024.0),
                                        (vram_pct / 100.0).clamp(0.0, 1.0) as f32,
                                        status_color(StatusLevel::from_percent(vram_pct, 85.0, 95.0, true)),
                                    ))
                            })),
                    )
                    // CPU, Memory & Disk Card
                    .child(
                        div()
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(theme::bg_base())
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(compact_metric_bar(
                                "CPU",
                                format!("{:.1}%", s.host.cpu_percent),
                                format!("Load {:.2} / {:.2}", s.host.load1, s.host.load5),
                                (s.host.cpu_percent / 100.0).clamp(0.0, 1.0) as f32,
                                status_color(StatusLevel::from_percent(s.host.cpu_percent, 85.0, 95.0, s.host.online)),
                            ))
                            .child(compact_metric_bar(
                                "内存",
                                format!("{:.1}%", s.host.mem_percent),
                                format!(
                                    "{} / {}",
                                    format_bytes(s.host.mem_used as f64),
                                    format_bytes(s.host.mem_total as f64)
                                ),
                                (s.host.mem_percent / 100.0).clamp(0.0, 1.0) as f32,
                                status_color(StatusLevel::from_percent(s.host.mem_percent, 85.0, 95.0, s.host.online)),
                            ))
                            .child(compact_metric_bar(
                                "磁盘峰值",
                                format!("{:.1}%", max_disk),
                                format!(
                                    "↓ {} · ↑ {}",
                                    format_rate(s.host.net_rx),
                                    format_rate(s.host.net_tx)
                                ),
                                (max_disk / 100.0).clamp(0.0, 1.0) as f32,
                                status_color(StatusLevel::from_percent(max_disk, 80.0, 90.0, s.host.online)),
                            )),
                    )
                    .into_any_element()
            }
        })
        // Inline Selectable Quick Occupancy Script Box (always accessible in right panel!)
        .child(
            div()
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(theme::bg_base())
                .flex()
                .flex_col()
                .gap(px(8.0))
                .text_size(px(11.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(ui_sm))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(tr("快捷资源脚本", "Quick Scripts")),
                        )
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(if cur_dur == 0 {
                                    tr("无截止", "No Limit").to_string()
                                } else if is_en() {
                                    format!("{}m", cur_dur / 60)
                                } else {
                                    format!("{} 分钟", cur_dur / 60)
                                }),
                        ),
                )
                // Row 1: Script Mode Selector
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.0))
                        .children(
                            [
                                (QuickScriptMode::GpuMem, tr("显存占位", "VRAM Hold")),
                                (QuickScriptMode::GpuBurn, tr("算力压测", "GPU Burn")),
                                (QuickScriptMode::CpuBurn, tr("CPU压测", "CPU Burn")),
                                (QuickScriptMode::MemHold, tr("内存占用", "Mem Hold")),
                            ]
                            .into_iter()
                            .map(|(m, lbl)| {
                                script_pill(&format!("qmode-{lbl}"), lbl, mode == m)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.quick_script_mode = m;
                                            cx.notify();
                                        }),
                                    )
                            }),
                        ),
                )
                // Row 2: GPU Index Selector (for GPU modes)
                .when(
                    matches!(mode, QuickScriptMode::GpuMem | QuickScriptMode::GpuBurn),
                    |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(4.0))
                                .child(div().text_color(theme::text_muted()).child("GPU（可多选）:"))
                                .children(gpu_indices.into_iter().map(|idx| {
                                    let active = view.workload_gpu_indices.contains(&idx);
                                    let pct = gpu_vram_pcts.get(&idx).copied().unwrap_or(0.0);
                                    let dot_color = if pct < 50.0 {
                                        theme::status_ok()
                                    } else if pct < 80.0 {
                                        theme::status_warn()
                                    } else {
                                        theme::status_crit()
                                    };
                                    div()
                                        .id(SharedString::from(format!("qgpu-{idx}")))
                                        .relative()
                                        .px(px(7.0))
                                        .py(px(3.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .bg(if active { theme::accent_subtle() } else { theme::bg_base() })
                                        .border_1()
                                        .border_color(if active { theme::accent_mint() } else { dot_color })
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .text_size(px(11.0))
                                        .text_color(if active { theme::text_primary() } else { dot_color })
                                        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
                                        .child(format!("#{idx} ({pct:.0}%)"))
                                        .when(active, |el| {
                                            el.child(
                                                div()
                                                    .absolute()
                                                    .top(px(-4.0))
                                                    .right(px(-4.0))
                                                    .w(px(12.0))
                                                    .h(px(12.0))
                                                    .rounded_full()
                                                    .bg(theme::accent_mint())
                                                    .text_size(px(8.0))
                                                    .text_color(theme::bg_base())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child("✓"),
                                            )
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                if !this.workload_gpu_indices.remove(&idx) {
                                                    this.workload_gpu_indices.insert(idx);
                                                }
                                                cx.notify();
                                            }),
                                        )
                                }))
                                .when(!recommended_gpus.is_empty(), |el| {
                                    let rec_set: BTreeSet<u32> = recommended_gpus.iter().copied().collect();
                                    let all_rec_selected = rec_set
                                        .iter()
                                        .all(|i| view.workload_gpu_indices.contains(i));
                                    let rec_set_click = rec_set.clone();
                                    el.child(
                                        script_pill(
                                            "qgpu-pick-free",
                                            if all_rec_selected {
                                                tr("取消", "Clear")
                                            } else {
                                                tr("选推荐", "Free")
                                            },
                                            all_rec_selected,
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                let already_all = rec_set_click
                                                    .iter()
                                                    .all(|i| this.workload_gpu_indices.contains(i));
                                                if already_all {
                                                    for i in &rec_set_click {
                                                        this.workload_gpu_indices.remove(i);
                                                    }
                                                } else {
                                                    this.workload_gpu_indices =
                                                        rec_set_click.clone();
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                }),
                        )
                    },
                )
                // Row 3: VRAM / Memory size OR CPU cores
                .when(
                    matches!(mode, QuickScriptMode::GpuMem | QuickScriptMode::MemHold),
                    |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .flex_wrap()
                                .gap(px(4.0))
                                .child(div().text_color(theme::text_muted()).child(tr("大小:", "Size:")))
                                .children(
                                    [
                                        (2048_u32, "2G"),
                                        (4096, "4G"),
                                        (8192, "8G"),
                                        (16384, "16G"),
                                        (24576, "24G"),
                                    ]
                                    .into_iter()
                                    .map(|(mib, lbl)| {
                                        script_pill(&format!("qmem-{mib}"), lbl, cur_mem == mib)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.workload_mem_mib = mib;
                                                    cx.notify();
                                                }),
                                            )
                                    }),
                                ),
                        )
                    },
                )
                .when(mode == QuickScriptMode::CpuBurn, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(4.0))
                            .child(div().text_color(theme::text_muted()).child("核数:"))
                            .children([2_u32, 4, 8, 16].into_iter().map(|w| {
                                script_pill(&format!("qcpu-{w}"), &format!("{w}核"), cur_cpu == w)
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.workload_cpu_workers = w;
                                            cx.notify();
                                        }),
                                    )
                            })),
                    )
                })
                // Row 4: Duration Selector (including 无截止!)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(4.0))
                        .child(div().text_color(theme::text_muted()).child(tr("时长:", "Limit:")))
                        .children(
                            [
                                (0_u32, tr("无截止", "No Limit")),
                                (300, tr("5分", "5m")),
                                (1800, tr("30分", "30m")),
                                (3600, tr("1时", "1h")),
                            ]
                                .into_iter()
                                .map(|(dur, lbl)| {
                                    script_pill(&format!("qdur-{dur}"), lbl, cur_dur == dur)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.workload_duration_secs = dur;
                                                cx.notify();
                                            }),
                                        )
                                }),
                        ),
                )
                // Row 5: Action Buttons (Run / Status / Stop All)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("cmon-run-script")
                                .flex_1()
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded(px(5.0))
                                .bg(theme::accent_mint())
                                .hover(|s| s.opacity(0.92))
                                .active(|s| s.opacity(0.84))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::bg_base())
                                .tooltip(tip(tr(
                                    "按上方所选参数在当前 SSH 服务器后台启动脚本",
                                    "Run script on active SSH server with selected options",
                                )))
                                .child(if view.workload_busy {
                                    tr("执行中…", "Running…")
                                } else {
                                    tr("启动脚本", "Run Script")
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let kind = match mode {
                                            QuickScriptMode::GpuMem => WorkloadKind::GpuMemoryHold {
                                                gpu_index: cur_gpu,
                                                memory_mib: cur_mem,
                                                duration_secs: cur_dur,
                                            },
                                            QuickScriptMode::GpuBurn => WorkloadKind::GpuComputeBurn {
                                                gpu_index: cur_gpu,
                                                duration_secs: cur_dur,
                                            },
                                            QuickScriptMode::CpuBurn => WorkloadKind::CpuBurn {
                                                workers: cur_cpu,
                                                duration_secs: cur_dur,
                                            },
                                            QuickScriptMode::MemHold => WorkloadKind::MemoryHold {
                                                memory_mib: cur_mem,
                                                duration_secs: cur_dur,
                                            },
                                        };
                                        this.run_workload(sid_run.clone(), kind, cx);
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("cmon-check-status")
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded(px(5.0))
                                .bg(theme::bg_elevated())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_primary())
                                .tooltip(tip(tr("查看当前运行的 AllTerm 占用脚本", "Check running AllTerm scripts")))
                                .child(tr("状态", "Status"))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener({
                                        let sid_st = sid_status.clone();
                                        move |this, _, _, cx| {
                                            this.run_workload(
                                                sid_st.clone(),
                                                WorkloadKind::CheckStatus,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
                        )
                        .child({
                            let sid_susp = sid_status.clone();
                            div()
                                .id("cmon-suspend-all")
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded(px(5.0))
                                .bg(rgb_alpha(0xe4c384, 0.16))
                                .hover(|s| s.bg(rgb_alpha(0xe4c384, 0.28)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::status_warn())
                                .tooltip(tip(tr("挂起所有占用脚本 (SIGSTOP 保留显存/内存)", "Suspend all workload scripts")))
                                .child(tr("挂起", "Pause"))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_workload(
                                            sid_susp.clone(),
                                            WorkloadKind::SuspendAll,
                                            cx,
                                        );
                                    }),
                                )
                        })
                        .child({
                            let sid_res = sid_status.clone();
                            div()
                                .id("cmon-resume-all")
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded(px(5.0))
                                .bg(theme::accent_subtle())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::status_ok())
                                .tooltip(tip(tr("恢复已挂起的占用脚本 (SIGCONT)", "Resume suspended workload scripts")))
                                .child(tr("恢复", "Resume"))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_workload(
                                            sid_res.clone(),
                                            WorkloadKind::ResumeAll,
                                            cx,
                                        );
                                    }),
                                )
                        })
                        .child(
                            div()
                                .id("cmon-stop-all")
                                .h(px(28.0))
                                .px(px(8.0))
                                .rounded(px(5.0))
                                .bg(rgb_alpha(0xf27d80, 0.16))
                                .hover(|s| s.bg(rgb_alpha(0xf27d80, 0.28)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::status_crit())
                                .tooltip(tip(tr("精准停止所有 AllTerm 启动的占用脚本", "Stop all scripts started by AllTerm")))
                                .child(tr("停止全部", "Stop All"))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_workload(
                                            sid_stop.clone(),
                                            WorkloadKind::StopAll,
                                            cx,
                                        );
                                    }),
                                ),
                        ),
                )
                .when_some(view.workload_output.clone(), |el, out| {
                    el.child(
                        div()
                            .p(px(6.0))
                            .rounded(px(5.0))
                            .bg(theme::bg_surface())
                            .text_color(theme::text_secondary())
                            .child(out),
                    )
                }),
        )
}

fn compact_metric_bar(
    label: &str,
    value: String,
    sub: String,
    ratio: f32,
    bar_color: Hsla,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(div().text_color(theme::text_secondary()).child(label.to_string()))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(value),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme::text_muted())
                        .child(sub),
                ),
        )
        .child(
            div()
                .h(px(4.0))
                .w_full()
                .rounded(px(99.0))
                .bg(theme::bg_elevated())
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(ratio.clamp(0.0, 1.0)))
                        .rounded(px(99.0))
                        .bg(bar_color),
                ),
        )
}
