use crate::app::{AllTermApp, AuxTab};
use crate::i18n::tr;
use crate::icons::{icon, Icon};
use crate::theme;
use crate::tooltip::tip;
use gpui::{div, prelude::*, px, Context, MouseButton, SharedString};

/// Dedicated 44px Right Activity Bar inspired by `shell-rs`'s `render_tool_switch`.
/// Ordered by everyday developer/ops usage frequency.
pub fn render_right_activity_bar(
    app: &AllTermApp,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let items: &[(AuxTab, &'static str, Icon, &'static str)] = &[
        (AuxTab::Files, "rrail-files", Icon::Folder, tr("文件", "Files")),
        (AuxTab::Monitor, "rrail-monitor", Icon::Activity, tr("监控", "Monitor")),
        (AuxTab::History, "rrail-history", Icon::History, tr("历史命令", "History")),
        (AuxTab::Snippets, "rrail-snippets", Icon::Command, tr("快捷命令", "Snippets")),
        (AuxTab::Processes, "rrail-processes", Icon::Cpu, tr("进程", "Processes")),
        (AuxTab::Ports, "rrail-ports", Icon::PlugConnected, tr("端口", "Ports")),
        (AuxTab::Tmux, "rrail-tmux", Icon::LayoutGrid, "Tmux"),
        (AuxTab::Services, "rrail-services", Icon::Adjustments, tr("服务", "Services")),
        (AuxTab::Tunnels, "rrail-tunnels", Icon::Network, tr("转发", "Tunnels")),
    ];

    div()
        .id("right-activity-bar")
        .w(px(44.0))
        .h_full()
        .flex_shrink_0()
        .bg(theme::bg_surface())
        .border_l_1()
        .border_color(theme::border_subtle())
        .py(px(8.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(5.0))
        .children(items.iter().map(|&(tab, id, kind, tooltip_text)| {
            let enabled = app.section == crate::app::ActiveSection::Workspace;
            let active = enabled && app.aux_open && app.aux_tab == tab;
            let fg = if !enabled {
                theme::border_subtle()
            } else if active {
                theme::accent_mint()
            } else {
                theme::text_muted()
            };
            let tip_str = if enabled {
                tooltip_text
            } else {
                tr("仅在终端页面可用", "Available in Terminal view")
            };
            div()
                .id(SharedString::from(id))
                .w(px(32.0))
                .h(px(32.0))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(if active {
                    theme::accent_subtle()
                } else {
                    theme::bg_surface()
                })
                .tooltip(tip(tip_str))
                .child(icon(kind, 17.0, fg))
                .when(enabled, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.open_aux_panel(tab, cx);
                            }),
                        )
                })
        }))
}

#[derive(Clone, Debug)]
pub struct TmuxSessionRow {
    pub name: String,
    pub windows: String,
    pub attached: bool,
}

#[derive(Clone, Debug)]
pub struct ProcessRow {
    pub pid: String,
    pub cpu: String,
    pub mem: String,
    pub comm: String,
    pub args: String,
}

#[derive(Clone, Debug)]
pub struct PortRow {
    pub proto: String,
    pub state: String,
    pub local_addr: String,
    #[allow(dead_code)]
    pub process: String,
}

#[derive(Clone, Debug)]
pub struct ServiceRow {
    pub unit: String,
    pub active: String,
    #[allow(dead_code)]
    pub sub: String,
    #[allow(dead_code)]
    pub description: String,
}

#[derive(Default)]
pub struct RemoteToolsState {
    pub session_id: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    pub tmux_available: bool,
    pub tmux_sessions: Vec<TmuxSessionRow>,
    pub processes: Vec<ProcessRow>,
    pub proc_sort_mem: bool,
    pub ports: Vec<PortRow>,
    pub services: Vec<ServiceRow>,
    pub service_system_scope: bool,
    pub history: Vec<String>,
}

pub fn parse_tmux_sessions(raw: &str) -> (bool, Vec<TmuxSessionRow>) {
    if raw.trim().starts_with("__NO_TMUX__") {
        return (false, Vec::new());
    }
    let mut rows = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("__NO_TMUX__") {
            continue;
        }
        let mut parts = trimmed.split('|');
        let Some(name) = parts.next() else {
            continue;
        };
        let windows = parts.next().unwrap_or("1").to_string();
        let attached = parts.next().unwrap_or("0") != "0";
        if !name.is_empty() {
            rows.push(TmuxSessionRow {
                name: name.to_string(),
                windows,
                attached,
            });
        }
    }
    (true, rows)
}

pub fn parse_processes(raw: &str) -> Vec<ProcessRow> {
    raw.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 4 {
                return None;
            }
            Some(ProcessRow {
                pid: parts[0].to_string(),
                cpu: parts[1].to_string(),
                mem: parts[2].to_string(),
                comm: parts[3].to_string(),
                args: parts[4..].join(" "),
            })
        })
        .collect()
}

pub fn parse_ports(raw: &str) -> Vec<PortRow> {
    raw.lines()
        .filter_map(|line| {
            let t = line.trim();
            if t.is_empty()
                || t.starts_with("Netid")
                || t.starts_with("Proto")
                || t.starts_with("Active")
            {
                return None;
            }
            let parts: Vec<&str> = t.split_whitespace().collect();
            if parts.len() < 5 {
                return None;
            }
            Some(PortRow {
                proto: parts[0].to_string(),
                state: parts[1].to_string(),
                local_addr: parts[4].to_string(),
                process: parts.get(6).copied().unwrap_or("").to_string(),
            })
        })
        .take(60)
        .collect()
}

pub fn parse_services(raw: &str) -> Vec<ServiceRow> {
    raw.lines()
        .filter_map(|line| {
            let t = line.trim();
            if t.is_empty() || !t.contains(".service") {
                return None;
            }
            let parts: Vec<&str> = t.split_whitespace().collect();
            if parts.len() < 4 {
                return None;
            }
            let start = if parts[0] == "●" { 1 } else { 0 };
            let unit = parts.get(start)?;
            let active = parts.get(start + 2).copied().unwrap_or("unknown");
            let sub = parts.get(start + 3).copied().unwrap_or("");
            let description = if parts.len() > start + 4 {
                parts[start + 4..].join(" ")
            } else {
                String::new()
            };
            Some(ServiceRow {
                unit: (*unit).to_string(),
                active: active.to_string(),
                sub: sub.to_string(),
                description,
            })
        })
        .take(50)
        .collect()
}

pub fn parse_history(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|l| {
            // Strip zsh extended history prefix `: 1700000000:0;cmd`
            if let Some(rest) = l.strip_prefix(": ") {
                if let Some((_, cmd)) = rest.split_once(';') {
                    return cmd.trim();
                }
            }
            l.trim()
        })
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(ToOwned::to_owned)
        .rev()
        .take(80)
        .collect()
}

fn tool_toolbar(
    refresh_id: &'static str,
    subtitle: String,
    tab: AuxTab,
    extra: Option<gpui::AnyElement>,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let ui_sm = theme::ui_font_sm_px();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .pb(px(6.0))
        .child(
            div()
                .text_size(px(ui_sm))
                .text_color(theme::text_muted())
                .truncate()
                .child(subtitle),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .when_some(extra, |el, e| el.child(e))
                .child(
                    div()
                        .id(SharedString::from(refresh_id))
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(6.0))
                        .bg(theme::bg_base())
                        .hover(|s| s.bg(theme::bg_hover()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(tip(tr("刷新数据", "Refresh")))
                        .child(icon(Icon::Refresh, 12.0, theme::text_secondary()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.refresh_remote_tool(tab, cx);
                            }),
                        ),
                ),
        )
}

fn empty_ssh_notice(msg: &'static str) -> gpui::AnyElement {
    div()
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(theme::bg_base())
        .border_1()
        .border_color(theme::border_subtle())
        .text_size(px(theme::ui_font_sm_px()))
        .text_color(theme::text_muted())
        .child(msg)
        .into_any_element()
}

pub fn render_tmux_panel(
    app: &AllTermApp,
    has_ssh: bool,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let st = &app.remote_tools;
    let ui_sm = theme::ui_font_sm_px();
    div()
        .id("aux-tmux-panel")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(tool_toolbar(
            "tmux-refresh",
            if !has_ssh {
                tr("未连接 SSH", "No SSH").into()
            } else if st.loading {
                tr("正在检测 tmux…", "Checking tmux…").into()
            } else if !st.tmux_available {
                tr("未检测到 tmux", "tmux not installed").into()
            } else {
                format!("{} 个会话", st.tmux_sessions.len())
            },
            AuxTab::Tmux,
            has_ssh.then(|| {
                div()
                    .id("tmux-new-btn")
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(theme::accent_subtle())
                    .hover(|s| s.bg(theme::bg_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(11.0))
                    .text_color(theme::accent_mint())
                    .child(icon(Icon::Plus, 11.0, theme::accent_mint()))
                    .child(tr("新建", "New"))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.send_snippet_to_focused("tmux new -s main", cx);
                        }),
                    )
                    .into_any_element()
            }),
            cx,
        ))
        .when(!has_ssh, |el| {
            el.child(empty_ssh_notice(tr(
                "连接 SSH 会话后可自动检测并进入 tmux。",
                "Connect an SSH session to detect and attach tmux.",
            )))
        })
        .when_some(st.error.clone(), |el, err| {
            el.child(empty_ssh_notice(Box::leak(err.into_boxed_str())))
        })
        .when(has_ssh && st.tmux_available && st.tmux_sessions.is_empty() && !st.loading, |el| {
            el.child(empty_ssh_notice(tr(
                "当前没有运行中的 tmux 会话，点击右上角「新建」。",
                "No active tmux sessions. Click New above to start one.",
            )))
        })
        .children(st.tmux_sessions.iter().map(|row| {
            let cmd = format!("tmux attach -t '{}'", row.name.replace('\'', "'\\''"));
            div()
                .id(SharedString::from(format!("tmux-row-{}", row.name)))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::accent_mint()))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.send_snippet_to_focused(&cmd, cx);
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(icon(Icon::LayoutGrid, 14.0, theme::accent_mint()))
                        .child(
                            div()
                                .text_size(px(ui_sm))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(row.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(11.0))
                        .text_color(if row.attached {
                            theme::status_ok()
                        } else {
                            theme::text_muted()
                        })
                        .child(format!("{} 窗口", row.windows))
                        .when(row.attached, |el| el.child("· 已附着")),
                )
        }))
}

pub fn render_processes_panel(
    app: &AllTermApp,
    has_ssh: bool,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let st = &app.remote_tools;
    let sort_mem = st.proc_sort_mem;
    div()
        .id("aux-proc-panel")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(tool_toolbar(
            "proc-refresh",
            if !has_ssh {
                tr("未连接 SSH", "No SSH").into()
            } else {
                format!("仅当前用户 · {} 项", st.processes.len())
            },
            AuxTab::Processes,
            has_ssh.then(|| {
                div()
                    .id("proc-sort-toggle")
                    .h(px(24.0))
                    .px(px(7.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_base())
                    .hover(|s| s.bg(theme::bg_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .text_color(theme::text_secondary())
                    .child(if sort_mem { "按 MEM" } else { "按 CPU" })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.remote_tools.proc_sort_mem = !this.remote_tools.proc_sort_mem;
                            this.refresh_remote_tool(AuxTab::Processes, cx);
                        }),
                    )
                    .into_any_element()
            }),
            cx,
        ))
        .when(!has_ssh, |el| {
            el.child(empty_ssh_notice(tr(
                "连接 SSH 会话后可查看当前用户进程。",
                "Connect an SSH session to inspect user processes.",
            )))
        })
        .children(st.processes.iter().map(|p| {
            let pid_term = p.pid.clone();
            let pid_kill = p.pid.clone();
            div()
                .id(SharedString::from(format!("proc-{}", p.pid)))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme::accent_mint())
                                        .child(p.pid.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(p.comm.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .text_size(px(11.0))
                                .child(
                                    div()
                                        .text_color(theme::status_warn())
                                        .child(format!("{}%", p.cpu)),
                                )
                                .child(
                                    div()
                                        .text_color(theme::text_muted())
                                        .child(format!("{}%", p.mem)),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("proc-term-{}", p.pid)))
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme::bg_elevated())
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .text_size(px(10.0))
                                        .text_color(theme::text_secondary())
                                        .tooltip(tip(tr("发送 SIGTERM 结束进程", "Send SIGTERM")))
                                        .child("结束")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.run_remote_action(
                                                    &format!("kill -TERM {pid_term}"),
                                                    AuxTab::Processes,
                                                    cx,
                                                );
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("proc-kill-{}", p.pid)))
                                        .px(px(4.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme::bg_elevated())
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .text_size(px(10.0))
                                        .text_color(theme::status_crit())
                                        .tooltip(tip(tr("发送 SIGKILL 强制结束", "Send SIGKILL")))
                                        .child("强杀")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.run_remote_action(
                                                    &format!("kill -KILL {pid_kill}"),
                                                    AuxTab::Processes,
                                                    cx,
                                                );
                                            }),
                                        ),
                                ),
                        ),
                )
                .when(!p.args.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme::text_muted())
                            .truncate()
                            .child(p.args.clone()),
                    )
                })
        }))
}

pub fn render_ports_panel(
    app: &AllTermApp,
    has_ssh: bool,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let st = &app.remote_tools;
    div()
        .id("aux-ports-panel")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(tool_toolbar(
            "ports-refresh",
            if !has_ssh {
                tr("未连接 SSH", "No SSH").into()
            } else {
                format!("监听端口 · {} 项 (点击复制)", st.ports.len())
            },
            AuxTab::Ports,
            None,
            cx,
        ))
        .when(!has_ssh, |el| {
            el.child(empty_ssh_notice(tr(
                "连接 SSH 会话后可查看网络端口监听。",
                "Connect an SSH session to inspect listening ports.",
            )))
        })
        .children(st.ports.iter().enumerate().map(|(i, row)| {
            let addr_copy = row.local_addr.clone();
            div()
                .id(SharedString::from(format!("port-{i}-{}", row.local_addr)))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::accent_mint()))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.copy_text_with_toast(&addr_copy, tr("已复制监听地址", "Copied address"), cx);
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(
                            div()
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(theme::bg_elevated())
                                .text_size(px(10.0))
                                .text_color(theme::accent_blue())
                                .child(row.proto.to_uppercase()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(row.local_addr.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme::text_muted())
                        .truncate()
                        .child(row.state.clone()),
                )
        }))
}

pub fn render_services_panel(
    app: &AllTermApp,
    has_ssh: bool,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let st = &app.remote_tools;
    let is_sys = st.service_system_scope;
    div()
        .id("aux-services-panel")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(tool_toolbar(
            "svc-refresh",
            if !has_ssh {
                tr("未连接 SSH", "No SSH").into()
            } else {
                format!(
                    "{} · {} 项",
                    if is_sys { "系统服务" } else { "用户服务" },
                    st.services.len()
                )
            },
            AuxTab::Services,
            has_ssh.then(|| {
                div()
                    .id("svc-scope-toggle")
                    .h(px(24.0))
                    .px(px(7.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_base())
                    .hover(|s| s.bg(theme::bg_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .text_size(px(11.0))
                    .text_color(theme::text_secondary())
                    .child(if is_sys { "切至用户" } else { "切至系统" })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.remote_tools.service_system_scope =
                                !this.remote_tools.service_system_scope;
                            this.refresh_remote_tool(AuxTab::Services, cx);
                        }),
                    )
                    .into_any_element()
            }),
            cx,
        ))
        .when(!has_ssh, |el| {
            el.child(empty_ssh_notice(tr(
                "连接 SSH 会话后可管理 systemd 服务。",
                "Connect an SSH session to manage systemd services.",
            )))
        })
        .children(st.services.iter().map(|s| {
            let dot_col = match s.active.as_str() {
                "active" => theme::status_ok(),
                "failed" => theme::status_crit(),
                _ => theme::status_offline(),
            };
            let prefix = if is_sys {
                "systemctl"
            } else {
                "systemctl --user"
            };
            let unit_r = s.unit.clone();
            let unit_s = s.unit.clone();
            let cmd_restart = format!("{prefix} restart '{unit_r}'");
            let cmd_toggle = if s.active == "active" {
                format!("{prefix} stop '{unit_s}'")
            } else {
                format!("{prefix} start '{unit_s}'")
            };
            let toggle_icon = if s.active == "active" {
                Icon::Stop
            } else {
                Icon::Play
            };
            div()
                .id(SharedString::from(format!("svc-{}", s.unit)))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_col))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(s.unit.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("svc-rst-{}", s.unit)))
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(px(5.0))
                                .hover(|st| st.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(tip(tr("重启服务", "Restart service")))
                                .child(icon(Icon::RotateClockwise, 12.0, theme::text_secondary()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_remote_action(&cmd_restart, AuxTab::Services, cx);
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("svc-tog-{}", s.unit)))
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(px(5.0))
                                .hover(|st| st.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(tip(if s.active == "active" {
                                    tr("停止服务", "Stop service")
                                } else {
                                    tr("启动服务", "Start service")
                                }))
                                .child(icon(toggle_icon, 12.0, dot_col))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.run_remote_action(&cmd_toggle, AuxTab::Services, cx);
                                    }),
                                ),
                        ),
                )
        }))
}

pub fn render_history_panel(
    app: &AllTermApp,
    has_ssh: bool,
    cx: &mut Context<AllTermApp>,
) -> impl IntoElement {
    let st = &app.remote_tools;
    div()
        .id("aux-history-panel")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(tool_toolbar(
            "hist-refresh",
            if !has_ssh {
                tr("未连接 SSH", "No SSH").into()
            } else {
                format!("最近 {} 条 (点击发送)", st.history.len())
            },
            AuxTab::History,
            None,
            cx,
        ))
        .when(!has_ssh, |el| {
            el.child(empty_ssh_notice(tr(
                "连接 SSH 会话后可读取当前用户历史命令。",
                "Connect an SSH session to read shell history.",
            )))
        })
        .children(st.history.iter().enumerate().map(|(i, cmd)| {
            let cmd_send = cmd.clone();
            let cmd_copy = cmd.clone();
            div()
                .id(SharedString::from(format!("hist-{i}")))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::accent_mint()))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.send_snippet_to_focused(&cmd_send, cx);
                    }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme::text_primary())
                        .truncate()
                        .flex_1()
                        .child(cmd.clone()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("hist-copy-{i}")))
                        .p(px(3.0))
                        .rounded(px(4.0))
                        .hover(|s| s.bg(theme::bg_active()))
                        .tooltip(tip(tr("复制命令", "Copy command")))
                        .child(icon(Icon::Copy, 11.0, theme::text_muted()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.copy_text_with_toast(
                                    &cmd_copy,
                                    tr("已复制历史命令", "Copied command"),
                                    cx,
                                );
                            }),
                        ),
                )
        }))
}

struct SnippetEntry {
    id: &'static str,
    category: &'static str,
    label: &'static str,
    command: &'static str,
}

const DEFAULT_SNIPPETS: &[SnippetEntry] = &[
    SnippetEntry {
        id: "snp-ls",
        category: "常用",
        label: "列出全部文件",
        command: "ls -la",
    },
    SnippetEntry {
        id: "snp-df",
        category: "系统",
        label: "磁盘空间概览",
        command: "df -h",
    },
    SnippetEntry {
        id: "snp-free",
        category: "系统",
        label: "内存使用情况",
        command: "free -h",
    },
    SnippetEntry {
        id: "snp-top",
        category: "系统",
        label: "实时进程 (top)",
        command: "top",
    },
    SnippetEntry {
        id: "snp-gpu",
        category: "GPU",
        label: "NVIDIA GPU 状态",
        command: "nvidia-smi",
    },
    SnippetEntry {
        id: "snp-ports",
        category: "网络",
        label: "监听端口列表",
        command: "ss -tulpn",
    },
    SnippetEntry {
        id: "snp-docker",
        category: "容器",
        label: "运行中容器",
        command: "docker ps --format 'table {{.ID}}\t{{.Names}}\t{{.Status}}\t{{.Ports}}'",
    },
    SnippetEntry {
        id: "snp-journal",
        category: "日志",
        label: "最近系统错误日志",
        command: "journalctl -p err -n 50 --no-pager",
    },
    SnippetEntry {
        id: "snp-ps-ver",
        category: "Windows",
        label: "PowerShell 版本与路径",
        command: "$PSVersionTable; Get-Location",
    },
];

/// Compact quick-snippets drawer body: click any command to send it into the focused terminal.
pub fn render_snippets_panel(cx: &mut Context<AllTermApp>) -> impl IntoElement {
    let ui_sm = theme::ui_font_sm_px();
    div()
        .id("aux-snippets-panel")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(ui_sm))
                .text_color(theme::text_muted())
                .pb(px(4.0))
                .child(tr(
                    "点击命令直接发送到当前聚焦终端：",
                    "Click a snippet to send it to the focused terminal:",
                )),
        )
        .children(DEFAULT_SNIPPETS.iter().map(|entry| {
            let cmd = entry.command;
            let label = entry.label;
            div()
                .id(SharedString::from(entry.id))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .hover(|s| s.bg(theme::bg_hover()).border_color(theme::accent_mint()))
                .active(|s| s.bg(theme::bg_active()))
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.send_snippet_to_focused(cmd, cx);
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(ui_sm))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(label),
                        )
                        .child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(theme::bg_elevated())
                                .text_size(px(10.0))
                                .text_color(theme::text_muted())
                                .child(entry.category),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme::accent_mint())
                        .truncate()
                        .child(cmd),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tmux_processes_ports_services_history() {
        assert!(!parse_tmux_sessions("__NO_TMUX__\n").0);
        let (ok, rows) = parse_tmux_sessions("dev|3|1\nml|1|0\n");
        assert!(ok);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].attached);
        assert!(!rows[1].attached);

        let procs = parse_processes("1234 45.2 2.1 python3 train.py --epochs 10\n");
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].pid, "1234");
        assert_eq!(procs[0].comm, "python3");

        let ports = parse_ports("tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=100))");
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].local_addr, "0.0.0.0:22");

        let svcs = parse_services("docker.service loaded active running Docker Engine\n");
        assert_eq!(svcs.len(), 1);
        assert_eq!(svcs[0].unit, "docker.service");
        assert_eq!(svcs[0].active, "active");

        let hist = parse_history(": 1700000001:0;ls -la\npwd\n# comment\n");
        assert_eq!(hist, vec!["pwd", "ls -la"]);
    }
}
