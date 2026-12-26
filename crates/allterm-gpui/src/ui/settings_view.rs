use crate::app::{AllTermApp, SettingsTab};
use crate::i18n::{is_en, tr};
use crate::icons::{os_icon_badge, OsKind};
use crate::theme;
use crate::ui::widgets::{render_vertical_scrollbar, setting_pill, setting_row};
use allterm_core::updater::{UpdateChannel, CURRENT_VERSION};
use gpui::{div, prelude::*, px, rgb, Context, MouseButton, SharedString};

const HIGHLIGHT_RULES: &[(&str, &str, &str, u32)] = &[
    ("err", "错误关键字", "ERROR / FATAL / Exception / failed / panic", 0xf27d80),
    ("warn", "警告关键字", "WARN / WARNING / deprecated / timeout", 0xe4c384),
    ("ok", "成功状态", "OK / SUCCESS / DONE / PASSED / active", 0x5fd3a6),
    ("info", "信息日志", "INFO / NOTICE / STARTING / READY", 0x60a5fa),
    ("debug", "调试日志", "DEBUG / TRACE / VERBOSE", 0x94a3b8),
    ("ip", "IP 地址", "IPv4 / IPv6 地址高亮", 0x38bdf8),
    ("url", "URL 链接", "http:// / https:// / ssh://", 0xa78bfa),
    ("path", "文件路径", "/etc/... / /var/... / C:\\...", 0xcbd5e1),
    ("num", "数值与端口", "HTTP 状态码 / 端口号 / 百分比", 0xfbbf24),
    ("uuid", "UUID / Hash", "标准 UUID 与 SHA 哈希摘要", 0xf472b6),
    ("time", "时间戳", "ISO-8601 / HH:MM:SS 时间", 0x818cf8),
];

/// Full-page integrated Settings workspace with a horizontal top category bar
/// inspired by ShellRS (excluding AI features).
pub fn render_settings_page(
    app: &AllTermApp,
    cx: &mut Context<AllTermApp>,
) -> gpui::AnyElement {
    let prefs = app.bridge.core.store.read().preferences;
    let hosts = app.bridge.core.store.read().hosts;
    let active_tab = app.settings_tab;
    let ui_sm = theme::ui_font_sm_px();

    let tabs = [
        (SettingsTab::Appearance, tr("外观", "Appearance")),
        (SettingsTab::Terminal, tr("终端", "Terminal")),
        (SettingsTab::Sftp, "SFTP"),
        (SettingsTab::Highlight, tr("关键字高亮", "Highlight")),
        (SettingsTab::Keybindings, tr("键盘快捷键", "Shortcuts")),
        (SettingsTab::Sync, tr("云同步", "Sync")),
        (SettingsTab::App, tr("应用", "App")),
        (SettingsTab::About, tr("关于", "About")),
    ];

    div()
        .id("settings-page-root")
        .flex()
        .flex_col()
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .bg(theme::bg_base())
        // Horizontal Top Category Bar (no vertical sidebar tree)
        .child(
            div()
                .flex_shrink_0()
                .h(px(44.0))
                .px(px(16.0))
                .bg(theme::bg_surface())
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .children(tabs.into_iter().map(|(tab, label)| {
                            let is_cur = active_tab == tab;
                            div()
                                .id(SharedString::from(format!("sp-tab-{label}")))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(if is_cur {
                                    theme::accent_subtle()
                                } else {
                                    theme::bg_surface()
                                })
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .text_size(px(ui_sm))
                                .font_weight(if is_cur {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::NORMAL
                                })
                                .text_color(if is_cur {
                                    theme::accent_mint()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(label)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.settings_tab = tab;
                                        cx.notify();
                                    }),
                                )
                        })),
                )
                .child(
                    div()
                        .id("sp-back-ws")
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(theme::bg_elevated())
                        .hover(|s| s.bg(theme::bg_hover()))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .text_color(theme::text_secondary())
                        .child(tr("← 返回工作台", "← Back"))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.section = crate::app::ActiveSection::Workspace;
                                cx.notify();
                            }),
                        ),
                ),
        )
        // Scrollable Full-Page Content Area (with visible vertical scrollbar)
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .id("settings-page-scroll")
                        .flex_1()
                        .h_full()
                        .min_h_0()
                        .track_scroll(&app.settings_scroll)
                        .overflow_y_scroll()
                        .px(px(24.0))
                        .py(px(20.0))
                        .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(16.0))
                        .text_size(px(ui_sm))
                        .when(active_tab == SettingsTab::Appearance, |el| {
                            el.child(section_block(
                                tr("常规", "General"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("界面语言", "Language"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "sp-lang-zh",
                                                "简体中文",
                                                prefs.ui_language != "en",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(|p| p.ui_language = "zh".into(), cx);
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "sp-lang-en",
                                                "English",
                                                prefs.ui_language == "en",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(|p| p.ui_language = "en".into(), cx);
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("界面密度", "Density"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "sp-den-std",
                                                tr("标准", "Standard"),
                                                prefs.ui_density != "compact",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(|p| p.ui_density = "standard".into(), cx);
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "sp-den-cmp",
                                                tr("紧凑", "Compact"),
                                                prefs.ui_density == "compact",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(|p| p.ui_density = "compact".into(), cx);
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("界面字号", "UI Font Size"),
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "sp-ufs-dec",
                                                "−",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.ui_font_size = p.ui_font_size.saturating_sub(1).max(11),
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(div().w(px(48.0)).text_center().child(format!("{} px", prefs.ui_font_size)))
                                            .child(setting_pill(
                                                "sp-ufs-inc",
                                                "+",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.ui_font_size = (p.ui_font_size + 1).min(18),
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("文件目录字号", "File List Font Size"),
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "sp-ffs-dec",
                                                "−",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.file_font_size = p.file_font_size.saturating_sub(1).max(11),
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(div().w(px(48.0)).text_center().child(format!("{} px", prefs.file_font_size)))
                                            .child(setting_pill(
                                                "sp-ffs-inc",
                                                "+",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.file_font_size = (p.file_font_size + 1).min(20),
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("左侧导航栏文字", "Rail Labels"),
                                        toggle_pills(
                                            "sp-rail",
                                            prefs.show_rail_labels,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.show_rail_labels = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.show_rail_labels = false, cx);
                                            }),
                                        ),
                                    )),
                            ))
                            .child(section_block(
                                tr("主题", "Theme"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("配色方案", "Palette"),
                                        div().flex().flex_wrap().gap(px(6.0)).children(
                                            [
                                                ("dark", tr("默认深色", "Dark")),
                                                ("flat-dark", tr("扁平深色", "Flat Dark")),
                                                ("light", tr("扁平浅色", "Light")),
                                                ("midnight", tr("午夜黑", "Midnight")),
                                                ("slate", tr("石板灰", "Slate")),
                                            ]
                                            .into_iter()
                                            .map(|(k, lbl)| {
                                                let k_s = k.to_string();
                                                setting_pill(
                                                    &format!("sp-thm-{k}"),
                                                    lbl,
                                                    prefs.ui_theme == k,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let v = k_s.clone();
                                                        this.update_preferences(|p| p.ui_theme = v, cx);
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("品牌强调色", "Accent Color"),
                                        div().flex().gap(px(6.0)).children(
                                            [
                                                ("mint", tr("薄荷绿", "Mint")),
                                                ("blue", tr("冰川蓝", "Blue")),
                                                ("amber", tr("琥珀金", "Amber")),
                                                ("violet", tr("紫罗兰", "Violet")),
                                            ]
                                            .into_iter()
                                            .map(|(k, lbl)| {
                                                let k_s = k.to_string();
                                                setting_pill(
                                                    &format!("sp-acc-{k}"),
                                                    lbl,
                                                    prefs.accent_color == k,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let v = k_s.clone();
                                                        this.update_preferences(|p| p.accent_color = v, cx);
                                                    }),
                                                )
                                            }),
                                        ),
                                    )),
                            ))
                            .child(bg_image_section(
                                "light-bg",
                                tr("浅色背景图", "Light Background Image"),
                                &prefs.light_bg_image,
                                prefs.light_bg_opacity,
                                cx,
                                true,
                            ))
                            .child(bg_image_section(
                                "dark-bg",
                                tr("深色背景图", "Dark Background Image"),
                                &prefs.dark_bg_image,
                                prefs.dark_bg_opacity,
                                cx,
                                false,
                            ))
                        })
                        .when(active_tab == SettingsTab::Terminal, |el| {
                            let local_shells = app.local_shells.clone();
                            let auto_profiles = app.profiles.clone();
                            el.child(section_block(
                                tr("字体配置", "Font Configuration"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("终端字号", "Terminal Font Size"),
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "sp-tfs-dec",
                                                "−",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.terminal_font_size = p.terminal_font_size.saturating_sub(1).max(11),
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(div().w(px(48.0)).text_center().child(format!("{} px", prefs.terminal_font_size)))
                                            .child(setting_pill(
                                                "sp-tfs-inc",
                                                "+",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.terminal_font_size = (p.terminal_font_size + 1).min(24),
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("等宽字体家族", "Font Family"),
                                        div().flex().flex_wrap().gap(px(6.0)).children(
                                            ["Consolas", "Cascadia Mono", "JetBrains Mono", "Courier New"]
                                                .into_iter()
                                                .map(|f| {
                                                    let fs = f.to_string();
                                                    setting_pill(
                                                        &format!("sp-ff-{f}"),
                                                        f,
                                                        prefs.terminal_font_family == f,
                                                        cx.listener(move |this, _, _, cx| {
                                                            let v = fs.clone();
                                                            this.update_preferences(|p| p.terminal_font_family = v, cx);
                                                        }),
                                                    )
                                                }),
                                        ),
                                    )),
                            ))
                            .child(section_block(
                                tr("终端交互", "Interaction"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("光标样式", "Cursor Style"),
                                        div().flex().gap(px(6.0)).children(
                                            [("bar", "竖线 Bar"), ("block", "方块 Block"), ("underline", "下划线")]
                                                .into_iter()
                                                .map(|(k, lbl)| {
                                                    let ks = k.to_string();
                                                    setting_pill(
                                                        &format!("sp-cur-{k}"),
                                                        lbl,
                                                        prefs.terminal_cursor_style == k,
                                                        cx.listener(move |this, _, _, cx| {
                                                            let v = ks.clone();
                                                            this.update_preferences(|p| p.terminal_cursor_style = v, cx);
                                                        }),
                                                    )
                                                }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("选中即复制", "Copy on Select"),
                                        toggle_pills(
                                            "sp-cos",
                                            prefs.copy_on_select,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.copy_on_select = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.copy_on_select = false, cx);
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("右键粘贴", "Right-Click Paste"),
                                        toggle_pills(
                                            "sp-rcp",
                                            prefs.right_click_paste,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.right_click_paste = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.right_click_paste = false, cx);
                                            }),
                                        ),
                                    )),
                            ))
                            .child(section_block(
                                tr("侧栏功能与通知", "Sidebar & Notifications"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("侧栏显示本地终端分组", "Show Local Shells Group"),
                                        toggle_pills(
                                            "sp-loc-grp",
                                            prefs.show_local_shells_group,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.show_local_shells_group = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.show_local_shells_group = false, cx);
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("会话断开时通知", "Notify on Disconnect"),
                                        toggle_pills(
                                            "sp-not-disc",
                                            prefs.notify_on_disconnect,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.notify_on_disconnect = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.notify_on_disconnect = false, cx);
                                            }),
                                        ),
                                    )),
                            ))
                            .child(section_block(
                                tr("本地终端（自动检测本机可用 Shell）", "Local Shells (Auto-detected)"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("默认 Shell", "Default Shell"),
                                        div().flex().flex_wrap().gap(px(6.0)).children(
                                            local_shells.into_iter().map(|s| {
                                                let id_s = s.id.clone();
                                                setting_pill(
                                                    &format!("sp-sh-{}", s.id),
                                                    &s.name,
                                                    prefs.shell == s.id,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let v = id_s.clone();
                                                        this.update_preferences(|p| p.shell = v, cx);
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("加载 PowerShell Profile", "Load Profile"),
                                        toggle_pills(
                                            "sp-load-prof",
                                            prefs.load_profile,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.load_profile = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.load_profile = false, cx);
                                            }),
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .pt(px(8.0))
                                            .border_t_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .child(tr("启动时自动连接", "Auto-connect on Startup")),
                                            )
                                            .children(auto_profiles.into_iter().map(|p| {
                                                let pid_t = p.id.clone();
                                                let is_auto = p.auto_connect;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(6.0))
                                                    .bg(theme::bg_base())
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.0))
                                                            .child(os_icon_badge(OsKind::detect(&p), 16.0))
                                                            .child(p.name),
                                                    )
                                                    .child(setting_pill(
                                                        &format!("sp-auto-{pid_t}"),
                                                        if is_auto {
                                                            tr("已开启", "Enabled")
                                                        } else {
                                                            tr("关闭", "Off")
                                                        },
                                                        is_auto,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.toggle_auto_connect(&pid_t, cx);
                                                        }),
                                                    ))
                                            })),
                                    ),
                            ))
                        })
                        .when(active_tab == SettingsTab::Sftp, |el| {
                            el.child(section_block(
                                tr("传输", "Transfers"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("并行传输线程数", "Concurrency"),
                                        div().flex().gap(px(6.0)).children([1_u8, 2, 4, 6, 8].into_iter().map(|n| {
                                            setting_pill(
                                                &format!("sp-conc-{n}"),
                                                &format!("{n}"),
                                                prefs.transfer_concurrency == n,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.update_preferences(|p| p.transfer_concurrency = n, cx);
                                                }),
                                            )
                                        })),
                                    ))
                                    .child(setting_row(
                                        tr("同名文件冲突策略", "Conflict Policy"),
                                        div().flex().gap(px(6.0)).children(
                                            [
                                                ("overwrite", tr("覆盖", "Overwrite")),
                                                ("skip", tr("跳过", "Skip")),
                                                ("ask", tr("询问", "Ask")),
                                            ]
                                            .into_iter()
                                            .map(|(k, lbl)| {
                                                let ks = k.to_string();
                                                setting_pill(
                                                    &format!("sp-sftp-pol-{k}"),
                                                    lbl,
                                                    prefs.sftp_conflict_policy == k,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let v = ks.clone();
                                                        this.update_preferences(|p| p.sftp_conflict_policy = v, cx);
                                                    }),
                                                )
                                            }),
                                        ),
                                    )),
                            ))
                            .child(section_block(
                                tr("本地目录 / 打开文件 / 文件侧栏 / 文件列表", "Local Dir & List Behavior"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("默认本地目录", "Default Local Directory"),
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .max_w(px(300.0))
                                                    .truncate()
                                                    .text_color(theme::text_muted())
                                                    .child(if prefs.sftp_default_local_dir.is_empty() {
                                                        tr("用户主目录", "User Home").to_string()
                                                    } else {
                                                        prefs.sftp_default_local_dir.clone()
                                                    }),
                                            )
                                            .child(setting_pill(
                                                "sp-sftp-dir-pick",
                                                tr("选择…", "Browse…"),
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                                        let s = dir.to_string_lossy().into_owned();
                                                        this.update_preferences(|p| p.sftp_default_local_dir = s, cx);
                                                    }
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("双击远端文件", "Double-Click Remote File"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "sp-sftp-dbl-tr",
                                                tr("直接下载", "Download"),
                                                prefs.sftp_double_click_action != "edit",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(|p| p.sftp_double_click_action = "transfer".into(), cx);
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "sp-sftp-dbl-ed",
                                                tr("打开编辑器", "Open Editor"),
                                                prefs.sftp_double_click_action == "edit",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(|p| p.sftp_double_click_action = "edit".into(), cx);
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("默认展开传输队列", "Show Transfer Queue"),
                                        toggle_pills(
                                            "sp-sftp-q",
                                            prefs.sftp_show_queue,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.sftp_show_queue = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.sftp_show_queue = false, cx);
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("显示隐藏文件 (点文件)", "Show Hidden Files"),
                                        toggle_pills(
                                            "sp-sftp-hid",
                                            prefs.sftp_show_hidden,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.sftp_show_hidden = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.sftp_show_hidden = false, cx);
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("远端目录收藏 (随 WebDAV 同步)", "Remote Bookmarks (WebDAV synced)"),
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .child(format!(
                                                        "{} {}",
                                                        prefs.sftp_bookmarks.len(),
                                                        tr("个书签", "saved")
                                                    )),
                                            )
                                            .child(setting_pill(
                                                "sp-sftp-bm-reset",
                                                tr("重置默认", "Reset"),
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.sftp_bookmarks = vec!["/".into(), ".".into()],
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    )),
                            ))
                        })
                        .when(active_tab == SettingsTab::Highlight, |el| {
                            el.child(section_block(
                                tr("常规与预览", "General & Preview"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("启用终端关键字高亮", "Enable Keyword Highlighting"),
                                        toggle_pills(
                                            "sp-hl-en",
                                            prefs.keyword_highlight_enabled,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.keyword_highlight_enabled = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.keyword_highlight_enabled = false, cx);
                                            }),
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .p(px(10.0))
                                            .rounded(px(6.0))
                                            .bg(theme::bg_base())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .text_size(px(12.0))
                                            .child(div().text_color(rgb(0x818cf8)).child("2026-12-22 18:30:01"))
                                            .child(div().text_color(rgb(0x60a5fa)).child("[INFO]"))
                                            .child(div().text_color(theme::text_primary()).child("Connected to"))
                                            .child(div().text_color(rgb(0x38bdf8)).child("192.168.1.10"))
                                            .child(div().text_color(rgb(0x5fd3a6)).child("SUCCESS"))
                                            .child(div().text_color(rgb(0xe4c384)).child("WARN: timeout"))
                                            .child(div().text_color(rgb(0xf27d80)).child("ERROR: failed")),
                                    ),
                            ))
                            .child(section_block(
                                tr("规则 (11)", "Rules (11)"),
                                div().flex().flex_col().gap(px(6.0)).children(
                                    HIGHLIGHT_RULES.iter().map(|&(id, name, desc, hex)| {
                                        let enabled = !prefs
                                            .disabled_highlight_rules
                                            .iter()
                                            .any(|r| r == id);
                                        let id_s = id.to_string();
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(6.0))
                                            .bg(theme::bg_base())
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .w(px(10.0))
                                                            .h(px(10.0))
                                                            .rounded(px(99.0))
                                                            .bg(rgb(hex)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(theme::text_primary())
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .child(name),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.0))
                                                            .text_color(theme::text_muted())
                                                            .child(desc),
                                                    ),
                                            )
                                            .child(setting_pill(
                                                &format!("sp-hlr-{id}"),
                                                if enabled { tr("启用", "On") } else { tr("禁用", "Off") },
                                                enabled,
                                                cx.listener(move |this, _, _, cx| {
                                                    let v = id_s.clone();
                                                    this.update_preferences(
                                                        |p| {
                                                            if let Some(pos) = p.disabled_highlight_rules.iter().position(|r| r == &v) {
                                                                p.disabled_highlight_rules.remove(pos);
                                                            } else {
                                                                p.disabled_highlight_rules.push(v);
                                                            }
                                                        },
                                                        cx,
                                                    );
                                                }),
                                            ))
                                    }),
                                ),
                            ))
                        })
                        .when(active_tab == SettingsTab::Keybindings, |el| {
                            el.child(shortcut_group(
                                tr("通用", "General"),
                                &[
                                    ("Ctrl+Shift+P", tr("打开快速命令/连接搜索", "Open command palette")),
                                    ("Ctrl+Shift+B", tr("折叠/展开连接侧栏", "Toggle sidebar")),
                                    ("Ctrl+Shift+1/2/3", tr("切换终端 / 监控 / 文件", "Switch Terminal / Monitor / Files")),
                                    ("Ctrl+Shift+S", tr("打开/返回工作台设置（兼容 Alt+S / Ctrl+,）", "Toggle settings")),
                                    ("Esc", tr("关闭弹窗或退出当前搜索", "Close modal / cancel")),
                                ],
                            ))
                            .child(shortcut_group(
                                tr("标签", "Tabs"),
                                &[
                                    ("Ctrl+Shift+T", tr("新建默认本地终端标签", "New local shell tab")),
                                    ("Ctrl+W", tr("关闭当前终端窗格/标签", "Close active pane / tab")),
                                    (tr("双击标签", "Double-Click"), tr("双击标签页直接关闭", "Double-click tab to close")),
                                ],
                            ))
                            .child(shortcut_group(
                                tr("终端", "Terminal"),
                                &[
                                    ("Ctrl+Shift+F", tr("搜索终端输出", "Find in terminal")),
                                    ("Ctrl+Shift+C", tr("复制终端选中文本", "Copy selection")),
                                    ("Ctrl+Shift+V", tr("粘贴到终端", "Paste to terminal")),
                                    ("Ctrl+Shift+A", tr("全选终端当前屏幕", "Select all visible")),
                                    ("Ctrl+Shift+K", tr("清屏", "Clear screen")),
                                ],
                            ))
                            .child(shortcut_group(
                                tr("输入框与编辑器", "Inputs & Editor"),
                                &[
                                    ("Ctrl+A", tr("全选文本", "Select all")),
                                    ("Ctrl+C / X / V", tr("复制 / 剪切 / 粘贴（文件与连接主机）", "Copy / Cut / Paste (Files & Hosts)")),
                                    ("Delete / F2", tr("删除 / 原地重命名", "Delete / Inline Rename")),
                                    ("Shift+← / →", tr("扩展选中范围", "Extend selection")),
                                    ("Ctrl+S", tr("保存远端文件编辑器", "Save remote file")),
                                ],
                            ))
                        })
                        .when(active_tab == SettingsTab::Sync, |el| {
                            use allterm_core::store::SyncProvider;
                            let provider = app.sync_provider;
                            let has_e2ee_pass = !app
                                .webdav_e2ee_input
                                .read(cx)
                                .text()
                                .trim()
                                .is_empty();
                            let secret_blocked = app.webdav_include_secrets && !has_e2ee_pass;
                            let section_title = match provider {
                                SyncProvider::Webdav => tr("云同步 · WebDAV", "Cloud Sync · WebDAV"),
                                SyncProvider::S3 => tr("云同步 · S3 对象存储", "Cloud Sync · S3 Storage"),
                                SyncProvider::GithubGist => tr("云同步 · GitHub Gist", "Cloud Sync · GitHub Gist"),
                                SyncProvider::GithubRepo => tr("云同步 · GitHub 私有仓库", "Cloud Sync · GitHub Repo"),
                            };
                            let provider_hint = match provider {
                                SyncProvider::Webdav => tr(
                                    "同步文件保存在所填目录下的 AllTerm/allterm-config.json（支持鼠标选择与 Ctrl+A/C/V 编辑）",
                                    "Synced to AllTerm/allterm-config.json under the configured URL.",
                                ),
                                SyncProvider::S3 => tr(
                                    "兼容 Cloudflare R2、AWS S3、阿里云 OSS、腾讯云 COS、Backblaze B2、MinIO 等，使用 AWS SigV4 签名",
                                    "Compatible with R2, AWS S3, OSS, COS, B2, and MinIO via AWS SigV4.",
                                ),
                                SyncProvider::GithubGist => tr(
                                    "使用 GitHub PAT（需 gist 权限）；Gist ID 留空将在首次上传时自动创建私有 Gist",
                                    "Requires a GitHub PAT with `gist` scope; empty Gist ID auto-creates a private Gist.",
                                ),
                                SyncProvider::GithubRepo => tr(
                                    "使用 GitHub PAT（需 repo 权限），同步至指定私有仓库文件，天然支持 Git 历史回滚",
                                    "Requires a GitHub PAT with `repo` scope; full Git commit history included.",
                                ),
                            };
                            el.child(section_block(
                                section_title,
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("同步协议", "Sync Protocol"),
                                        div().flex().flex_wrap().gap(px(6.0)).children(
                                            [
                                                (SyncProvider::Webdav, "WebDAV"),
                                                (SyncProvider::S3, tr("S3 对象存储", "S3 Storage")),
                                                (SyncProvider::GithubGist, "GitHub Gist"),
                                                (SyncProvider::GithubRepo, tr("GitHub 仓库", "GitHub Repo")),
                                            ]
                                            .into_iter()
                                            .map(|(p, lbl)| {
                                                setting_pill(
                                                    &format!("sp-sync-prov-{}", p.short_label()),
                                                    lbl,
                                                    provider == p,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.sync_provider = p;
                                                        let _ = this.bridge.core.sync.set_provider(&this.bridge.core.store, p);
                                                        this.webdav_status = None;
                                                        cx.notify();
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(div().text_color(theme::text_muted()).child(provider_hint))
                                    // WebDAV fields
                                    .when(provider == SyncProvider::Webdav, |el| {
                                        el.child(labeled_input(tr("WebDAV 父目录地址", "WebDAV Base URL"), &app.webdav_url_input))
                                            .child(labeled_input(tr("用户名", "Username"), &app.webdav_user_input))
                                            .child(labeled_input(
                                                tr("密码 / 应用密码（留空保留已保存密码）", "Password (leave empty to keep existing)"),
                                                &app.webdav_pass_input,
                                            ))
                                    })
                                    // S3-compatible fields
                                    .when(provider == SyncProvider::S3, |el| {
                                        el.child(labeled_input(tr("Endpoint 地址", "Endpoint URL"), &app.s3_endpoint_input))
                                            .child(labeled_input(tr("Region 区域（R2 填 auto）", "Region (use auto for R2)"), &app.s3_region_input))
                                            .child(labeled_input("Bucket", &app.s3_bucket_input))
                                            .child(labeled_input(tr("对象路径 (Object Key)", "Object Key"), &app.s3_key_input))
                                            .child(labeled_input("Access Key ID", &app.s3_ak_input))
                                            .child(labeled_input(
                                                tr("Secret Access Key（留空保留已保存密钥）", "Secret Access Key (leave empty to keep saved)"),
                                                &app.s3_sk_input,
                                            ))
                                            .child(setting_row(
                                                tr("Path-Style 寻址（MinIO/R2 推荐开启）", "Path-Style Addressing"),
                                                toggle_pills(
                                                    "sp-s3-ps",
                                                    app.s3_path_style,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.s3_path_style = true;
                                                        cx.notify();
                                                    }),
                                                    cx.listener(|this, _, _, cx| {
                                                        this.s3_path_style = false;
                                                        cx.notify();
                                                    }),
                                                ),
                                            ))
                                    })
                                    // GitHub Gist fields
                                    .when(provider == SyncProvider::GithubGist, |el| {
                                        el.child(labeled_input(
                                            tr("GitHub Token (PAT，留空保留已保存)", "GitHub PAT (leave empty to keep saved)"),
                                            &app.gh_token_input,
                                        ))
                                        .child(labeled_input(
                                            tr("Gist ID（留空自动创建私有 Gist）", "Gist ID (empty to auto-create)"),
                                            &app.gh_gist_id_input,
                                        ))
                                        .child(labeled_input(tr("文件名", "File Name"), &app.gh_path_input))
                                        .child(labeled_input("API Base URL", &app.gh_api_base_input))
                                    })
                                    // GitHub Repo fields
                                    .when(provider == SyncProvider::GithubRepo, |el| {
                                        el.child(labeled_input(
                                            tr("GitHub Token (PAT，留空保留已保存)", "GitHub PAT (leave empty to keep saved)"),
                                            &app.gh_token_input,
                                        ))
                                        .child(labeled_input(tr("私有仓库 (owner/repo)", "Private Repo (owner/repo)"), &app.gh_repo_input))
                                        .child(labeled_input(tr("分支名 (Branch)", "Branch"), &app.gh_branch_input))
                                        .child(labeled_input(tr("文件路径 (File Path)", "File Path"), &app.gh_path_input))
                                        .child(labeled_input("API Base URL", &app.gh_api_base_input))
                                    })
                                    // Shared E2EE & policy controls
                                    .child(labeled_input(
                                        tr("端到端加密口令（AES-256-GCM，可选）", "E2EE Passphrase (AES-256-GCM, optional)"),
                                        &app.webdav_e2ee_input,
                                    ))
                                    .child(setting_row(
                                        tr("上传时包含已保存的连接密码（必须设置加密口令）", "Include Saved Passwords (Requires E2EE Passphrase)"),
                                        toggle_pills(
                                            "sp-dav-sec",
                                            app.webdav_include_secrets,
                                            cx.listener(|this, _, _, cx| {
                                                this.webdav_include_secrets = true;
                                                cx.notify();
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.webdav_include_secrets = false;
                                                cx.notify();
                                            }),
                                        ),
                                    ))
                                    .when(secret_blocked, |el| {
                                        el.child(
                                            div()
                                                .px(px(10.0))
                                                .py(px(6.0))
                                                .rounded(px(6.0))
                                                .bg(theme::bg_base())
                                                .border_1()
                                                .border_color(theme::status_warn())
                                                .text_size(px(12.0))
                                                .text_color(theme::status_warn())
                                                .child(tr(
                                                    "安全要求：已开启「上传连接密码」，请先在上方填写端到端加密口令后才能上传。",
                                                    "Security rule: enter an E2EE passphrase above before uploading saved passwords.",
                                                )),
                                        )
                                    })
                                    .child(setting_row(
                                        tr("变更后自动上传（防抖 3s）", "Auto-Upload on Change (3s debounce)"),
                                        toggle_pills(
                                            "sp-dav-auto",
                                            app.webdav_auto_upload,
                                            cx.listener(|this, _, _, cx| {
                                                this.webdav_auto_upload = true;
                                                cx.notify();
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.webdav_auto_upload = false;
                                                cx.notify();
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("冲突解决策略", "Conflict Policy"),
                                        div().flex().gap(px(6.0)).children(
                                            [
                                                ("keep_both", tr("保留双方", "Keep Both")),
                                                ("local_wins", tr("本地优先", "Local Wins")),
                                                ("remote_wins", tr("远端优先", "Remote Wins")),
                                            ]
                                            .into_iter()
                                            .map(|(k, lbl)| {
                                                let ks = k.to_string();
                                                setting_pill(
                                                    &format!("sp-dav-pol-{k}"),
                                                    lbl,
                                                    app.webdav_conflict_policy == k,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.webdav_conflict_policy = ks.clone();
                                                        cx.notify();
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(action_btn(
                                                "sp-dav-save",
                                                tr("保存设置", "Save Settings"),
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    let res = match this.sync_provider {
                                                        SyncProvider::Webdav => {
                                                            let url = this.webdav_url_input.read(cx).text().to_string();
                                                            let user = this.webdav_user_input.read(cx).text().to_string();
                                                            let pass = this.webdav_pass_input.read(cx).text().to_string();
                                                            let val = serde_json::json!({
                                                                "url": url,
                                                                "username": user,
                                                                "password": pass,
                                                                "autoUpload": this.webdav_auto_upload,
                                                                "conflictPolicy": this.webdav_conflict_policy,
                                                            });
                                                            this.bridge.core.dav.save(&this.bridge.core.store, val).map(|_| {
                                                                this.webdav_url = url;
                                                                this.webdav_user = user;
                                                                this.webdav_pass_input.update(cx, |i, icx| i.clear(icx));
                                                                let _ = this.bridge.core.sync.set_provider(&this.bridge.core.store, SyncProvider::Webdav);
                                                                tr("WebDAV 同步设置已保存", "WebDAV sync settings saved").to_string()
                                                            })
                                                        }
                                                        SyncProvider::S3 => {
                                                            let val = serde_json::json!({
                                                                "endpoint": this.s3_endpoint_input.read(cx).text().to_string(),
                                                                "region": this.s3_region_input.read(cx).text().to_string(),
                                                                "bucket": this.s3_bucket_input.read(cx).text().to_string(),
                                                                "objectKey": this.s3_key_input.read(cx).text().to_string(),
                                                                "accessKeyId": this.s3_ak_input.read(cx).text().to_string(),
                                                                "secretAccessKey": this.s3_sk_input.read(cx).text().to_string(),
                                                                "pathStyle": this.s3_path_style,
                                                                "autoUpload": this.webdav_auto_upload,
                                                                "conflictPolicy": this.webdav_conflict_policy,
                                                            });
                                                            this.bridge.core.sync.save_s3(&this.bridge.core.store, val).map(|v| {
                                                                this.s3_sk_input.update(cx, |i, icx| i.clear(icx));
                                                                v["message"].as_str().unwrap_or("S3 设置已保存").to_string()
                                                            })
                                                        }
                                                        SyncProvider::GithubGist | SyncProvider::GithubRepo => {
                                                            let val = serde_json::json!({
                                                                "token": this.gh_token_input.read(cx).text().to_string(),
                                                                "gistId": this.gh_gist_id_input.read(cx).text().to_string(),
                                                                "repo": this.gh_repo_input.read(cx).text().to_string(),
                                                                "branch": this.gh_branch_input.read(cx).text().to_string(),
                                                                "filePath": this.gh_path_input.read(cx).text().to_string(),
                                                                "apiBase": this.gh_api_base_input.read(cx).text().to_string(),
                                                                "autoUpload": this.webdav_auto_upload,
                                                                "conflictPolicy": this.webdav_conflict_policy,
                                                            });
                                                            this.bridge.core.sync.save_github(&this.bridge.core.store, this.sync_provider, val).map(|v| {
                                                                this.gh_token_input.update(cx, |i, icx| i.clear(icx));
                                                                v["message"].as_str().unwrap_or("GitHub 设置已保存").to_string()
                                                            })
                                                        }
                                                    };
                                                    this.webdav_status = Some(match res {
                                                        Ok(msg) => msg,
                                                        Err(e) => e,
                                                    });
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(action_btn(
                                                "sp-dav-test",
                                                tr("测试连接", "Test"),
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    let bridge = this.bridge.clone();
                                                    let bridge_task = bridge.clone();
                                                    let (tx, rx) = tokio::sync::oneshot::channel();
                                                    bridge.spawn_tokio(async move {
                                                        let res = bridge_task
                                                            .core
                                                            .sync
                                                            .sync_with_options(
                                                                &bridge_task.core.dav,
                                                                bridge_task.core.store.clone(),
                                                                "test",
                                                                None,
                                                                false,
                                                            )
                                                            .await;
                                                        let _ = tx.send(res);
                                                    });
                                                    cx.spawn(async move |this, cx| {
                                                        if let Ok(res) = rx.await {
                                                            let _ = this.update(cx, |app, cx| {
                                                                app.webdav_status = Some(match res {
                                                                    Ok(v) => v["message"].as_str().unwrap_or("连接成功").to_string(),
                                                                    Err(e) => e,
                                                                });
                                                                cx.notify();
                                                            });
                                                        }
                                                    }).detach();
                                                }),
                                            ))
                                            .child(action_btn(
                                                "sp-dav-up",
                                                if app.webdav_include_secrets {
                                                    tr("加密上传（含密码）", "Encrypted Upload (+Passwords)")
                                                } else if has_e2ee_pass {
                                                    tr("加密上传配置", "Encrypted Upload")
                                                } else {
                                                    tr("上传配置", "Upload Config")
                                                },
                                                true,
                                                cx.listener(|this, _, _, cx| {
                                                    let pass = this.webdav_e2ee_input.read(cx).text().to_string();
                                                    let inc = this.webdav_include_secrets;
                                                    if inc && pass.trim().is_empty() {
                                                        this.webdav_status = Some(tr("上传连接密码必须设置端到端加密口令！", "E2EE passphrase is required to upload passwords!").into());
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let bridge = this.bridge.clone();
                                                    let bridge_task = bridge.clone();
                                                    let (tx, rx) = tokio::sync::oneshot::channel();
                                                    bridge.spawn_tokio(async move {
                                                        let p = (!pass.is_empty()).then_some(pass.as_str());
                                                        let res = bridge_task
                                                            .core
                                                            .sync
                                                            .sync_with_options(
                                                                &bridge_task.core.dav,
                                                                bridge_task.core.store.clone(),
                                                                "upload",
                                                                p,
                                                                inc,
                                                            )
                                                            .await;
                                                        let _ = tx.send(res);
                                                    });
                                                    cx.spawn(async move |this, cx| {
                                                        if let Ok(res) = rx.await {
                                                            let _ = this.update(cx, |app, cx| {
                                                                if let Ok(ref v) = res {
                                                                    if let Some(gid) = v["gistId"].as_str().filter(|s| !s.is_empty()) {
                                                                        app.gh_gist_id_input.update(cx, |inp, icx| {
                                                                            inp.set_text(gid.to_string(), icx);
                                                                        });
                                                                    }
                                                                }
                                                                app.webdav_status = Some(match res {
                                                                    Ok(v) => v["message"].as_str().unwrap_or("已同步").to_string(),
                                                                    Err(e) => e,
                                                                });
                                                                cx.notify();
                                                            });
                                                        }
                                                    }).detach();
                                                }),
                                            ))
                                            .child(action_btn(
                                                "sp-dav-down",
                                                tr("解密恢复", "Decrypt & Restore"),
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    let pass = this.webdav_e2ee_input.read(cx).text().to_string();
                                                    let bridge = this.bridge.clone();
                                                    let bridge_task = bridge.clone();
                                                    let (tx, rx) = tokio::sync::oneshot::channel();
                                                    bridge.spawn_tokio(async move {
                                                        let p = (!pass.is_empty()).then_some(pass.as_str());
                                                        let res = bridge_task
                                                            .core
                                                            .sync
                                                            .sync_with_options(
                                                                &bridge_task.core.dav,
                                                                bridge_task.core.store.clone(),
                                                                "download",
                                                                p,
                                                                true,
                                                            )
                                                            .await;
                                                        let _ = tx.send(res);
                                                    });
                                                    cx.spawn(async move |this, cx| {
                                                        if let Ok(res) = rx.await {
                                                            let _ = this.update(cx, |app, cx| {
                                                                match res {
                                                                    Ok(v) => {
                                                                        app.reload_profiles();
                                                                        app.apply_restored_preferences(cx);
                                                                        app.webdav_status = Some(v["message"].as_str().unwrap_or("已恢复").to_string());
                                                                    }
                                                                    Err(e) => app.webdav_status = Some(e),
                                                                }
                                                                cx.notify();
                                                            });
                                                        }
                                                    }).detach();
                                                }),
                                            )),
                                    )
                                    .when_some(app.webdav_status.clone(), |el, msg| {
                                        el.child(div().text_color(theme::accent_mint()).child(msg))
                                    }),
                            ))
                        })
                        .when(active_tab == SettingsTab::App, |el| {
                            el.child(section_block(
                                tr("窗口与应用锁", "Window & App Lock"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("关闭活跃会话时确认", "Confirm Closing Active Session"),
                                        toggle_pills(
                                            "sp-conf-close",
                                            prefs.confirm_close_active,
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.confirm_close_active = true, cx);
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.update_preferences(|p| p.confirm_close_active = false, cx);
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("空闲自动应用锁", "Idle App Lock"),
                                        div().flex().gap(px(6.0)).children(
                                            [(0_u16, tr("关闭", "Off")), (5, "5m"), (15, "15m"), (30, "30m")]
                                                .into_iter()
                                                .map(|(m, lbl)| {
                                                    setting_pill(
                                                        &format!("sp-lock-{m}"),
                                                        lbl,
                                                        prefs.app_lock_mins == m,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.update_preferences(|p| p.app_lock_mins = m, cx);
                                                        }),
                                                    )
                                                }),
                                        ),
                                    )),
                            ))
                            .child(section_block(
                                tr("网络与安全", "Network & Security"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("SSH Keepalive 心跳", "SSH Keepalive"),
                                        div().flex().gap(px(6.0)).children(
                                            [(0_u16, tr("关闭", "Off")), (15, "15s"), (30, "30s"), (60, "60s")]
                                                .into_iter()
                                                .map(|(s, lbl)| {
                                                    setting_pill(
                                                        &format!("sp-ka-{s}"),
                                                        lbl,
                                                        prefs.ssh_keepalive_secs == s,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.update_preferences(|p| p.ssh_keepalive_secs = s, cx);
                                                        }),
                                                    )
                                                }),
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .pt(px(8.0))
                                            .border_t_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(div().text_color(theme::text_muted()).child(format!(
                                                "{} ({})",
                                                tr("已信任 SSH 主机指纹", "Trusted SSH Host Keys"),
                                                hosts.len()
                                            )))
                                            .when(hosts.is_empty(), |el| {
                                                el.child(div().text_color(theme::text_muted()).child(tr("暂无已保存的主机指纹。", "No trusted host keys.")))
                                            })
                                            .children(hosts.into_iter().take(12).map(|(target, fp)| {
                                                let t_del = target.clone();
                                                let f_del = fp.clone();
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(6.0))
                                                    .bg(theme::bg_base())
                                                    .child(format!("{target} · {}", &fp[..fp.len().min(20)]))
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!("sp-fk-{target}")))
                                                            .px(px(6.0))
                                                            .py(px(2.0))
                                                            .rounded(px(4.0))
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .cursor_pointer()
                                                            .text_color(theme::status_crit())
                                                            .child(tr("移除", "Remove"))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    let _ = this.bridge.core.store.forget_host_key(&t_del, &f_del);
                                                                    cx.notify();
                                                                }),
                                                            ),
                                                    )
                                            })),
                                    ),
                            ))
                        })
                        .when(active_tab == SettingsTab::About, |el| {
                            let paths = &app.bridge.core.paths;
                            let root_str = paths.root_dir.display().to_string();
                            let logs_str = paths.logs_dir.display().to_string();
                            el.child(section_block(
                                tr("应用更新", "Software Updates"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("更新频道", "Update Channel"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "sp-upd-stable",
                                                "Stable",
                                                app.updater_cfg.channel == UpdateChannel::Stable,
                                                cx.listener(|this, _, _, cx| {
                                                    this.updater_cfg.channel = UpdateChannel::Stable;
                                                    let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "sp-upd-beta",
                                                "Beta",
                                                app.updater_cfg.channel == UpdateChannel::Beta,
                                                cx.listener(|this, _, _, cx| {
                                                    this.updater_cfg.channel = UpdateChannel::Beta;
                                                    let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                    cx.notify();
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("启动时自动检查更新", "Auto-check on Startup"),
                                        toggle_pills(
                                            "sp-upd-auto",
                                            app.updater_cfg.auto_check,
                                            cx.listener(|this, _, _, cx| {
                                                this.updater_cfg.auto_check = true;
                                                let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                cx.notify();
                                            }),
                                            cx.listener(|this, _, _, cx| {
                                                this.updater_cfg.auto_check = false;
                                                let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                cx.notify();
                                            }),
                                        ),
                                    ))
                                    .child(labeled_input(
                                        tr("GitHub 下载镜像前缀（可选）", "GitHub Mirror Prefix (Optional)"),
                                        &app.updater_mirror_input_box,
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(action_btn(
                                                "sp-upd-save",
                                                tr("保存镜像设置", "Save Mirror"),
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    let trimmed = this.updater_mirror_input_box.read(cx).text().trim().to_string();
                                                    this.updater_cfg.mirror_prefix = (!trimmed.is_empty()).then_some(trimmed);
                                                    let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                    this.update_status = Some(tr("更新设置已保存", "Updater settings saved").into());
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(action_btn(
                                                "sp-upd-check",
                                                if app.update_checking {
                                                    tr("检查中...", "Checking...")
                                                } else {
                                                    tr("立即检查更新", "Check for Updates")
                                                },
                                                true,
                                                cx.listener(|this, _, _, cx| {
                                                    this.check_for_updates(true, cx);
                                                }),
                                            )),
                                    )
                                    .when_some(app.update_status.clone(), |el, msg| {
                                        el.child(div().text_color(theme::accent_mint()).child(msg))
                                    }),
                            ))
                            .child(section_block(
                                tr("隐私与目录", "Privacy & Storage"),
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .text_size(px(12.0))
                                    .text_color(theme::text_muted())
                                    .child(format!("AllTerm v{CURRENT_VERSION} · {}", paths.app_id))
                                    .child(format!("{} {root_str}", tr("数据目录:", "Data Dir:")))
                                    .child(format!("{} {logs_str}", tr("日志目录:", "Logs Dir:")))
                                    .child(if is_en() {
                                        "Zero telemetry. Credentials are encrypted with Windows DPAPI and only leave the device when Cloud Sync (WebDAV / S3 / GitHub) E2EE password sync is explicitly enabled."
                                    } else {
                                        "零遥测收集。本机凭据使用 Windows DPAPI 加密保存；仅在你显式开启「上传连接密码」并设置端到端加密口令时才会加密上传至云同步服务（WebDAV / S3 / GitHub）。"
                                    }),
                            ))
                        }),
                ),
            )
            .child(render_vertical_scrollbar("settings-scrollbar", &app.settings_scroll)),
        )
        .into_any_element()
}

fn section_block(title: &'static str, body: impl IntoElement) -> impl IntoElement {
    div()
        .p(px(16.0))
        .rounded(px(8.0))
        .bg(theme::bg_surface())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_primary())
                .child(title),
        )
        .child(body)
}

fn bg_image_section(
    id_prefix: &'static str,
    title: &'static str,
    path: &str,
    opacity: u8,
    cx: &mut Context<AllTermApp>,
    is_light: bool,
) -> impl IntoElement {
    let display = if path.is_empty() {
        tr("未设置背景图", "No background image").to_string()
    } else {
        path.to_string()
    };
    section_block(
        title,
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(setting_row(
                tr("图片路径", "Image Path"),
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().max_w(px(280.0)).truncate().text_color(theme::text_muted()).child(display))
                    .child(setting_pill(
                        &format!("{id_prefix}-pick"),
                        tr("浏览…", "Browse…"),
                        false,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(f) = rfd::FileDialog::new()
                                .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                                .pick_file()
                            {
                                let s = f.to_string_lossy().into_owned();
                                this.update_preferences(
                                    |p| {
                                        if is_light {
                                            p.light_bg_image = s;
                                        } else {
                                            p.dark_bg_image = s;
                                        }
                                    },
                                    cx,
                                );
                            }
                        }),
                    ))
                    .child(setting_pill(
                        &format!("{id_prefix}-clear"),
                        tr("清除", "Clear"),
                        false,
                        cx.listener(move |this, _, _, cx| {
                            this.update_preferences(
                                |p| {
                                    if is_light {
                                        p.light_bg_image.clear();
                                    } else {
                                        p.dark_bg_image.clear();
                                    }
                                },
                                cx,
                            );
                        }),
                    )),
            ))
            .child(setting_row(
                tr("不透明度", "Opacity"),
                div().flex().items_center().gap(px(6.0)).children(
                    [5_u8, 15, 25, 40, 60].into_iter().map(|val| {
                        setting_pill(
                            &format!("{id_prefix}-op-{val}"),
                            &format!("{val}%"),
                            opacity == val,
                            cx.listener(move |this, _, _, cx| {
                                this.update_preferences(
                                    |p| {
                                        if is_light {
                                            p.light_bg_opacity = val;
                                        } else {
                                            p.dark_bg_opacity = val;
                                        }
                                    },
                                    cx,
                                );
                            }),
                        )
                    }),
                ),
            )),
    )
}

fn shortcut_group(title: &'static str, items: &[(&'static str, &'static str)]) -> impl IntoElement {
    section_block(
        title,
        div().flex().flex_col().gap(px(6.0)).children(items.iter().map(|&(k, desc)| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .child(div().text_color(theme::text_primary()).child(desc))
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_size(px(11.0))
                        .text_color(theme::text_secondary())
                        .child(k),
                )
        })),
    )
}

fn labeled_input(
    label: &'static str,
    input: &gpui::Entity<crate::ui::text_input::TextInput>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme::text_secondary())
                .child(label),
        )
        .child(input.clone())
}

fn toggle_pills(
    id_prefix: &'static str,
    enabled: bool,
    on_enable: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    on_disable: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .flex()
        .gap(px(6.0))
        .child(setting_pill(
            &format!("{id_prefix}-on"),
            tr("开启", "On"),
            enabled,
            on_enable,
        ))
        .child(setting_pill(
            &format!("{id_prefix}-off"),
            tr("关闭", "Off"),
            !enabled,
            on_disable,
        ))
}

fn action_btn(
    id: &'static str,
    label: &'static str,
    primary: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .px(px(12.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(if primary {
            theme::accent_mint()
        } else {
            theme::bg_base()
        })
        .when(!primary, |el| {
            el.border_1().border_color(theme::border_subtle())
        })
        .hover(|s| {
            if primary {
                s.opacity(0.92)
            } else {
                s.bg(theme::bg_hover())
            }
        })
        .cursor_pointer()
        .font_weight(if primary {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        })
        .text_color(if primary {
            theme::bg_base()
        } else {
            theme::text_primary()
        })
        .child(label)
        .on_mouse_down(MouseButton::Left, on_click)
}
