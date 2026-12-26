use crate::bridge::AppBridge;
use crate::files_view::{render_files_panel, render_remote_editor_modal, FilesView};
use crate::i18n::{is_en, tr};
use crate::icons::{icon, os_icon_badge, Icon, OsKind};
use crate::monitor_view::{render_compact_monitor_panel, render_monitor_panel, MonitorView};
use crate::rdp::RdpPaneView;
use crate::terminal::{OpenCredentials, SessionStatus, TerminalPaneEvent, TerminalPaneView};
use crate::theme;
use crate::tooltip::tip;
use crate::ui::right_rail::{
    parse_history, parse_ports, parse_processes, parse_services, parse_tmux_sessions,
    render_history_panel, render_ports_panel, render_processes_panel, render_right_activity_bar,
    render_services_panel, render_snippets_panel, render_tmux_panel, RemoteToolsState,
};
use crate::ui::settings_view::render_settings_page;
use crate::ui::status_bar::render_status_bar;
use crate::ui::text_input::TextInput;
use crate::ui::titlebar::{render_left_rail, render_top_bar};
use crate::ui::update_dialog::render_update_dialog;
use crate::ui::widgets::{
    ctx_menu_item, form_field, form_field_err, input_caret, modal_backdrop_sized,
    render_vertical_scrollbar, setting_pill, setting_row,
};
use crate::vnc::VncPaneView;
use crate::winscp_view::render_winscp_dual_pane;
use allterm_core::local_shells::{detect_local_shells, resolve_shell_by_id, LocalShellSpec};
use allterm_core::store::{connection_chain, encrypt, Preferences, Profile, Protocol};
use allterm_core::telemetry::current_process_memory_mb;
use allterm_core::tunnels;
use allterm_core::updater::{
    apply_binary_update, download_and_verify, fetch_candidate_releases, launch_installer,
    resolve_components,
    CheckResult, GhRelease, SelectableComponent, UpdateChannel, UpdaterConfig, CURRENT_VERSION,
};
use allterm_core::webdav::{run_auto_upload_loop, SyncTrigger};
use serde_json::Value;
use gpui::{
    div, prelude::*, px, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Window,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveSection {
    Workspace,
    Files,
    Monitor,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Terminal,
    Sftp,
    Highlight,
    Keybindings,
    Sync,
    App,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxTab {
    Files,
    Monitor,
    History,
    Snippets,
    Processes,
    Ports,
    Tmux,
    Services,
    Tunnels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarSort {
    Custom,
    NameAsc,
    NameDesc,
    Protocol,
}

impl SidebarSort {
    pub fn next(self) -> Self {
        match self {
            Self::Custom => Self::NameAsc,
            Self::NameAsc => Self::NameDesc,
            Self::NameDesc => Self::Protocol,
            Self::Protocol => Self::Custom,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Custom => tr("自定义顺序", "Custom Order"),
            Self::NameAsc => tr("名称 A-Z", "Name A-Z"),
            Self::NameDesc => tr("名称 Z-A", "Name Z-A"),
            Self::Protocol => tr("按协议", "By Protocol"),
        }
    }
}

pub struct ConfirmPrompt {
    pub title: String,
    pub message: String,
    pub reply: Option<tokio::sync::oneshot::Sender<bool>>,
}

#[derive(Clone)]
pub struct DraggedProfile {
    pub id: String,
    pub name: String,
}

#[derive(Clone)]
pub struct DraggedTab {
    pub tab_id: String,
    pub label: String,
}

pub(crate) struct DragGhost {
    pub(crate) label: String,
}

impl Render for DragGhost {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveInputField {
    None,
    SidebarFilter,
    PaletteQuery,
    AuthPassword,
    ConnName,
    ConnHost,
    ConnPort,
    ConnUser,
    ConnPassword,
    ConnGroup,
    ConnKeyPath,
    WebdavUrl,
    WebdavUser,
    WebdavPass,
    WebdavE2eePass,
    TunnelListenPort,
    TunnelTargetHost,
    TunnelTargetPort,
    UpdaterMirror,
    RenameTab,
    NewGroupName,
}

#[derive(Clone)]
pub enum PaneItem {
    Terminal(Entity<TerminalPaneView>),
    Rdp(Entity<RdpPaneView>),
    Vnc(Entity<VncPaneView>),
}

impl PaneItem {
    pub fn session_id(&self, cx: &gpui::App) -> String {
        match self {
            Self::Terminal(e) => e.read(cx).session_id.clone(),
            Self::Rdp(e) => e.read(cx).session_id.clone(),
            Self::Vnc(e) => e.read(cx).session_id.clone(),
        }
    }

    pub fn name(&self, cx: &gpui::App) -> String {
        match self {
            Self::Terminal(e) => e.read(cx).name.clone(),
            Self::Rdp(e) => e.read(cx).profile.name.clone(),
            Self::Vnc(e) => e.read(cx).profile.name.clone(),
        }
    }

    pub fn status(&self, cx: &gpui::App) -> SessionStatus {
        match self {
            Self::Terminal(e) => e.read(cx).status,
            Self::Rdp(e) => e.read(cx).status,
            Self::Vnc(e) => e.read(cx).status,
        }
    }

    pub fn protocol(&self, cx: &gpui::App) -> Protocol {
        match self {
            Self::Terminal(e) => e.read(cx).protocol,
            Self::Rdp(_) => Protocol::Rdp,
            Self::Vnc(_) => Protocol::Vnc,
        }
    }

    pub fn profile_id(&self, cx: &gpui::App) -> Option<String> {
        match self {
            Self::Terminal(e) => e.read(cx).profile_id.clone(),
            Self::Rdp(e) => Some(e.read(cx).profile.id.clone()),
            Self::Vnc(e) => Some(e.read(cx).profile.id.clone()),
        }
    }

    pub fn close_session(&self, cx: &mut gpui::App) {
        match self {
            Self::Terminal(e) => e.read(cx).close_session(),
            Self::Rdp(e) => e.update(cx, |v, _| v.close_session()),
            Self::Vnc(e) => e.update(cx, |v, _| v.close_session()),
        }
    }

    pub fn grid_size(&self, cx: &gpui::App) -> Option<(u16, u16)> {
        match self {
            Self::Terminal(e) => Some(e.read(cx).grid_size()),
            _ => None,
        }
    }

    pub fn error_message(&self, cx: &gpui::App) -> Option<String> {
        match self {
            Self::Terminal(e) => e.read(cx).error_message.clone(),
            _ => None,
        }
    }

    pub fn latency_ms(&self, cx: &gpui::App) -> Option<u64> {
        match self {
            Self::Terminal(e) => e.read(cx).latency_ms,
            _ => None,
        }
    }

    pub fn set_name(&self, name: String, cx: &mut gpui::App) {
        if let Self::Terminal(e) = self {
            e.update(cx, |v, vcx| {
                v.name = name;
                vcx.notify();
            });
        }
    }

    pub fn focus_pane(&self, window: &mut Window, cx: &mut gpui::App) {
        if let Self::Terminal(e) = self {
            let fh = e.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
        }
    }

    pub fn is_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        match self {
            Self::Terminal(e) => e.read(cx).focus_handle.is_focused(window),
            _ => false,
        }
    }

    pub fn sync_rdp_visibility(&self, visible: bool, cx: &gpui::App) {
        if let Self::Rdp(e) = self {
            e.read(cx).sync_visibility(visible);
        }
    }
}

pub struct TabGroup {
    pub id: String,
    pub panes: Vec<PaneItem>,
}

pub struct AuthPrompt {
    pub profile: Profile,
    pub split: bool,
    pub password: String,
    pub remember: bool,
}

pub struct ConnectionForm {
    pub id: Option<String>,
    pub protocol: Protocol,
    pub name: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub has_saved_password: bool,
    pub clear_saved_password: bool,
    pub group: String,
    pub auto_connect: bool,
    pub os_icon: String,
    pub ssh_agent: bool,
    pub keyboard_interactive: bool,
    pub key_path: String,
    pub ca_path: String,
    pub jump_id: String,
    pub serial: Option<allterm_core::serial::Settings>,
    pub show_advanced: bool,
    pub field_errors: HashMap<&'static str, String>,
    pub error: Option<String>,
}

impl ConnectionForm {
    fn new_ssh() -> Self {
        Self {
            id: None,
            protocol: Protocol::Ssh,
            name: String::new(),
            host: String::new(),
            port: "22".into(),
            username: "root".into(),
            password: String::new(),
            has_saved_password: false,
            clear_saved_password: false,
            group: "默认分组".into(),
            auto_connect: false,
            os_icon: String::new(),
            ssh_agent: false,
            keyboard_interactive: false,
            key_path: String::new(),
            ca_path: String::new(),
            jump_id: String::new(),
            serial: None,
            show_advanced: false,
            field_errors: HashMap::new(),
            error: None,
        }
    }

    fn from_profile(p: &Profile, has_saved_password: bool) -> Self {
        Self {
            id: Some(p.id.clone()),
            protocol: p.protocol,
            name: p.name.clone(),
            host: p.host.clone(),
            port: p.port.to_string(),
            username: p.username.clone(),
            password: String::new(),
            has_saved_password,
            clear_saved_password: false,
            group: p.group.clone(),
            auto_connect: p.auto_connect,
            os_icon: p.os_icon.clone(),
            ssh_agent: p.ssh_agent,
            keyboard_interactive: p.keyboard_interactive,
            key_path: p.key_path.clone(),
            ca_path: p.ca_path.clone(),
            jump_id: p.jump_id.clone(),
            serial: p.serial.clone(),
            show_advanced: !p.jump_id.is_empty() || !p.ca_path.is_empty(),
            field_errors: HashMap::new(),
            error: None,
        }
    }
}

pub struct AllTermApp {
    pub bridge: Arc<AppBridge>,
    pub focus_handle: FocusHandle,
    pub section: ActiveSection,
    pub profiles: Vec<Profile>,
    pub groups: Vec<String>,
    pub local_shells: Vec<LocalShellSpec>,
    pub local_group_collapsed: bool,
    pub sidebar_sort: SidebarSort,
    pub pane_menu_open: Option<(String, String)>,
    pub pane_zoomed: bool,
    pub rename_tab_modal: Option<(String, String)>,
    pub session_log_modal: Option<(String, String)>,
    pub confirm_prompt: Option<ConfirmPrompt>,
    pub split_picker_open: bool,
    pub sidebar_host_focused: bool,
    pub palette_selected_idx: usize,
    pub remote_tools: RemoteToolsState,
    pub sidebar_scroll: gpui::ScrollHandle,
    pub settings_scroll: gpui::ScrollHandle,
    pub tabs: Vec<TabGroup>,
    pub active_tab: Option<String>,
    pub focused_pane: Option<String>,
    pub pending_focus_pane: Option<String>,
    pub monitor_view: Entity<MonitorView>,
    pub files_view: Entity<FilesView>,
    pub aux_open: bool,
    pub aux_tab: AuxTab,
    pub pinned_files_session: Option<(String, String)>,
    pub pinned_monitor_target: Option<(String, String, String)>,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub palette_open: bool,
    pub palette_query: String,
    pub sidebar_query: String,
    pub selected_profile_id: Option<String>,
    pub clipboard_profile: Option<(Profile, bool)>,
    pub collapsed_groups: HashSet<String>,
    pub recent_profile_ids: Vec<String>,
    pub sidebar_width: f32,
    pub sidebar_collapsed: bool,
    pub resizing_sidebar: bool,
    pub context_menu: Option<(String, Point<Pixels>)>,
    pub auth_prompt: Option<AuthPrompt>,
    pub conn_form: Option<ConnectionForm>,
    pub active_input: ActiveInputField,
    pub input_select_all: bool,
    pub new_group_open: bool,
    pub new_group_name: String,
    pub global_error: Option<String>,
    pub toast_message: Option<String>,
    pub webdav_url: String,
    pub webdav_user: String,
    pub webdav_pass: String,
    pub webdav_e2ee_pass: String,
    pub webdav_auto_upload: bool,
    pub webdav_include_secrets: bool,
    pub webdav_conflict_policy: String,
    pub webdav_status: Option<String>,
    pub webdav_url_input: Entity<TextInput>,
    pub webdav_user_input: Entity<TextInput>,
    pub webdav_pass_input: Entity<TextInput>,
    pub webdav_e2ee_input: Entity<TextInput>,
    pub sync_provider: allterm_core::store::SyncProvider,
    pub s3_path_style: bool,
    pub s3_endpoint_input: Entity<TextInput>,
    pub s3_region_input: Entity<TextInput>,
    pub s3_bucket_input: Entity<TextInput>,
    pub s3_key_input: Entity<TextInput>,
    pub s3_ak_input: Entity<TextInput>,
    pub s3_sk_input: Entity<TextInput>,
    pub gh_token_input: Entity<TextInput>,
    pub gh_gist_id_input: Entity<TextInput>,
    pub gh_repo_input: Entity<TextInput>,
    pub gh_branch_input: Entity<TextInput>,
    pub gh_path_input: Entity<TextInput>,
    pub gh_api_base_input: Entity<TextInput>,
    pub sync_tx: tokio::sync::mpsc::Sender<SyncTrigger>,
    pub updater_cfg: UpdaterConfig,
    pub updater_mirror_input: String,
    pub updater_mirror_input_box: Entity<TextInput>,
    pub update_releases: Vec<GhRelease>,
    pub update_selected_idx: usize,
    pub update_components: Vec<SelectableComponent>,
    pub update_dialog_open: bool,
    pub update_checking: bool,
    pub update_downloading: bool,
    pub update_progress: (u64, u64),
    pub update_status: Option<String>,
    pub cached_ram_mb: Option<u64>,
    pub tunnels_session: Option<String>,
    pub tunnel_rules: Vec<Value>,
    pub tunnel_listen_port: String,
    pub tunnel_target_host: String,
    pub tunnel_target_port: String,
    pub tunnel_remote: bool,
    pub tunnel_error: Option<String>,
}

impl AllTermApp {
    pub fn new(bridge: Arc<AppBridge>, cx: &mut Context<Self>) -> Self {
        let cfg = bridge.core.store.read();
        let profiles = cfg.profiles;
        let groups = cfg.groups;
        let dav_cfg = cfg.webdav;
        let sync_cfg = cfg.sync;
        let prefs = cfg.preferences;
        theme::apply_preferences(&prefs);
        bridge
            .core
            .transfers
            .set_conflict_policy(&prefs.sftp_conflict_policy);
        bridge
            .core
            .transfers
            .set_concurrency(prefs.transfer_concurrency as usize);
        let monitor_view = cx.new(|_| MonitorView::new(bridge.clone()));
        let files_view = cx.new(|cx| FilesView::new(bridge.clone(), cx));
        cx.subscribe(&files_view, |this, _, ev: &crate::files_view::FilesViewEvent, cx| {
            match ev {
                crate::files_view::FilesViewEvent::SendPathToTerminal(path) => {
                    let payload = if path.contains(' ') {
                        format!("'{}'", path.replace('\'', "'\\''"))
                    } else {
                        path.clone()
                    };
                    let term_ent = this.active_tab.as_ref().and_then(|aid| {
                        let tab = this.tabs.iter().find(|t| &t.id == aid)?;
                        let target_sid = this.focused_pane.as_deref();
                        let pane = target_sid
                            .and_then(|sid| tab.panes.iter().find(|p| p.session_id(cx) == sid))
                            .or_else(|| tab.panes.first())?;
                        match pane {
                            PaneItem::Terminal(ent) => Some(ent.clone()),
                            _ => None,
                        }
                    });
                    if let Some(pane) = term_ent {
                        pane.read(cx).write_input(&payload);
                        this.show_toast(tr("已发送路径到终端", "Path sent to terminal"), cx);
                    }
                }
            }
        })
        .detach();
        let mut local_shells = detect_local_shells();
        if local_shells.is_empty() {
            local_shells.push(resolve_shell_by_id(&prefs.shell));
        }
        let updater_cfg = UpdaterConfig::load(&bridge.core.paths.updater_file());
        let updater_mirror_input = updater_cfg.mirror_prefix.clone().unwrap_or_default();

        let dav_url_init = dav_cfg.as_ref().map(|d| d.url.clone()).unwrap_or_default();
        let dav_user_init = dav_cfg.as_ref().map(|d| d.username.clone()).unwrap_or_default();
        let webdav_url_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("https://dav.example.com/dav/")
                .with_text(dav_url_init.clone())
        });
        let webdav_user_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("用户名", "Username"))
                .with_text(dav_user_init.clone())
        });
        let webdav_pass_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("留空保留已保存密码", "Leave empty to keep saved"))
                .with_masked(true)
        });
        let webdav_e2ee_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("端到端加密口令 (AES-256-GCM)", "E2EE Passphrase"))
                .with_masked(true)
        });
        let s3_cfg = sync_cfg.s3.clone();
        let gh_cfg = sync_cfg.github.clone();
        let s3_endpoint_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("https://<account>.r2.cloudflarestorage.com")
                .with_text(s3_cfg.endpoint)
        });
        let s3_region_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("auto / us-east-1 / cn-hangzhou")
                .with_text(s3_cfg.region)
        });
        let s3_bucket_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("my-allterm-bucket")
                .with_text(s3_cfg.bucket)
        });
        let s3_key_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("AllTerm/allterm-config.json")
                .with_text(s3_cfg.object_key)
        });
        let s3_ak_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Access Key ID")
                .with_text(s3_cfg.access_key_id)
        });
        let s3_sk_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("留空保留已保存 Secret Key", "Leave empty to keep saved"))
                .with_masked(true)
        });
        let gh_token_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("Personal Access Token (留空保留)", "PAT (leave empty to keep saved)"))
                .with_masked(true)
        });
        let gh_gist_id_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder(tr("留空将在首次上传时自动创建私有 Gist", "Empty = auto-create private Gist"))
                .with_text(gh_cfg.gist_id)
        });
        let gh_repo_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("owner/allterm-sync")
                .with_text(gh_cfg.repo)
        });
        let gh_branch_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("main")
                .with_text(gh_cfg.branch)
        });
        let gh_path_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("allterm-config.json")
                .with_text(gh_cfg.file_path)
        });
        let gh_api_base_input = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("https://api.github.com")
                .with_text(gh_cfg.api_base)
        });
        let mirror_init = updater_mirror_input.clone();
        let updater_mirror_input_box = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("https://ghproxy.net/")
                .with_text(mirror_init)
        });

        // Register unified GPUI confirmation handler (replaces native Windows MessageDialog)
        let (confirm_tx, mut confirm_rx) = tokio::sync::mpsc::unbounded_channel::<(
            String,
            String,
            tokio::sync::oneshot::Sender<bool>,
        )>();
        allterm_core::set_confirm_handler(Arc::new(move |title, message| {
            let tx = confirm_tx.clone();
            Box::pin(async move {
                let (rtx, rrx) = tokio::sync::oneshot::channel();
                if tx.send((title, message, rtx)).is_err() {
                    return false;
                }
                rrx.await.unwrap_or(false)
            })
        }));
        cx.spawn(async move |this, cx| {
            while let Some((title, message, reply)) = confirm_rx.recv().await {
                if this
                    .update(cx, |app, cx| {
                        app.confirm_prompt = Some(ConfirmPrompt {
                            title,
                            message,
                            reply: Some(reply),
                        });
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Trailing-edge debounced multi-protocol Cloud Sync auto-upload scheduler
        let (sync_tx, sync_rx) = tokio::sync::mpsc::channel::<SyncTrigger>(16);
        let debounce_secs = dav_cfg
            .as_ref()
            .map(|d| d.debounce_secs)
            .unwrap_or(sync_cfg.debounce_secs);
        let interval_mins = dav_cfg
            .as_ref()
            .map(|d| d.interval_mins)
            .unwrap_or(sync_cfg.interval_mins);
        let sync_bridge = bridge.clone();
        bridge.spawn_tokio(async move {
            run_auto_upload_loop(sync_rx, debounce_secs, interval_mins, move || {
                let b = sync_bridge.clone();
                async move {
                    let _ = b
                        .core
                        .sync
                        .auto_upload(
                            &b.core.dav,
                            b.core.store.clone(),
                            Some(&b.core.paths.conflicts_dir),
                            None,
                        )
                        .await;
                }
            })
            .await;
        });

        // Startup GitHub Release update check (ETag conditional request, 07-github-selective-update.md)
        if updater_cfg.auto_check {
            let upd_cfg = updater_cfg.clone();
            let upd_bridge = bridge.clone();
            let (tx, rx) = tokio::sync::oneshot::channel();
            bridge.spawn_tokio(async move {
                let res = fetch_candidate_releases(CURRENT_VERSION, &upd_cfg).await;
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(CheckResult::Available { releases, new_etag })) = rx.await {
                    let _ = this.update(cx, |app, cx| {
                        if let Some(etag) = new_etag {
                            app.updater_cfg.last_etag = Some(etag);
                            let _ = app
                                .updater_cfg
                                .save(&upd_bridge.core.paths.updater_file());
                        }
                        if let Some(first) = releases.first() {
                            app.update_components = resolve_components(first, None);
                        }
                        app.update_releases = releases;
                        app.update_selected_idx = 0;
                        cx.notify();
                    });
                }
            })
            .detach();
        }

        // Lightweight 10s auto-poll ticker (collects when full Monitor view OR right-side compact Monitor panel is open).
        let (tick_tx, mut tick_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let rt_poll = bridge.rt.clone();
        rt_poll.spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                interval.tick().await;
                if tick_tx.send(()).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while tick_rx.recv().await.is_some() {
                let res = this.update(cx, |app, cx| {
                    let ram = current_process_memory_mb();
                    if ram != app.cached_ram_mb {
                        app.cached_ram_mb = ram;
                        cx.notify();
                    }
                    let (auto_poll, collecting, selected) = {
                        let mv = app.monitor_view.read(cx);
                        (mv.auto_poll, !mv.collecting_ids.is_empty(), mv.selected_server_id.clone())
                    };
                    if !auto_poll || collecting {
                        return;
                    }
                    let target: Option<(String, String)> = if app.section == ActiveSection::Monitor {
                        selected.and_then(|pid| {
                            app.collect_active_ssh_sessions(cx)
                                .get(&pid)
                                .cloned()
                                .map(|sid| (pid, sid))
                        })
                    } else if app.aux_open && app.aux_tab == AuxTab::Monitor {
                        app.active_ssh_monitor_target(cx)
                            .map(|(pid, sid, _)| (pid, sid))
                    } else {
                        None
                    };
                    if let Some((pid, sid)) = target {
                        app.monitor_view.update(cx, |mv, mcx| {
                            mv.trigger_collect(pid, Some(sid), mcx);
                        });
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Auto-connect profiles flagged with `auto_connect` on startup
        let auto_profiles: Vec<Profile> = profiles
            .iter()
            .filter(|p| p.auto_connect)
            .cloned()
            .collect();
        if !auto_profiles.is_empty() {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |app, cx| {
                    for prof in auto_profiles {
                        app.connect_profile(prof, false, cx);
                    }
                });
            })
            .detach();
        }

        Self {
            bridge,
            focus_handle: cx.focus_handle(),
            section: ActiveSection::Workspace,
            profiles,
            groups,
            local_shells,
            local_group_collapsed: true,
            sidebar_sort: SidebarSort::Custom,
            pane_menu_open: None,
            pane_zoomed: false,
            rename_tab_modal: None,
            session_log_modal: None,
            confirm_prompt: None,
            split_picker_open: false,
            sidebar_host_focused: false,
            palette_selected_idx: 0,
            remote_tools: RemoteToolsState::default(),
            sidebar_scroll: gpui::ScrollHandle::new(),
            settings_scroll: gpui::ScrollHandle::new(),
            tabs: Vec::new(),
            active_tab: None,
            focused_pane: None,
            pending_focus_pane: None,
            monitor_view,
            files_view,
            aux_open: false,
            aux_tab: AuxTab::Files,
            pinned_files_session: None,
            pinned_monitor_target: None,
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            palette_open: false,
            palette_query: String::new(),
            sidebar_query: String::new(),
            selected_profile_id: None,
            clipboard_profile: None,
            collapsed_groups: HashSet::new(),
            recent_profile_ids: Vec::new(),
            sidebar_width: prefs.sidebar_width as f32,
            sidebar_collapsed: prefs.sidebar_collapsed,
            resizing_sidebar: false,
            context_menu: None,
            auth_prompt: None,
            conn_form: None,
            active_input: ActiveInputField::None,
            input_select_all: false,
            new_group_open: false,
            new_group_name: String::new(),
            global_error: None,
            toast_message: None,
            webdav_url: dav_cfg.as_ref().map(|d| d.url.clone()).unwrap_or_default(),
            webdav_user: dav_cfg.as_ref().map(|d| d.username.clone()).unwrap_or_default(),
            webdav_pass: String::new(),
            webdav_e2ee_pass: String::new(),
            webdav_auto_upload: if sync_cfg.provider == allterm_core::store::SyncProvider::Webdav {
                dav_cfg.as_ref().map(|d| d.auto_upload).unwrap_or(false)
            } else {
                sync_cfg.auto_upload
            },
            webdav_include_secrets: false,
            webdav_conflict_policy: if sync_cfg.provider == allterm_core::store::SyncProvider::Webdav {
                dav_cfg
                    .as_ref()
                    .map(|d| d.conflict_policy.clone())
                    .unwrap_or_else(|| "keep_both".into())
            } else {
                sync_cfg.conflict_policy
            },
            webdav_status: None,
            webdav_url_input,
            webdav_user_input,
            webdav_pass_input,
            webdav_e2ee_input,
            sync_provider: sync_cfg.provider,
            s3_path_style: sync_cfg.s3.path_style,
            s3_endpoint_input,
            s3_region_input,
            s3_bucket_input,
            s3_key_input,
            s3_ak_input,
            s3_sk_input,
            gh_token_input,
            gh_gist_id_input,
            gh_repo_input,
            gh_branch_input,
            gh_path_input,
            gh_api_base_input,
            sync_tx,
            updater_cfg,
            updater_mirror_input,
            updater_mirror_input_box,
            update_releases: Vec::new(),
            update_selected_idx: 0,
            update_components: Vec::new(),
            update_dialog_open: false,
            update_checking: false,
            update_downloading: false,
            update_progress: (0, 0),
            update_status: None,
            cached_ram_mb: current_process_memory_mb(),
            tunnels_session: None,
            tunnel_rules: Vec::new(),
            tunnel_listen_port: "0".into(),
            tunnel_target_host: "127.0.0.1".into(),
            tunnel_target_port: "80".into(),
            tunnel_remote: false,
            tunnel_error: None,
        }
    }

    pub fn launch_local_shell(&mut self, spec: LocalShellSpec, cx: &mut Context<Self>) {
        let creds = OpenCredentials {
            local_shell: Some(spec),
            ..Default::default()
        };
        self.launch_session(None, creds, false, cx);
    }

    pub fn reload_profiles(&mut self) {
        let cfg = self.bridge.core.store.read();
        self.profiles = cfg.profiles;
        self.groups = cfg.groups;
    }

    pub fn open_monitor_section(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.section = ActiveSection::Monitor;
        self.aux_open = false;
        let active_ssh = self.collect_active_ssh_sessions(cx);
        self.monitor_view.update(cx, |mv, mcx| {
            mv.collect_all_connected(&active_ssh, mcx);
        });
        cx.notify();
    }

    pub fn switch_files_to_profile(
        &mut self,
        prof_id: &str,
        prof_name: String,
        sid: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab_id) = self
            .tabs
            .iter()
            .find(|t| {
                t.panes
                    .iter()
                    .any(|p| p.profile_id(cx).as_deref() == Some(prof_id))
            })
            .map(|t| t.id.clone())
        {
            self.active_tab = Some(tab_id);
        }
        self.files_view.update(cx, |fv, fcx| {
            fv.sync_remote_host_key(prof_name);
            if fv.session_id.as_deref() != Some(sid.as_str()) {
                fv.history_back.clear();
                fv.history_forward.clear();
                fv.session_id = Some(sid.clone());
            }
            fv.inline_create = None;
            fv.inline_rename = None;
            fv.context_menu = None;
            fv.load_dir(sid, ".".into(), fcx);
        });
    }

    pub fn create_group(&mut self, cx: &mut Context<Self>) {
        let name = self.new_group_name.trim().to_string();
        match self.bridge.core.store.add_group(&name) {
            Ok(()) => {
                self.new_group_name.clear();
                self.new_group_open = false;
                self.active_input = ActiveInputField::None;
                self.input_select_all = false;
                self.reload_profiles();
                self.trigger_auto_sync();
                self.show_toast(format!("已创建分组：{name}"), cx);
            }
            Err(e) => {
                self.global_error = Some(e);
            }
        }
        cx.notify();
    }

    pub fn toggle_auto_connect(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let pid = profile_id.to_string();
        let mut now_enabled = false;
        let res = self.bridge.core.store.update(|c| {
            let p = c
                .profiles
                .iter_mut()
                .find(|p| p.id == pid)
                .ok_or_else(|| "连接不存在".to_string())?;
            p.auto_connect = !p.auto_connect;
            now_enabled = p.auto_connect;
            Ok(())
        });
        match res {
            Ok(()) => {
                self.reload_profiles();
                self.trigger_auto_sync();
                self.show_toast(
                    if now_enabled {
                        tr("已设为启动时自动连接", "Enabled auto-connect on startup")
                    } else {
                        tr("已取消启动自动连接", "Disabled auto-connect on startup")
                    },
                    cx,
                );
            }
            Err(e) => {
                self.global_error = Some(e);
                cx.notify();
            }
        }
    }

    pub fn apply_restored_preferences(&mut self, cx: &mut Context<Self>) {
        let restored_prefs = self.bridge.core.store.read().preferences;
        theme::apply_preferences(&restored_prefs);
        self.bridge
            .core
            .transfers
            .set_concurrency(restored_prefs.transfer_concurrency as usize);
        self.bridge
            .core
            .transfers
            .set_conflict_policy(&restored_prefs.sftp_conflict_policy);
        self.sidebar_width = restored_prefs.sidebar_width as f32;
        self.sidebar_collapsed = restored_prefs.sidebar_collapsed;
        self.files_view
            .update(cx, |fv, fcx| fv.sync_from_preferences(fcx));
    }

    pub fn trigger_auto_sync(&self) {
        if self.webdav_auto_upload
            && allterm_core::cloud_sync::CloudSync::is_configured(&self.bridge.core.store)
        {
            self.bridge
                .core
                .sync
                .mark_pending(&self.bridge.core.dav, &self.bridge.core.store);
            let _ = self.sync_tx.try_send(SyncTrigger::LocalChanged);
        }
    }

    pub fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.update_checking {
            return;
        }
        self.update_checking = true;
        if manual {
            self.update_status = Some(tr("正在检查 GitHub 更新...", "Checking GitHub releases...").into());
        }
        cx.notify();

        let mut cfg = self.updater_cfg.clone();
        if manual {
            cfg.last_etag = None;
        }
        let bridge = self.bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.bridge.spawn_tokio(async move {
            let res = fetch_candidate_releases(CURRENT_VERSION, &cfg).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |app, cx| {
                    app.update_checking = false;
                    match res {
                        Ok(CheckResult::Available { releases, new_etag }) => {
                            if let Some(etag) = new_etag {
                                app.updater_cfg.last_etag = Some(etag);
                                let _ = app.updater_cfg.save(&bridge.core.paths.updater_file());
                            }
                            if let Some(first) = releases.first() {
                                app.update_components = resolve_components(first, None);
                            }
                            app.update_releases = releases;
                            app.update_selected_idx = 0;
                            app.update_status = None;
                            if manual {
                                app.update_dialog_open = true;
                            }
                        }
                        Ok(CheckResult::UpToDate) | Ok(CheckResult::NotModified) => {
                            app.update_status = Some(
                                tr("当前已是最新版本", "You are already on the latest version")
                                    .into(),
                            );
                        }
                        Err(e) => {
                            app.update_status = Some(e);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn open_update_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(rel) = self.update_releases.get(self.update_selected_idx) {
            self.update_components = resolve_components(rel, None);
        }
        self.update_dialog_open = true;
        cx.notify();
    }

    pub fn select_update_release(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.update_releases.len() {
            self.update_selected_idx = idx;
            self.update_components = resolve_components(&self.update_releases[idx], None);
            cx.notify();
        }
    }

    pub fn toggle_update_component(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(c) = self.update_components.iter_mut().find(|c| c.id == id && !c.required) {
            c.checked = !c.checked;
            cx.notify();
        }
    }

    pub fn skip_current_update(&mut self, tag: &str, cx: &mut Context<Self>) {
        self.updater_cfg.skip_version(tag);
        let _ = self
            .updater_cfg
            .save(&self.bridge.core.paths.updater_file());
        self.update_releases.retain(|r| r.tag_name != tag);
        self.update_dialog_open = false;
        self.show_toast(format!("已跳过版本 {tag}"), cx);
        cx.notify();
    }

    pub fn start_update_download(&mut self, cx: &mut Context<Self>) {
        let selected: Vec<SelectableComponent> = self
            .update_components
            .iter()
            .filter(|c| c.checked)
            .cloned()
            .collect();
        if selected.is_empty() {
            self.update_status = Some(tr("未选择任何可下载的更新模块", "No component selected").into());
            cx.notify();
            return;
        }
        self.update_downloading = true;
        self.update_progress = (0, 0);
        self.update_status = Some(tr("开始下载更新包...", "Starting download...").into());
        cx.notify();

        let mirror = self.updater_cfg.mirror_prefix.clone();
        let staging = self.bridge.core.paths.updates_staging_dir();
        let backup = self.bridge.core.paths.updates_backup_dir();
        let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<(u64, u64)>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Result<String, String>>();

        self.bridge.spawn_tokio(async move {
            let res: Result<String, String> = async {
                let mut launched_installer = false;
                for comp in selected {
                    let fname = comp
                        .url
                        .rsplit('/')
                        .next()
                        .unwrap_or("allterm-update.bin");
                    let dest = staging.join(fname);
                    let ptx = prog_tx.clone();
                    download_and_verify(
                        &comp.url,
                        mirror.as_deref(),
                        &dest,
                        comp.sha256.as_deref(),
                        move |done, total| {
                            let _ = ptx.send((done, total));
                        },
                    )
                    .await?;
                    let lower = fname.to_ascii_lowercase();
                    if comp.id == "core" && lower.ends_with(".exe") {
                        if lower.contains("setup") || lower.contains("installer") {
                            launch_installer(&dest)?;
                            launched_installer = true;
                        } else {
                            apply_binary_update(&dest, &backup)?;
                        }
                    }
                }
                if launched_installer {
                    Ok(tr(
                        "安装程序已下载并自动启动，请按提示完成更新",
                        "Installer downloaded and launched. Follow the wizard to finish updating.",
                    )
                    .to_string())
                } else {
                    Ok(tr(
                        "更新包已下载并校验完成，重启 AllTerm 即可生效",
                        "Update verified. Restart AllTerm to apply.",
                    )
                    .to_string())
                }
            }
            .await;
            let _ = done_tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            while let Some((done, total)) = prog_rx.recv().await {
                if this
                    .update(cx, |app, cx| {
                        app.update_progress = (done, total);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            if let Ok(res) = done_rx.await {
                let _ = this.update(cx, |app, cx| {
                    app.update_downloading = false;
                    match res {
                        Ok(msg) => app.update_status = Some(msg),
                        Err(e) => app.update_status = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let text = msg.into();
        self.toast_message = Some(text.clone());
        cx.notify();
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.bridge.rt.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            let _ = tx.send(());
        });
        cx.spawn(async move |this, cx| {
            let _ = rx.await;
            let _ = this.update(cx, |app, cx| {
                if app.toast_message.as_deref() == Some(text.as_str()) {
                    app.toast_message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn update_preferences(
        &mut self,
        f: impl FnOnce(&mut Preferences),
        cx: &mut Context<Self>,
    ) {
        let mut next = self.bridge.core.store.read().preferences;
        f(&mut next);
        match next.validate() {
            Ok(valid) => {
                let valid_c = valid.clone();
                if let Err(e) = self.bridge.core.store.update(|c| {
                    c.preferences = valid_c;
                    Ok(())
                }) {
                    self.global_error = Some(e);
                } else {
                    theme::apply_preferences(&valid);
                    self.bridge
                        .core
                        .transfers
                        .set_concurrency(valid.transfer_concurrency as usize);
                    self.bridge
                        .core
                        .transfers
                        .set_conflict_policy(&valid.sftp_conflict_policy);
                    self.sidebar_width = valid.sidebar_width as f32;
                    self.sidebar_collapsed = valid.sidebar_collapsed;
                    self.files_view
                        .update(cx, |fv, fcx| fv.sync_from_preferences(fcx));
                }
            }
            Err(e) => {
                self.global_error = Some(e);
            }
        }
        cx.notify();
    }

    fn record_recent(&mut self, profile_id: &str) {
        self.recent_profile_ids.retain(|id| id != profile_id);
        self.recent_profile_ids.insert(0, profile_id.to_string());
        self.recent_profile_ids.truncate(6);
    }

    pub fn duplicate_profile(&mut self, profile: &Profile, cx: &mut Context<Self>) {
        let mut copy = profile.clone();
        copy.id = Uuid::new_v4().to_string();
        copy.name = format!("{} (副本)", profile.name);
        let name = copy.name.clone();
        match self.bridge.core.store.update(|c| {
            c.profiles.push(copy);
            Ok(())
        }) {
            Ok(()) => {
                self.reload_profiles();
                self.trigger_auto_sync();
                self.show_toast(format!("已复制连接：{name}"), cx);
            }
            Err(e) => {
                self.global_error = Some(e);
                cx.notify();
            }
        }
    }

    pub fn delete_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let name = self
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let pid = profile_id.to_string();
        match self.bridge.core.store.update(|c| {
            c.profiles.retain(|p| p.id != pid);
            c.secrets.remove(&pid);
            Ok(())
        }) {
            Ok(()) => {
                if self.selected_profile_id.as_deref() == Some(profile_id) {
                    self.selected_profile_id = None;
                }
                self.recent_profile_ids.retain(|id| id != profile_id);
                self.reload_profiles();
                self.trigger_auto_sync();
                self.show_toast(format!("已删除连接：{name}"), cx);
            }
            Err(e) => {
                self.global_error = Some(e);
                cx.notify();
            }
        }
    }

    pub fn active_ssh_monitor_target(&self, cx: &gpui::App) -> Option<(String, String, String)> {
        if let Some(pinned) = self.pinned_monitor_target.clone() {
            return Some(pinned);
        }
        let active_tab_ref = self
            .active_tab
            .as_ref()
            .and_then(|id| self.tabs.iter().find(|t| &t.id == id));
        let focused = active_tab_ref.and_then(|tab| {
            self.focused_pane
                .as_ref()
                .and_then(|fid| tab.panes.iter().find(|p| p.session_id(cx) == *fid))
                .or_else(|| tab.panes.first())
        });
        if let Some(pane) = focused {
            if pane.protocol(cx) == Protocol::Ssh && pane.status(cx) == SessionStatus::Connected {
                if let Some(pid) = pane.profile_id(cx) {
                    return Some((pid, pane.session_id(cx), pane.name(cx)));
                }
            }
        }
        for tab in &self.tabs {
            for pane in &tab.panes {
                if pane.protocol(cx) == Protocol::Ssh && pane.status(cx) == SessionStatus::Connected
                {
                    if let Some(pid) = pane.profile_id(cx) {
                        return Some((pid, pane.session_id(cx), pane.name(cx)));
                    }
                }
            }
        }
        None
    }

    pub fn prompt_reauth_for_pane(
        &mut self,
        session_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pid = self
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter())
            .find(|p| p.session_id(cx) == session_id)
            .and_then(|p| p.profile_id(cx));
        if let Some(prof) = pid.and_then(|id| self.profiles.iter().find(|p| p.id == id).cloned()) {
            self.auth_prompt = Some(AuthPrompt {
                profile: prof,
                split: false,
                password: String::new(),
                remember: true,
            });
            self.active_input = ActiveInputField::AuthPassword;
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub fn send_snippet_to_focused(&mut self, command: &str, cx: &mut Context<Self>) {
        let target = self.active_tab.as_ref().and_then(|aid| {
            let tab = self.tabs.iter().find(|t| &t.id == aid)?;
            self.focused_pane
                .as_ref()
                .and_then(|fid| tab.panes.iter().find(|p| p.session_id(cx) == *fid))
                .or_else(|| tab.panes.first())
                .cloned()
        });
        if let Some(PaneItem::Terminal(term_ent)) = target {
            let payload = format!("{command}\r");
            term_ent.read(cx).write_input(&payload);
            self.show_toast(tr("已发送命令到当前终端", "Snippet sent to terminal"), cx);
        } else {
            self.show_toast(tr("请先打开一个终端会话", "Open a terminal session first"), cx);
        }
    }

    pub fn copy_text_with_toast(
        &mut self,
        text: &str,
        ok_msg: &'static str,
        cx: &mut Context<Self>,
    ) {
        if !text.is_empty() && crate::clipboard::write_text(text) {
            self.show_toast(ok_msg, cx);
        }
    }

    pub fn refresh_remote_tool(&mut self, tab: AuxTab, cx: &mut Context<Self>) {
        let Some((_pid, sid, _)) = self.active_ssh_monitor_target(cx) else {
            self.remote_tools.loading = false;
            self.remote_tools.error = None;
            cx.notify();
            return;
        };
        let cmd = match tab {
            AuxTab::Tmux => {
                "if command -v tmux >/dev/null 2>&1; then tmux list-sessions -F '#{session_name}|#{session_windows}|#{session_attached}' 2>/dev/null || true; else echo __NO_TMUX__; fi".to_string()
            }
            AuxTab::Processes => {
                let sort_key = if self.remote_tools.proc_sort_mem {
                    "-pmem"
                } else {
                    "-pcpu"
                };
                format!(
                    "ps -u \"$(id -un)\" -o pid=,pcpu=,pmem=,comm=,args= --sort={sort_key} 2>/dev/null | head -n 40"
                )
            }
            AuxTab::Ports => "ss -tulpn 2>/dev/null || netstat -tulpn 2>/dev/null".to_string(),
            AuxTab::Services => {
                if self.remote_tools.service_system_scope {
                    "systemctl list-units --type=service --no-pager --no-legend 2>/dev/null | head -n 50".to_string()
                } else {
                    "systemctl --user list-units --type=service --no-pager --no-legend 2>/dev/null | head -n 50".to_string()
                }
            }
            AuxTab::History => {
                "tail -n 120 ~/.bash_history ~/.zsh_history 2>/dev/null | awk '!seen[$0]++'".to_string()
            }
            _ => return,
        };
        self.remote_tools.session_id = Some(sid.clone());
        self.remote_tools.loading = true;
        self.remote_tools.error = None;
        cx.notify();

        let bridge = self.bridge.clone();
        let bridge_task = bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
        bridge.spawn_tokio(async move {
            let res = match bridge_task.core.sessions.get(&sid) {
                Ok(entry) => entry.exec_ssh(&cmd, std::time::Duration::from_secs(6)).await,
                Err(e) => Err(e),
            };
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |app, cx| {
                    app.remote_tools.loading = false;
                    match res {
                        Ok(raw) => {
                            app.remote_tools.error = None;
                            match tab {
                                AuxTab::Tmux => {
                                    let (avail, rows) = parse_tmux_sessions(&raw);
                                    app.remote_tools.tmux_available = avail;
                                    app.remote_tools.tmux_sessions = rows;
                                }
                                AuxTab::Processes => {
                                    app.remote_tools.processes = parse_processes(&raw);
                                }
                                AuxTab::Ports => {
                                    app.remote_tools.ports = parse_ports(&raw);
                                }
                                AuxTab::Services => {
                                    app.remote_tools.services = parse_services(&raw);
                                }
                                AuxTab::History => {
                                    app.remote_tools.history = parse_history(&raw);
                                }
                                _ => {}
                            }
                        }
                        Err(e) => app.remote_tools.error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn run_remote_action(&mut self, command: &str, refresh_tab: AuxTab, cx: &mut Context<Self>) {
        let Some((_pid, sid, _)) = self.active_ssh_monitor_target(cx) else {
            return;
        };
        let cmd = command.to_string();
        let bridge = self.bridge.clone();
        let bridge_task = bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
        bridge.spawn_tokio(async move {
            let res = match bridge_task.core.sessions.get(&sid) {
                Ok(entry) => entry.exec_ssh(&cmd, std::time::Duration::from_secs(6)).await,
                Err(e) => Err(e),
            };
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |app, cx| {
                    match res {
                        Ok(_) => {
                            app.show_toast(tr("操作已执行", "Action executed"), cx);
                            app.refresh_remote_tool(refresh_tab, cx);
                        }
                        Err(e) => app.show_toast(format!("执行失败: {e}"), cx),
                    }
                });
            }
        })
        .detach();
    }

    pub fn close_tabs_left(&mut self, tid: &str, cx: &mut Context<Self>) {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == tid) {
            let ids: Vec<String> = self.tabs[..idx].iter().map(|t| t.id.clone()).collect();
            for id in ids {
                self.close_tab(&id, cx);
            }
        }
    }

    pub fn close_tabs_right(&mut self, tid: &str, cx: &mut Context<Self>) {
        if let Some(idx) = self.tabs.iter().position(|t| t.id == tid) {
            let ids: Vec<String> = self.tabs[idx + 1..].iter().map(|t| t.id.clone()).collect();
            for id in ids {
                self.close_tab(&id, cx);
            }
        }
    }

    pub fn close_other_tabs(&mut self, tid: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .tabs
            .iter()
            .filter(|t| t.id != tid)
            .map(|t| t.id.clone())
            .collect();
        for id in ids {
            self.close_tab(&id, cx);
        }
    }

    pub fn close_all_tabs(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.tabs.iter().map(|t| t.id.clone()).collect();
        for id in ids {
            self.close_tab(&id, cx);
        }
    }

    pub fn locate_profile_in_sidebar(&mut self, pid: &str, cx: &mut Context<Self>) {
        if let Some(group) = self
            .profiles
            .iter()
            .find(|p| p.id == pid)
            .map(|p| p.group.clone())
        {
            self.sidebar_collapsed = false;
            self.collapsed_groups.remove(&group);
            self.selected_profile_id = Some(pid.to_string());
            cx.notify();
        }
    }

    pub fn apply_rename_tab(&mut self, cx: &mut Context<Self>) {
        if let Some((sid, new_name)) = self.rename_tab_modal.take() {
            let trimmed = new_name.trim().to_string();
            if !trimmed.is_empty() {
                for tab in &self.tabs {
                    for pane in &tab.panes {
                        if pane.session_id(cx) == sid {
                            pane.set_name(trimmed.clone(), cx);
                        }
                    }
                }
            }
        }
        self.active_input = ActiveInputField::None;
        cx.notify();
    }

    pub fn open_aux_panel(&mut self, tab: AuxTab, cx: &mut Context<Self>) {
        if self.aux_open && self.aux_tab == tab {
            self.aux_open = false;
        } else {
            self.aux_open = true;
            self.aux_tab = tab;
            match tab {
                AuxTab::Monitor => {
                    if let Some((pid, sid, _)) = self.active_ssh_monitor_target(cx) {
                        if self.bridge.core.monitor.latest(&pid).is_none() {
                            self.monitor_view.update(cx, |mv, mcx| {
                                mv.trigger_collect(pid, Some(sid), mcx);
                            });
                        }
                    }
                }
                AuxTab::Tmux
                | AuxTab::Processes
                | AuxTab::Ports
                | AuxTab::Services
                | AuxTab::History => {
                    self.refresh_remote_tool(tab, cx);
                }
                _ => {}
            }
        }
        cx.notify();
    }

    pub fn reconnect_pane(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let target = self
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter())
            .find(|p| p.session_id(cx) == session_id)
            .cloned();
        if let Some(PaneItem::Terminal(term_ent)) = target {
            let pid = term_ent.read(cx).profile_id.clone();
            let profile = pid.and_then(|id| self.profiles.iter().find(|p| p.id == id).cloned());
            term_ent.update(cx, |view, vcx| {
                view.start_session(profile, OpenCredentials::default(), vcx);
            });
            self.show_toast("正在重新连接…", cx);
        }
    }

    fn render_aux_switcher(&self, active_tab: AuxTab, cx: &mut Context<Self>) -> impl IntoElement {
        let (title_icon, title_text) = match active_tab {
            AuxTab::Files => (Icon::Folder, tr("远程文件 (SFTP)", "Remote Files")),
            AuxTab::Monitor => (Icon::Activity, tr("资源监控", "Server Monitor")),
            AuxTab::History => (Icon::History, tr("历史命令", "Command History")),
            AuxTab::Snippets => (Icon::Command, tr("快捷命令片段", "Command Snippets")),
            AuxTab::Processes => (Icon::Cpu, tr("进程管理", "Processes")),
            AuxTab::Ports => (Icon::PlugConnected, tr("网络端口", "Network Ports")),
            AuxTab::Tmux => (Icon::LayoutGrid, tr("Tmux 会话", "Tmux Sessions")),
            AuxTab::Services => (Icon::Adjustments, tr("系统服务", "Services")),
            AuxTab::Tunnels => (Icon::Network, tr("端口转发隧道", "Port Tunnels")),
        };
        div()
            .h(px(36.0))
            .px(px(10.0))
            .bg(theme::bg_surface())
            .border_b_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_primary())
                    .child(icon(title_icon, 14.0, theme::accent_mint()))
                    .child(title_text),
            )
            .child(
                div()
                    .id("aux-panel-close")
                    .w(px(24.0))
                    .h(px(24.0))
                    .rounded(px(6.0))
                    .hover(|s| s.bg(theme::bg_hover()))
                    .active(|s| s.bg(theme::bg_active()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .tooltip(tip(tr("收起右侧辅助区", "Close auxiliary panel")))
                    .child(icon(Icon::Close, 12.0, theme::text_muted()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.aux_open = false;
                            cx.notify();
                        }),
                    ),
            )
    }

    fn render_aux_body(
        &self,
        focused_session_pair: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let app_entity = cx.entity().clone();
        match self.aux_tab {
            AuxTab::Files => {
                let fv = self.files_view.clone();
                let effective_session = self
                    .pinned_files_session
                    .clone()
                    .or_else(|| focused_session_pair.clone());
                let is_pinned = self.pinned_files_session.is_some();
                let app_for_pin = app_entity.clone();
                let focused_for_pin = focused_session_pair;
                fv.update(cx, |f_view, f_cx| {
                    render_files_panel(
                        f_view,
                        effective_session,
                        is_pinned,
                        move |_, app_cx| {
                            app_for_pin.update(app_cx, |app, acx| {
                                if app.pinned_files_session.is_some() {
                                    app.pinned_files_session = None;
                                } else {
                                    app.pinned_files_session = focused_for_pin.clone();
                                }
                                acx.notify();
                            });
                        },
                        window,
                        f_cx,
                    )
                    .into_any_element()
                })
            }
            AuxTab::Monitor => {
                let mv = self.monitor_view.clone();
                let target = self.active_ssh_monitor_target(cx);
                let is_pinned = self.pinned_monitor_target.is_some();
                let app_for_pin = app_entity.clone();
                let target_for_pin = target.clone();
                let app_for_full = app_entity;
                mv.update(cx, |m_view, m_cx| {
                    render_compact_monitor_panel(
                        m_view,
                        target,
                        is_pinned,
                        move |_, app_cx| {
                            app_for_pin.update(app_cx, |app, acx| {
                                if app.pinned_monitor_target.is_some() {
                                    app.pinned_monitor_target = None;
                                } else {
                                    app.pinned_monitor_target = target_for_pin.clone();
                                }
                                acx.notify();
                            });
                        },
                        move |pid_opt, _, app_cx| {
                            app_for_full.update(app_cx, |app, acx| {
                                if let Some(pid) = pid_opt.clone() {
                                    app.monitor_view.update(acx, |mv, _| {
                                        mv.selected_server_id = Some(pid);
                                    });
                                }
                                app.open_monitor_section(acx);
                            });
                        },
                        window,
                        m_cx,
                    )
                    .into_any_element()
                })
            }
            AuxTab::Tunnels => {
                let target_ssh = self.active_ssh_monitor_target(cx);
                let rule_count = self.tunnel_rules.len();
                div()
                    .id("aux-tunnels-panel")
                    .flex_1()
                    .min_h_0()
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(theme::ui_font_sm_px()))
                            .text_color(theme::text_muted())
                            .child(if target_ssh.is_some() {
                                format!("当前活跃隧道规则：{rule_count} 条")
                            } else {
                                tr("请先连接一个 SSH 会话以管理端口转发。", "Connect an SSH session to manage port forwarding.").into()
                            }),
                    )
                    .when_some(target_ssh, |el, (_, sid, sname)| {
                        let sid_open = sid.clone();
                        el.child(
                            div()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(theme::ui_font_sm_px()))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child(format!("会话: {sname}")),
                                )
                                .child(
                                    div()
                                        .id("aux-open-tunnels-modal")
                                        .h(px(30.0))
                                        .px(px(10.0))
                                        .rounded(px(6.0))
                                        .bg(theme::accent_subtle())
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.0))
                                        .text_size(px(theme::ui_font_sm_px()))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::accent_mint())
                                        .child(icon(Icon::Network, 13.0, theme::accent_mint()))
                                        .child(tr("管理转发规则", "Manage Forwarding Rules"))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.open_tunnels(sid_open.clone(), cx);
                                            }),
                                        ),
                                ),
                        )
                    })
                    .into_any_element()
            }
            AuxTab::Snippets => render_snippets_panel(cx).into_any_element(),
            AuxTab::Tmux => {
                let has_ssh = self.active_ssh_monitor_target(cx).is_some();
                render_tmux_panel(self, has_ssh, cx).into_any_element()
            }
            AuxTab::Processes => {
                let has_ssh = self.active_ssh_monitor_target(cx).is_some();
                render_processes_panel(self, has_ssh, cx).into_any_element()
            }
            AuxTab::Ports => {
                let has_ssh = self.active_ssh_monitor_target(cx).is_some();
                render_ports_panel(self, has_ssh, cx).into_any_element()
            }
            AuxTab::Services => {
                let has_ssh = self.active_ssh_monitor_target(cx).is_some();
                render_services_panel(self, has_ssh, cx).into_any_element()
            }
            AuxTab::History => {
                let has_ssh = self.active_ssh_monitor_target(cx).is_some();
                render_history_panel(self, has_ssh, cx).into_any_element()
            }
        }
    }

    pub fn open_tunnels(&mut self, sid: String, cx: &mut Context<Self>) {
        self.tunnels_session = Some(sid.clone());
        self.tunnel_error = None;
        match tunnels::list(&self.bridge.core.sessions, &sid) {
            Ok(val) => {
                self.tunnel_rules = val.as_array().cloned().unwrap_or_default();
            }
            Err(e) => {
                self.tunnel_rules.clear();
                self.tunnel_error = Some(e);
            }
        }
        cx.notify();
    }

    fn collect_active_ssh_sessions(&self, cx: &gpui::App) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for tab in &self.tabs {
            for pane in &tab.panes {
                if pane.protocol(cx) == Protocol::Ssh && pane.status(cx) == SessionStatus::Connected
                {
                    if let Some(pid) = pane.profile_id(cx) {
                        map.insert(pid, pane.session_id(cx));
                    }
                }
            }
        }
        map
    }

    fn collect_profile_statuses(&self, cx: &gpui::App) -> HashMap<String, SessionStatus> {
        let rank = |s: SessionStatus| match s {
            SessionStatus::Connected => 3,
            SessionStatus::Connecting => 2,
            SessionStatus::Error => 1,
            SessionStatus::Closed => 0,
        };
        let mut map: HashMap<String, SessionStatus> = HashMap::new();
        for tab in &self.tabs {
            for pane in &tab.panes {
                if let Some(pid) = pane.profile_id(cx) {
                    let st = pane.status(cx);
                    match map.get(&pid) {
                        Some(&cur) if rank(cur) >= rank(st) => {}
                        _ => {
                            map.insert(pid, st);
                        }
                    }
                }
            }
        }
        map
    }

    pub fn launch_session(
        &mut self,
        profile: Option<Profile>,
        creds: OpenCredentials,
        split: bool,
        cx: &mut Context<Self>,
    ) {
        let scrollback = self.bridge.core.store.read().preferences.scrollback as usize;
        let sid = Uuid::new_v4().to_string();
        let bridge = self.bridge.clone();
        let sid_clone = sid.clone();

        let pane = match profile.as_ref().map(|p| p.protocol) {
            Some(Protocol::Rdp) => {
                let prof = profile.unwrap();
                PaneItem::Rdp(cx.new(move |cx| RdpPaneView::new(sid_clone, prof, cx)))
            }
            Some(Protocol::Vnc) => {
                let prof = profile.unwrap();
                PaneItem::Vnc(cx.new(move |cx| VncPaneView::new(sid_clone, prof, bridge, cx)))
            }
            _ => {
                let term_ent = cx.new(move |cx| {
                    TerminalPaneView::new(sid_clone, profile, scrollback, creds, bridge, cx)
                });
                cx.subscribe(&term_ent, |this, ent, ev: &TerminalPaneEvent, cx| {
                    match ev {
                        TerminalPaneEvent::Ready(sid) => {
                            let sid = sid.clone();
                            this.files_view.update(cx, |fv, fcx| {
                                fv.navigate_to(sid, ".".into(), false, fcx);
                                fv.refresh_jobs(fcx);
                            });
                        }
                        TerminalPaneEvent::OpenSftp(sid) => {
                            let sid = sid.clone();
                            this.section = ActiveSection::Files;
                            this.aux_open = false;
                            this.files_view.update(cx, |fv, fcx| {
                                fv.navigate_to(sid, ".".into(), false, fcx);
                                fv.refresh_jobs(fcx);
                            });
                            cx.notify();
                        }
                        TerminalPaneEvent::Reconnect(_sid) => {
                            let pid = ent.read(cx).profile_id.clone();
                            if let Some(pid) = pid {
                                if let Some(prof) =
                                    this.profiles.iter().find(|p| p.id == pid).cloned()
                                {
                                    this.connect_profile(prof, false, cx);
                                }
                            } else {
                                this.launch_session(None, OpenCredentials::default(), false, cx);
                            }
                        }
                        TerminalPaneEvent::Disconnect(sid) => {
                            let tab_id = this
                                .tabs
                                .iter()
                                .find(|t| t.panes.iter().any(|p| p.session_id(cx) == *sid))
                                .map(|t| t.id.clone());
                            if let Some(tid) = tab_id {
                                this.close_pane(&tid, sid, cx);
                            }
                        }
                    }
                })
                .detach();
                PaneItem::Terminal(term_ent)
            }
        };

        if split {
            if let Some(active_id) = &self.active_tab {
                if let Some(tab) = self.tabs.iter_mut().find(|t| &t.id == active_id) {
                    if tab.panes.len() < 3 {
                        tab.panes.push(pane);
                        self.focused_pane = Some(sid.clone());
                        if self.section == ActiveSection::Workspace {
                            self.pending_focus_pane = Some(sid);
                        }
                        self.active_input = ActiveInputField::None;
                        cx.notify();
                        return;
                    }
                }
            }
        }

        let tab_id = Uuid::new_v4().to_string();
        self.tabs.push(TabGroup {
            id: tab_id.clone(),
            panes: vec![pane],
        });
        self.active_tab = Some(tab_id);
        self.focused_pane = Some(sid.clone());
        if self.section == ActiveSection::Workspace {
            self.pending_focus_pane = Some(sid);
        }
        self.active_input = ActiveInputField::None;
        self.palette_open = false;
        cx.notify();
    }

    pub fn connect_profile(&mut self, profile: Profile, split: bool, cx: &mut Context<Self>) {
        self.record_recent(&profile.id);
        self.selected_profile_id = Some(profile.id.clone());
        self.context_menu = None;
        if matches!(
            profile.protocol,
            Protocol::Rdp | Protocol::Vnc | Protocol::Serial | Protocol::Telnet
        ) || profile.ssh_agent
            || profile.keyboard_interactive
        {
            self.launch_session(Some(profile), OpenCredentials::default(), split, cx);
            return;
        }

        let has_saved = self
            .bridge
            .core
            .store
            .read()
            .secrets
            .contains_key(&profile.id);
        if has_saved {
            self.launch_session(Some(profile), OpenCredentials::default(), split, cx);
            return;
        }

        self.auth_prompt = Some(AuthPrompt {
            profile,
            split,
            password: String::new(),
            remember: true,
        });
        self.active_input = ActiveInputField::AuthPassword;
        cx.notify();
    }

    pub fn close_pane(&mut self, tab_id: &str, session_id: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
            for pane in &tab.panes {
                if pane.session_id(cx) == session_id {
                    pane.close_session(cx);
                }
            }
            tab.panes.retain(|p| p.session_id(cx) != session_id);
        }
        self.tabs.retain(|t| !t.panes.is_empty());
        if !self
            .tabs
            .iter()
            .any(|t| Some(&t.id) == self.active_tab.as_ref())
        {
            self.active_tab = self.tabs.last().map(|t| t.id.clone());
        }
        cx.notify();
    }

    pub fn close_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) {
            for pane in &tab.panes {
                pane.close_session(cx);
            }
        }
        self.tabs.retain(|t| t.id != tab_id);
        if self.active_tab.as_deref() == Some(tab_id) {
            self.active_tab = self.tabs.last().map(|t| t.id.clone());
        }
        cx.notify();
    }

    pub fn reorder_tab(&mut self, dragged_id: &str, target_id: &str, cx: &mut Context<Self>) {
        if dragged_id == target_id {
            return;
        }
        let Some(from_idx) = self.tabs.iter().position(|t| t.id == dragged_id) else {
            return;
        };
        let Some(to_idx) = self.tabs.iter().position(|t| t.id == target_id) else {
            return;
        };
        let tab = self.tabs.remove(from_idx);
        let insert_idx = to_idx.min(self.tabs.len());
        self.tabs.insert(insert_idx, tab);
        cx.notify();
    }

    pub fn split_tab_into_active(
        &mut self,
        dragged_id: &str,
        target_tab_id: &str,
        cx: &mut Context<Self>,
    ) {
        if dragged_id == target_tab_id {
            return;
        }
        let Some(src_idx) = self.tabs.iter().position(|t| t.id == dragged_id) else {
            return;
        };
        let Some(dst_idx) = self.tabs.iter().position(|t| t.id == target_tab_id) else {
            return;
        };
        if self.tabs[src_idx].panes.len() + self.tabs[dst_idx].panes.len() > 3 {
            self.show_toast(tr("单个标签最多支持 3 个分屏窗格", "Max 3 split panes per tab"), cx);
            return;
        }
        let src_tab = self.tabs.remove(src_idx);
        let first_moved_sid = src_tab.panes.first().map(|p| p.session_id(cx));
        if let Some(dst_tab) = self.tabs.iter_mut().find(|t| t.id == target_tab_id) {
            dst_tab.panes.extend(src_tab.panes);
            self.active_tab = Some(dst_tab.id.clone());
            self.sidebar_host_focused = false;
            if let Some(sid) = first_moved_sid {
                self.focused_pane = Some(sid.clone());
                self.pending_focus_pane = Some(sid);
            }
        }
        cx.notify();
    }

    pub fn detach_pane_to_new_tab(
        &mut self,
        tab_id: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(src_idx) = self.tabs.iter().position(|t| t.id == tab_id) else {
            return;
        };
        if self.tabs[src_idx].panes.len() <= 1 {
            return;
        }
        let Some(pane_idx) = self.tabs[src_idx]
            .panes
            .iter()
            .position(|p| p.session_id(cx) == session_id)
        else {
            return;
        };
        let pane = self.tabs[src_idx].panes.remove(pane_idx);
        let sid = pane.session_id(cx);
        let new_tab_id = Uuid::new_v4().to_string();
        let insert_idx = (src_idx + 1).min(self.tabs.len());
        self.tabs.insert(
            insert_idx,
            TabGroup {
                id: new_tab_id.clone(),
                panes: vec![pane],
            },
        );
        self.active_tab = Some(new_tab_id);
        self.focused_pane = Some(sid.clone());
        self.pending_focus_pane = Some(sid);
        self.sidebar_host_focused = false;
        cx.notify();
    }

    fn save_connection_form(&mut self, connect_after: bool, cx: &mut Context<Self>) {
        let Some(form) = self.conn_form.as_mut() else {
            return;
        };
        form.field_errors.clear();
        form.error = None;
        if form.name.trim().is_empty() {
            form.field_errors.insert("name", "请输入连接名称".into());
        }
        if form.protocol != Protocol::Serial {
            if form.host.trim().is_empty() || form.host.chars().any(char::is_whitespace) {
                form.field_errors
                    .insert("host", "请输入有效的主机名或 IP（不能含空格）".into());
            }
            if form.protocol.password() && form.username.trim().is_empty() {
                form.field_errors.insert("username", "该协议需要填写用户名".into());
            }
        }
        let port: u16 = if form.protocol == Protocol::Serial {
            0
        } else {
            match form.port.trim().parse() {
                Ok(p) if p > 0 => p,
                _ => {
                    form.field_errors
                        .insert("port", "端口必须是 1–65535 之间的整数".into());
                    0
                }
            }
        };
        if !form.field_errors.is_empty() {
            cx.notify();
            return;
        }
        let profile = Profile {
            id: form
                .id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            name: form.name.clone(),
            host: form.host.clone(),
            port,
            username: if form.protocol.password() {
                form.username.clone()
            } else {
                String::new()
            },
            protocol: form.protocol,
            serial: form.serial.clone(),
            ca_path: if form.protocol.ftps_tls() {
                form.ca_path.clone()
            } else {
                String::new()
            },
            keyboard_interactive: form.protocol == Protocol::Ssh && form.keyboard_interactive,
            ssh_agent: form.protocol == Protocol::Ssh && form.ssh_agent,
            group: if form.group.trim().is_empty() {
                "默认分组".into()
            } else {
                form.group.trim().into()
            },
            key_path: if form.protocol == Protocol::Ssh
                && !form.ssh_agent
                && !form.keyboard_interactive
            {
                form.key_path.clone()
            } else {
                String::new()
            },
            jump_id: if form.protocol == Protocol::Ssh {
                form.jump_id.clone()
            } else {
                String::new()
            },
            auto_connect: form.auto_connect,
            os_icon: form.os_icon.clone(),
        };
        let validated = match profile.validate() {
            Ok(p) => p,
            Err(e) => {
                form.error = Some(e);
                cx.notify();
                return;
            }
        };
        let saved_name = validated.name.clone();
        let new_password = form.password.clone();
        let clear_secret = form.clear_saved_password;
        let can_save_password = validated.protocol.password()
            && !validated.ssh_agent
            && !validated.keyboard_interactive;
        let encrypted_secret = if can_save_password && !new_password.is_empty() {
            match encrypt(&new_password) {
                Ok(enc) => Some(enc),
                Err(e) => {
                    form.error = Some(format!("密码加密失败：{e}"));
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let res = self.bridge.core.store.update(|c| {
            connection_chain(&validated, &c.profiles)?;
            if let Some(ix) = c.profiles.iter().position(|p| p.id == validated.id) {
                c.profiles[ix] = validated.clone();
            } else {
                c.profiles.push(validated.clone());
            }
            if let Some(enc) = encrypted_secret {
                c.secrets.insert(validated.id.clone(), enc);
            } else if clear_secret {
                c.secrets.remove(&validated.id);
            }
            Ok(())
        });
        match res {
            Ok(()) => {
                self.conn_form = None;
                self.active_input = ActiveInputField::None;
                self.reload_profiles();
                self.trigger_auto_sync();
                self.show_toast(format!("已保存连接：{saved_name}"), cx);
                if connect_after {
                    self.connect_profile(validated, false, cx);
                }
            }
            Err(e) => {
                if let Some(f) = self.conn_form.as_mut() {
                    f.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    fn handle_global_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        if ks.modifiers.control && ks.modifiers.shift && !ks.modifiers.alt {
            match ks.key.to_ascii_lowercase().as_str() {
                "p" => {
                    self.palette_open = !self.palette_open;
                    self.context_menu = None;
                    self.active_input = if self.palette_open {
                        ActiveInputField::PaletteQuery
                    } else {
                        ActiveInputField::None
                    };
                    cx.notify();
                    return;
                }
                "b" => {
                    let next_collapsed = !self.sidebar_collapsed;
                    self.update_preferences(|p| p.sidebar_collapsed = next_collapsed, cx);
                    return;
                }
                "s" => {
                    self.section = if self.section == ActiveSection::Settings {
                        ActiveSection::Workspace
                    } else {
                        ActiveSection::Settings
                    };
                    self.context_menu = None;
                    cx.notify();
                    return;
                }
                "t" => {
                    self.launch_session(None, OpenCredentials::default(), false, cx);
                    return;
                }
                "1" | "!" => {
                    self.section = ActiveSection::Workspace;
                    cx.notify();
                    return;
                }
                "2" | "@" => {
                    self.open_monitor_section(cx);
                    return;
                }
                "3" | "#" => {
                    self.section = ActiveSection::Files;
                    self.aux_open = false;
                    if let Some((sid, _)) = self.active_tab.as_ref().and_then(|aid| {
                        let tab = self.tabs.iter().find(|t| &t.id == aid)?;
                        let p = tab.panes.first()?;
                        Some((p.session_id(cx), p.name(cx)))
                    }) {
                        self.files_view.update(cx, |fv, fcx| {
                            if fv.session_id.as_deref() != Some(sid.as_str()) {
                                fv.load_dir(sid, ".".into(), fcx);
                            }
                            fv.refresh_jobs(fcx);
                        });
                    }
                    cx.notify();
                    return;
                }
                "l" => {
                    let next_theme = if theme::is_light() { "dark" } else { "light" };
                    self.update_preferences(|p| p.ui_theme = next_theme.into(), cx);
                    return;
                }
                _ => {}
            }
        }
        if (ks.modifiers.alt && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("s"))
            || (ks.modifiers.control && ks.key == ",")
        {
            self.section = if self.section == ActiveSection::Settings {
                ActiveSection::Workspace
            } else {
                ActiveSection::Settings
            };
            self.context_menu = None;
            cx.notify();
            return;
        }
        // Selected sidebar SSH host Copy / Cut / Paste / Delete when no text input or modal is active
        if self.active_input == ActiveInputField::None
            && !self.palette_open
            && !self.new_group_open
            && self.conn_form.is_none()
            && self.auth_prompt.is_none()
            && self.tunnels_session.is_none()
            && self.section == ActiveSection::Workspace
        {
            if ks.modifiers.control && !ks.modifiers.shift && !ks.modifiers.alt {
                match ks.key.to_ascii_lowercase().as_str() {
                    "c" => {
                        if let Some(sel_id) = self.selected_profile_id.clone() {
                            if let Some(prof) =
                                self.profiles.iter().find(|p| p.id == sel_id).cloned()
                            {
                                let name = prof.name.clone();
                                self.clipboard_profile = Some((prof, false));
                                self.show_toast(
                                    Box::leak(format!("已复制连接：{name}").into_boxed_str()),
                                    cx,
                                );
                                return;
                            }
                        }
                    }
                    "x" => {
                        if let Some(sel_id) = self.selected_profile_id.clone() {
                            if let Some(prof) =
                                self.profiles.iter().find(|p| p.id == sel_id).cloned()
                            {
                                let name = prof.name.clone();
                                self.clipboard_profile = Some((prof, true));
                                self.show_toast(
                                    Box::leak(format!("已剪切连接：{name}").into_boxed_str()),
                                    cx,
                                );
                                return;
                            }
                        }
                    }
                    "v" => {
                        if let Some((src, is_cut)) = self.clipboard_profile.clone() {
                            let target_group = self
                                .selected_profile_id
                                .as_ref()
                                .and_then(|id| self.profiles.iter().find(|p| &p.id == id))
                                .map(|p| p.group.clone())
                                .unwrap_or_else(|| src.group.clone());
                            if is_cut {
                                let src_id = src.id.clone();
                                let _ = self.bridge.core.store.update(|c| {
                                    if let Some(p) =
                                        c.profiles.iter_mut().find(|p| p.id == src_id)
                                    {
                                        p.group = target_group;
                                    }
                                    Ok(())
                                });
                                self.clipboard_profile = None;
                                self.reload_profiles();
                                self.show_toast(tr("已移动连接", "Connection moved"), cx);
                            } else {
                                let mut copy = src;
                                copy.id = Uuid::new_v4().to_string();
                                copy.name = format!("{} (副本)", copy.name);
                                copy.group = target_group;
                                let _ = self.bridge.core.store.update(|c| {
                                    c.profiles.push(copy);
                                    Ok(())
                                });
                                self.reload_profiles();
                                self.show_toast(tr("已粘贴连接副本", "Connection pasted"), cx);
                            }
                            cx.notify();
                            return;
                        }
                    }
                    _ => {}
                }
            } else if ks.key == "delete" {
                if let Some(sel_id) = self.selected_profile_id.clone() {
                    self.delete_profile(&sel_id, cx);
                    return;
                }
            }
        }
        if ks.modifiers.control
            && !ks.modifiers.shift
            && !ks.modifiers.alt
            && ks.key.eq_ignore_ascii_case("w")
            && !self.palette_open
            && !self.settings_open
            && !self.update_dialog_open
            && !self.new_group_open
            && self.conn_form.is_none()
            && self.auth_prompt.is_none()
            && self.tunnels_session.is_none()
        {
            if let (Some(tab_id), Some(sid)) = (self.active_tab.clone(), self.focused_pane.clone()) {
                self.close_pane(&tab_id, &sid, cx);
                return;
            }
        }

        if ks.key == "escape" {
            if ks.modifiers.shift
                && !self.palette_open
                && self.conn_form.is_none()
                && self.auth_prompt.is_none()
                && self.confirm_prompt.is_none()
            {
                self.pane_zoomed = !self.pane_zoomed;
                cx.notify();
                return;
            }
            self.palette_open = false;
            self.split_picker_open = false;
            self.sidebar_host_focused = false;
            self.auth_prompt = None;
            self.conn_form = None;
            self.settings_open = false;
            self.update_dialog_open = false;
            self.new_group_open = false;
            self.tunnels_session = None;
            self.context_menu = None;
            self.pane_menu_open = None;
            self.rename_tab_modal = None;
            self.session_log_modal = None;
            if let Some(mut c) = self.confirm_prompt.take() {
                if let Some(tx) = c.reply.take() {
                    let _ = tx.send(false);
                }
            }
            self.active_input = ActiveInputField::None;
            self.input_select_all = false;
            cx.notify();
            return;
        }

        if self.palette_open && (ks.key == "up" || ks.key == "down") {
            let pq = self.palette_query.to_lowercase();
            let count = self
                .profiles
                .iter()
                .filter(|p| {
                    pq.is_empty()
                        || p.name.to_lowercase().contains(&pq)
                        || p.host.to_lowercase().contains(&pq)
                        || p.username.to_lowercase().contains(&pq)
                        || p.group.to_lowercase().contains(&pq)
                })
                .take(24)
                .count();
            if count > 0 {
                if ks.key == "down" {
                    self.palette_selected_idx = (self.palette_selected_idx + 1) % count;
                } else {
                    self.palette_selected_idx = (self.palette_selected_idx + count - 1) % count;
                }
                cx.notify();
            }
            return;
        }

        if ks.key == "tab" && self.conn_form.is_some() {
            let proto = self.conn_form.as_ref().map(|f| f.protocol).unwrap_or(Protocol::Ssh);
            let mut order = vec![
                ActiveInputField::ConnName,
                ActiveInputField::ConnHost,
                ActiveInputField::ConnPort,
            ];
            if proto.password() {
                order.push(ActiveInputField::ConnUser);
                if self
                    .conn_form
                    .as_ref()
                    .is_some_and(|f| !f.ssh_agent && !f.keyboard_interactive)
                {
                    order.push(ActiveInputField::ConnPassword);
                }
            }
            order.push(ActiveInputField::ConnGroup);
            if proto == Protocol::Ssh && self.conn_form.as_ref().is_some_and(|f| !f.ssh_agent) {
                order.push(ActiveInputField::ConnKeyPath);
            }
            if let Some(pos) = order.iter().position(|&f| f == self.active_input) {
                let next_idx = if ks.modifiers.shift {
                    (pos + order.len() - 1) % order.len()
                } else {
                    (pos + 1) % order.len()
                };
                self.active_input = order[next_idx];
            } else {
                self.active_input = order[0];
            }
            cx.notify();
            return;
        }

        if self.active_input == ActiveInputField::None {
            if ks.key == "enter" && self.focus_handle.is_focused(window) {
                if let Some(sel_id) = self.selected_profile_id.clone() {
                    if let Some(prof) = self.profiles.iter().find(|p| p.id == sel_id).cloned() {
                        self.connect_profile(prof, false, cx);
                        return;
                    }
                }
            }
            return;
        }

        if ks.key == "enter" {
            match self.active_input {
                ActiveInputField::AuthPassword => {
                    if let Some(prompt) = self.auth_prompt.take() {
                        let creds = OpenCredentials {
                            password: prompt.password.clone(),
                            passphrase: prompt.password,
                            remember: prompt.remember,
                            ..Default::default()
                        };
                        self.active_input = ActiveInputField::None;
                        self.launch_session(Some(prompt.profile), creds, prompt.split, cx);
                    }
                }
                ActiveInputField::ConnName
                | ActiveInputField::ConnHost
                | ActiveInputField::ConnPort
                | ActiveInputField::ConnUser
                | ActiveInputField::ConnPassword
                | ActiveInputField::ConnGroup
                | ActiveInputField::ConnKeyPath => {
                    self.save_connection_form(false, cx);
                }
                ActiveInputField::NewGroupName => {
                    self.create_group(cx);
                }
                ActiveInputField::RenameTab => {
                    self.apply_rename_tab(cx);
                }
                ActiveInputField::PaletteQuery => {
                    let pq = self.palette_query.to_lowercase();
                    let matches: Vec<Profile> = self
                        .profiles
                        .iter()
                        .filter(|p| {
                            pq.is_empty()
                                || p.name.to_lowercase().contains(&pq)
                                || p.host.to_lowercase().contains(&pq)
                                || p.username.to_lowercase().contains(&pq)
                                || p.group.to_lowercase().contains(&pq)
                        })
                        .take(24)
                        .cloned()
                        .collect();
                    let idx = self
                        .palette_selected_idx
                        .min(matches.len().saturating_sub(1));
                    if let Some(prof) = matches.get(idx).cloned() {
                        self.palette_open = false;
                        self.palette_selected_idx = 0;
                        self.active_input = ActiveInputField::None;
                        self.connect_profile(prof, false, cx);
                    }
                }
                _ => {}
            }
            return;
        }

        let is_secret = matches!(
            self.active_input,
            ActiveInputField::AuthPassword
                | ActiveInputField::ConnPassword
                | ActiveInputField::WebdavPass
                | ActiveInputField::WebdavE2eePass
        );

        let target: Option<&mut String> = match self.active_input {
            ActiveInputField::SidebarFilter => Some(&mut self.sidebar_query),
            ActiveInputField::PaletteQuery => Some(&mut self.palette_query),
            ActiveInputField::AuthPassword => self.auth_prompt.as_mut().map(|a| &mut a.password),
            ActiveInputField::ConnName => self.conn_form.as_mut().map(|f| &mut f.name),
            ActiveInputField::ConnHost => self.conn_form.as_mut().map(|f| &mut f.host),
            ActiveInputField::ConnPort => self.conn_form.as_mut().map(|f| &mut f.port),
            ActiveInputField::ConnUser => self.conn_form.as_mut().map(|f| &mut f.username),
            ActiveInputField::ConnPassword => self.conn_form.as_mut().map(|f| &mut f.password),
            ActiveInputField::ConnGroup => self.conn_form.as_mut().map(|f| &mut f.group),
            ActiveInputField::ConnKeyPath => self.conn_form.as_mut().map(|f| &mut f.key_path),
            ActiveInputField::WebdavUrl => Some(&mut self.webdav_url),
            ActiveInputField::WebdavUser => Some(&mut self.webdav_user),
            ActiveInputField::WebdavPass => Some(&mut self.webdav_pass),
            ActiveInputField::WebdavE2eePass => Some(&mut self.webdav_e2ee_pass),
            ActiveInputField::TunnelListenPort => Some(&mut self.tunnel_listen_port),
            ActiveInputField::TunnelTargetHost => Some(&mut self.tunnel_target_host),
            ActiveInputField::TunnelTargetPort => Some(&mut self.tunnel_target_port),
            ActiveInputField::UpdaterMirror => Some(&mut self.updater_mirror_input),
            ActiveInputField::NewGroupName => Some(&mut self.new_group_name),
            ActiveInputField::RenameTab => self.rename_tab_modal.as_mut().map(|(_, name)| name),
            ActiveInputField::None => None,
        };

        if let Some(buf) = target {
            if crate::clipboard::is_copy_keystroke(ks) {
                if !is_secret && !buf.is_empty() && crate::clipboard::write_text(buf) {
                    self.show_toast(tr("已复制内容", "Copied"), cx);
                }
                return;
            }
            if crate::clipboard::handle_single_line_key_with_selection(
                buf,
                &mut self.input_select_all,
                ks,
                is_secret,
            ) {
                cx.notify();
            }
        }
    }
}

impl Render for AllTermApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active_ssh = self.collect_active_ssh_sessions(cx);
        let profile_statuses = self.collect_profile_statuses(cx);
        let editor_open = self.files_view.read(cx).editor.is_some();
        let any_modal = self.palette_open
            || self.settings_open
            || self.update_dialog_open
            || self.auth_prompt.is_some()
            || self.conn_form.is_some()
            || self.tunnels_session.is_some()
            || self.split_picker_open
            || editor_open
            || self.section == ActiveSection::Monitor;
        let fv_typing = {
            let fv = self.files_view.read(cx);
            self.aux_open
                && self.aux_tab == AuxTab::Files
                && (fv.inline_rename.is_some()
                    || fv.inline_create.is_some()
                    || fv.action_prompt.is_some()
                    || fv.filter_open
                    || fv.props_modal.is_some())
        };
        let _ = self.sidebar_host_focused;
        if !any_modal {
            if let Some(target_sid) = self.pending_focus_pane.take() {
                if let Some(pane) = self
                    .tabs
                    .iter()
                    .flat_map(|t| t.panes.iter())
                    .find(|p| p.session_id(cx) == target_sid)
                {
                    pane.focus_pane(window, cx);
                }
            } else if self.section == ActiveSection::Workspace
                && self.active_input == ActiveInputField::None
                && !fv_typing
                && self.context_menu.is_none()
                && self.pane_menu_open.is_none()
                && self.confirm_prompt.is_none()
                && self.rename_tab_modal.is_none()
                && self.session_log_modal.is_none()
                && !self.new_group_open
            {
                if let Some(pane) = self
                    .active_tab
                    .as_ref()
                    .and_then(|aid| self.tabs.iter().find(|t| &t.id == aid))
                    .and_then(|tab| {
                        self.focused_pane
                            .as_ref()
                            .and_then(|fid| tab.panes.iter().find(|p| p.session_id(cx) == *fid))
                            .or_else(|| tab.panes.first())
                    })
                {
                    if !pane.is_focused(window, cx) {
                        pane.focus_pane(window, cx);
                    }
                }
            }
        }
        for tab in &self.tabs {
            let is_tab_active = self.active_tab.as_deref() == Some(&tab.id);
            if any_modal || !is_tab_active {
                for pane in &tab.panes {
                    pane.sync_rdp_visibility(false, cx);
                }
            }
        }
        let active_tab_ref = self
            .active_tab
            .as_ref()
            .and_then(|id| self.tabs.iter().find(|t| &t.id == id));

        let focused_pane_ref = active_tab_ref.and_then(|tab| {
            self.focused_pane
                .as_ref()
                .and_then(|fid| tab.panes.iter().find(|p| p.session_id(cx) == *fid))
                .or_else(|| tab.panes.first())
        });
        let focused_session_id = focused_pane_ref.map(|p| p.session_id(cx));
        let focused_session_pair =
            focused_pane_ref.map(|p| (p.session_id(cx), p.name(cx)));
        let focused_status_info = focused_pane_ref.map(|p| {
            (
                p.name(cx),
                p.protocol(cx),
                p.status(cx),
                p.grid_size(cx),
                p.profile_id(cx).is_some(),
            )
        });

        let query_lower = self.sidebar_query.to_lowercase();
        let mut grouped: BTreeMap<String, Vec<Profile>> = BTreeMap::new();
        if query_lower.is_empty() {
            for g in &self.groups {
                grouped.entry(g.clone()).or_default();
            }
        }
        for p in &self.profiles {
            if query_lower.is_empty()
                || p.name.to_lowercase().contains(&query_lower)
                || p.host.to_lowercase().contains(&query_lower)
                || p.username.to_lowercase().contains(&query_lower)
                || p.group.to_lowercase().contains(&query_lower)
            {
                grouped.entry(p.group.clone()).or_default().push(p.clone());
            }
        }
        for list in grouped.values_mut() {
            match self.sidebar_sort {
                SidebarSort::Custom => {}
                SidebarSort::NameAsc => {
                    list.sort_by_key(|a| a.name.to_lowercase());
                }
                SidebarSort::NameDesc => {
                    list.sort_by_key(|a| std::cmp::Reverse(a.name.to_lowercase()));
                }
                SidebarSort::Protocol => {
                    list.sort_by(|a, b| {
                        format!("{:?}", a.protocol)
                            .cmp(&format!("{:?}", b.protocol))
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                }
            }
        }
        let all_groups_collapsed = grouped
            .keys()
            .all(|g| self.collapsed_groups.contains(g))
            && self.local_group_collapsed;
        let all_group_keys: Vec<String> = grouped.keys().cloned().collect();
        let sort_label = self.sidebar_sort.label();

        let prefs = self.bridge.core.store.read().preferences;
        theme::apply_preferences(&prefs);
        self.bridge
            .core
            .transfers
            .set_conflict_policy(&prefs.sftp_conflict_policy);
        let local_label = self
            .local_shells
            .iter()
            .find(|s| s.id == prefs.shell)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| resolve_shell_by_id(&prefs.shell).name);
        let ui_fs = theme::ui_font_px();
        let ui_sm = theme::ui_font_sm_px();
        let rail_w = 52.0_f32;
        let _ = prefs.single_click_connect;
        let aux_right = prefs.aux_panel_position != "bottom";

        let app_entity = cx.entity().clone();

        div()
            .id("allterm-root")
            .track_focus(&self.focus_handle)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::bg_base())
            .text_size(px(ui_fs))
            .text_color(theme::text_primary())
            .on_key_down(cx.listener(Self::handle_global_key))
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if this.resizing_sidebar {
                    let next_w = (f32::from(ev.position.x) - rail_w).clamp(180.0, 420.0);
                    if (next_w - this.sidebar_width).abs() >= 1.0 {
                        this.sidebar_width = next_w;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    if this.resizing_sidebar {
                        this.resizing_sidebar = false;
                        let w = this.sidebar_width.round() as u16;
                        this.update_preferences(|p| p.sidebar_width = w, cx);
                    }
                }),
            )
            // Main Horizontal Skeleton: Left Titlebar Rail + Right Area (Top Bar + Body)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    // Vertical Left Titlebar / Activity Rail (shell-rs inspired)
                    .child(render_left_rail(self, cx))
                    // Right Container: Integrated Top Bar + Global Error + Body + Right Activity Bar
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            // Integrated 40px Top Bar with rounded tabs & rounded window controls
                            .child(render_top_bar(self, window, cx))
                            .when_some(self.global_error.clone(), |el, err| {
                                el.child(
                                    div()
                                        .px(px(14.0))
                                        .py(px(8.0))
                                        .bg(theme::bg_elevated())
                                        .border_b_1()
                                        .border_color(theme::status_crit())
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_size(px(ui_sm))
                                        .text_color(theme::status_crit())
                                        .child(format!("操作失败：{err}"))
                                        .child(
                                            div()
                                                .id("dismiss-global-err")
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(6.0))
                                                .bg(theme::bg_surface())
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .cursor_pointer()
                                                .text_color(theme::text_primary())
                                                .child("知道了")
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.global_error = None;
                                                        cx.notify();
                                                    }),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .min_h_0()
                    // Collapsible & Resizable Connection Sidebar (hidden when pane is zoomed)
                    .when(!self.sidebar_collapsed && !self.pane_zoomed, |el| {
                        el.child(
                            div()
                                .w(px(self.sidebar_width))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .h_full()
                                .bg(theme::bg_surface())
                                .flex()
                                .flex_col()
                                .p(px(theme::pad_md()))
                                .gap(px(8.0))
                                // Sidebar Header (always keeps "连接" on left; hides items to its right first)
                                .child({
                                    let sw = self.sidebar_width;
                                    let show_count = sw >= 275.0;
                                    let show_sort = sw >= 250.0;
                                    let show_collapse_all = sw >= 225.0;
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .min_w_0()
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .text_size(px(ui_fs))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(theme::text_primary())
                                                        .flex_shrink_0()
                                                        .child(tr("连接", "Connections")),
                                                )
                                                .when(show_count, |el| {
                                                    el.child(
                                                        div()
                                                            .text_size(px(ui_sm))
                                                            .text_color(theme::text_muted())
                                                            .flex_shrink_0()
                                                            .child(format!("({})", self.profiles.len())),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .flex_shrink_0()
                                                .ml_auto()
                                                .when(show_sort, |el| {
                                                    el.child(
                                                        div()
                                                            .id("btn-sidebar-sort")
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .rounded(px(6.0))
                                                            .flex_shrink_0()
                                                            .bg(theme::bg_elevated())
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .tooltip(tip(Box::leak(
                                                                format!("排序: {sort_label} (点击切换)")
                                                                    .into_boxed_str(),
                                                            )))
                                                            .child(icon(Icon::ArrowsSort, 13.0, theme::text_secondary()))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(|this, _, _, cx| {
                                                                    this.sidebar_sort = this.sidebar_sort.next();
                                                                    cx.notify();
                                                                }),
                                                            ),
                                                    )
                                                })
                                                .when(show_collapse_all, |el| {
                                                    let keys = all_group_keys.clone();
                                                    el.child(
                                                        div()
                                                            .id("btn-sidebar-collapse-all")
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .rounded(px(6.0))
                                                            .flex_shrink_0()
                                                            .bg(theme::bg_elevated())
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .cursor_pointer()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .tooltip(tip(if all_groups_collapsed {
                                                                tr("全部展开分组", "Expand all groups")
                                                            } else {
                                                                tr("全部收起分组", "Collapse all groups")
                                                            }))
                                                            .child(icon(
                                                                if all_groups_collapsed {
                                                                    Icon::ChevronsDown
                                                                } else {
                                                                    Icon::ChevronsUp
                                                                },
                                                                13.0,
                                                                theme::text_secondary(),
                                                            ))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    if all_groups_collapsed {
                                                                        this.collapsed_groups.clear();
                                                                        this.local_group_collapsed = false;
                                                                    } else {
                                                                        for k in &keys {
                                                                            this.collapsed_groups.insert(k.clone());
                                                                        }
                                                                        this.local_group_collapsed = true;
                                                                    }
                                                                    cx.notify();
                                                                }),
                                                            ),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .id("btn-new-group")
                                                        .px(px(6.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.0))
                                                        .flex_shrink_0()
                                                        .bg(theme::bg_elevated())
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(3.0))
                                                        .text_size(px(11.0))
                                                        .text_color(theme::text_secondary())
                                                        .tooltip(tip(tr("新建连接分组", "New Connection Group")))
                                                        .child(tr("+ 分组", "+ Group"))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, window, cx| {
                                                                this.context_menu = None;
                                                                this.new_group_open = true;
                                                                this.new_group_name.clear();
                                                                this.active_input = ActiveInputField::NewGroupName;
                                                                this.input_select_all = false;
                                                                window.focus(&this.focus_handle, cx);
                                                                cx.notify();
                                                            }),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("btn-new-conn")
                                                        .px(px(8.0))
                                                        .py(px(4.0))
                                                        .rounded(px(6.0))
                                                        .flex_shrink_0()
                                                        .bg(theme::accent_subtle())
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .active(|s| s.bg(theme::bg_active()))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .text_size(px(ui_sm))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::accent_mint())
                                                        .child(icon(Icon::Plus, 13.0, theme::accent_mint()))
                                                        .child(tr("新建", "New"))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, window, cx| {
                                                                this.context_menu = None;
                                                                this.conn_form = Some(ConnectionForm::new_ssh());
                                                                this.active_input = ActiveInputField::ConnName;
                                                                this.input_select_all = false;
                                                                window.focus(&this.focus_handle, cx);
                                                                cx.notify();
                                                            }),
                                                        ),
                                                ),
                                        )
                                })
                                // Search Input with Clear Button
                                .child(
                                    div()
                                        .id("sidebar-search")
                                        .h(px(32.0))
                                        .px(px(8.0))
                                        .rounded(px(6.0))
                                        .bg(theme::bg_base())
                                        .border_1()
                                        .border_color(
                                            if self.active_input == ActiveInputField::SidebarFilter {
                                                theme::accent_mint()
                                            } else {
                                                theme::border_subtle()
                                            },
                                        )
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.0))
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.context_menu = None;
                                                this.active_input = ActiveInputField::SidebarFilter;
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .min_w_0()
                                                .flex_1()
                                                .child(icon(Icon::Search, 13.0, theme::text_muted()))
                                                .child({
                                                    let search_focused = self.active_input
                                                        == ActiveInputField::SidebarFilter;
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(1.0))
                                                        .min_w_0()
                                                        .flex_1()
                                                        .text_size(px(ui_sm))
                                                        .truncate()
                                                        .when(!self.sidebar_query.is_empty(), |el| {
                                                            el.text_color(theme::text_primary())
                                                                .child(self.sidebar_query.clone())
                                                        })
                                                        .when(search_focused, |el| {
                                                            el.child(input_caret())
                                                        })
                                                        .when(self.sidebar_query.is_empty(), |el| {
                                                            el.child(
                                                                div()
                                                                    .text_color(theme::text_muted())
                                                                    .child(tr(
                                                                        "按名称、主机、用户或分组筛选…",
                                                                        "Filter by name, host, user, or group…",
                                                                    )),
                                                            )
                                                        })
                                                }),
                                        )
                                        .when(!self.sidebar_query.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .id("sidebar-search-clear")
                                                    .p(px(2.0))
                                                    .rounded(px(4.0))
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .cursor_pointer()
                                                    .child(icon(Icon::Close, 12.0, theme::text_muted()))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.sidebar_query.clear();
                                                            this.input_select_all = false;
                                                            cx.notify();
                                                        }),
                                                    ),
                                            )
                                        }),
                                )
                                // Dynamic Detected Local Shells Group
                                .when(prefs.show_local_shells_group && !self.local_shells.is_empty(), |el| {
                                    let collapsed = self.local_group_collapsed;
                                    let shells_list = self.local_shells.clone();
                                    let shell_count = shells_list.len();
                                    el.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .id("grp-local-shells")
                                                    .h(px(24.0))
                                                    .px(px(4.0))
                                                    .rounded(px(4.0))
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.local_group_collapsed = !this.local_group_collapsed;
                                                            cx.notify();
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.0))
                                                            .child(icon(
                                                                if collapsed {
                                                                    Icon::ChevronRight
                                                                } else {
                                                                    Icon::ChevronDown
                                                                },
                                                                12.0,
                                                                theme::text_muted(),
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_size(px(ui_sm))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(theme::text_muted())
                                                                    .child(format!("{} ({shell_count})", tr("本地终端", "Local Shells"))),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("local-shells-refresh")
                                                            .p(px(2.0))
                                                            .rounded(px(4.0))
                                                            .hover(|s| s.bg(theme::bg_active()))
                                                            .tooltip(tip(tr("重新检测本机可用 Shell", "Re-detect local shells")))
                                                            .child(icon(Icon::Refresh, 11.0, theme::text_muted()))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(|this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    let mut next = detect_local_shells();
                                                                    if next.is_empty() {
                                                                        let pref_sh = this.bridge.core.store.read().preferences.shell;
                                                                        next.push(resolve_shell_by_id(&pref_sh));
                                                                    }
                                                                    this.local_shells = next;
                                                                    cx.notify();
                                                                }),
                                                            ),
                                                    ),
                                            )
                                            .when(!collapsed, |el| {
                                                el.children(shells_list.into_iter().map(|spec| {
                                                    let spec_open = spec.clone();
                                                    let os_kind = OsKind::from_key(&spec.os_icon);
                                                    div()
                                                        .id(SharedString::from(format!("lshell-{}", spec.id)))
                                                        .h(px(28.0))
                                                        .px(px(8.0))
                                                        .rounded(px(6.0))
                                                        .bg(theme::bg_elevated())
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .active(|s| s.bg(theme::bg_active()))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.context_menu = None;
                                                                this.launch_local_shell(spec_open.clone(), cx);
                                                            }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(6.0))
                                                                .min_w_0()
                                                                .child(os_icon_badge(os_kind, 16.0))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(ui_sm))
                                                                        .text_color(theme::text_primary())
                                                                        .truncate()
                                                                        .child(spec.name),
                                                                ),
                                                        )
                                                        .child(icon(Icon::Plus, 11.0, theme::text_muted()))
                                                }))
                                            }),
                                    )
                                })
                                // Connection Groups & Items (with visible vertical scrollbar)
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .child(
                                            div()
                                                .id("sidebar-list")
                                                .w_full()
                                                .min_w_0()
                                                .flex_1()
                                                .min_h_0()
                                                .pr(px(8.0))
                                                .track_scroll(&self.sidebar_scroll)
                                                .flex()
                                                .flex_col()
                                                .gap(px(10.0))
                                                .overflow_y_scroll()
                                        .when(grouped.is_empty() && !self.sidebar_query.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .py(px(24.0))
                                                    .px(px(12.0))
                                                    .rounded(px(8.0))
                                                    .bg(theme::bg_base())
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(ui_sm))
                                                            .text_color(theme::text_muted())
                                                            .child(tr("未找到匹配的连接", "No matching connections")),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("clear-empty-search")
                                                            .px(px(10.0))
                                                            .py(px(4.0))
                                                            .rounded(px(5.0))
                                                            .bg(theme::bg_elevated())
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .cursor_pointer()
                                                            .text_size(px(ui_sm))
                                                            .text_color(theme::accent_mint())
                                                            .child(tr("清除筛选", "Clear Filter"))
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(|this, _, _, cx| {
                                                                    this.sidebar_query.clear();
                                                                    cx.notify();
                                                                }),
                                                            ),
                                                    ),
                                            )
                                        })
                                        .children(grouped.into_iter().map(|(group, list)| {
                                            let is_collapsed =
                                                self.collapsed_groups.contains(&group);
                                            let group_key = group.clone();
                                            let group_drop = group.clone();
                                            let count = list.len();
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("grp-{group}")))
                                                        .px(px(4.0))
                                                        .py(px(3.0))
                                                        .rounded(px(4.0))
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .drag_over::<DraggedProfile>(|s, _, _, _| {
                                                            s.bg(theme::accent_subtle())
                                                        })
                                                        .on_drop::<DraggedProfile>(cx.listener(
                                                            move |this, dragged: &DraggedProfile, _, cx| {
                                                                if let Err(e) = this.bridge.core.store.reorder_profile(&dragged.id, None, &group_drop) {
                                                                    this.show_toast(e, cx);
                                                                } else {
                                                                    this.profiles = this.bridge.core.store.read().profiles;
                                                                    this.groups = this.bridge.core.store.read().groups;
                                                                    this.sidebar_sort = SidebarSort::Custom;
                                                                    this.collapsed_groups.remove(&group_drop);
                                                                    let _ = this.sync_tx.try_send(SyncTrigger::LocalChanged);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .cursor_pointer()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                if !this.collapsed_groups.remove(&group_key) {
                                                                    this.collapsed_groups.insert(group_key.clone());
                                                                }
                                                                cx.notify();
                                                            }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(5.0))
                                                                .child(icon(
                                                                    if is_collapsed {
                                                                        Icon::ChevronRight
                                                                    } else {
                                                                        Icon::ChevronDown
                                                                    },
                                                                    12.0,
                                                                    theme::text_muted(),
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(ui_sm))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_muted())
                                                                        .child(group),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.0))
                                                                .text_color(theme::text_muted())
                                                                .child(format!("{count}")),
                                                        ),
                                                )
                                                .when(!is_collapsed, |el| {
                                                    el.children(list.into_iter().map(|p| {
                                                        let prof_conn = p.clone();
                                                        let prof_edit = p.clone();
                                                        let prof_id_sel = p.id.clone();
                                                        let prof_id_ctx = p.id.clone();
                                                        let proto_tag = match p.protocol {
                                                            Protocol::FtpsImplicit => "FTPS990".to_string(),
                                                            other => format!("{other:?}").to_uppercase(),
                                                        };
                                                        let _proto_col = theme::protocol_badge_color(p.protocol);
                                                        let is_connected = active_ssh.contains_key(&p.id);
                                                        let is_selected =
                                                            self.selected_profile_id.as_deref() == Some(&p.id);
                                                        let subtitle = if p.username.is_empty() {
                                                            format!("{}:{} · {proto_tag}", p.host, p.port)
                                                        } else {
                                                            format!("{}@{} · {proto_tag}", p.username, p.host)
                                                        };
                                                        div()
                                                            .id(SharedString::from(format!("prof-{}", p.id)))
                                                            .w_full()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .px(px(8.0))
                                                            .py(px(if theme::is_compact() { 5.0 } else { 7.0 }))
                                                            .rounded(px(8.0))
                                                            .bg(if is_selected {
                                                                theme::accent_subtle()
                                                            } else {
                                                                theme::bg_base()
                                                            })
                                                            .border_1()
                                                            .border_color(if is_selected {
                                                                theme::accent_mint()
                                                            } else {
                                                                theme::border_subtle()
                                                            })
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .active(|s| s.bg(theme::bg_active()))
                                                            .on_drag(
                                                                DraggedProfile {
                                                                    id: p.id.clone(),
                                                                    name: p.name.clone(),
                                                                },
                                                                |drag, _, _, cx| {
                                                                    cx.new(|_| DragGhost {
                                                                        label: drag.name.clone(),
                                                                    })
                                                                },
                                                            )
                                                            .drag_over::<DraggedProfile>(|s, _, _, _| {
                                                                s.border_t_2().border_color(theme::accent_mint())
                                                            })
                                                            .on_drop::<DraggedProfile>({
                                                                let target_id = p.id.clone();
                                                                let target_group = p.group.clone();
                                                                cx.listener(move |this, dragged: &DraggedProfile, _, cx| {
                                                                    if dragged.id == target_id {
                                                                        return;
                                                                    }
                                                                    if let Err(e) = this.bridge.core.store.reorder_profile(
                                                                        &dragged.id,
                                                                        Some(&target_id),
                                                                        &target_group,
                                                                    ) {
                                                                        this.show_toast(e, cx);
                                                                    } else {
                                                                        this.profiles = this.bridge.core.store.read().profiles;
                                                                        this.groups = this.bridge.core.store.read().groups;
                                                                        this.sidebar_sort = SidebarSort::Custom;
                                                                        let _ = this.sync_tx.try_send(SyncTrigger::LocalChanged);
                                                                        cx.notify();
                                                                    }
                                                                })
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(6.0))
                                                            .cursor_pointer()
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                                    this.context_menu = None;
                                                                    this.selected_profile_id = Some(prof_id_sel.clone());
                                                                    this.active_input = ActiveInputField::None;
                                                                    this.sidebar_host_focused = this.section == ActiveSection::Workspace;
                                                                    window.focus(&this.focus_handle, cx);
                                                                    let active_ssh_now = this.collect_active_ssh_sessions(cx);
                                                                    let connected_sid = active_ssh_now.get(&prof_id_sel).cloned();
                                                                    if ev.click_count >= 2 {
                                                                        if this.section == ActiveSection::Workspace || connected_sid.is_none() {
                                                                            this.connect_profile(prof_conn.clone(), false, cx);
                                                                        } else {
                                                                            match this.section {
                                                                                ActiveSection::Files => {
                                                                                    if let Some(sid) = connected_sid {
                                                                                        this.switch_files_to_profile(
                                                                                            &prof_id_sel,
                                                                                            prof_conn.name.clone(),
                                                                                            sid,
                                                                                            cx,
                                                                                        );
                                                                                    }
                                                                                }
                                                                                ActiveSection::Monitor => {
                                                                                    let pid = prof_id_sel.clone();
                                                                                    this.monitor_view.update(cx, |mv, mcx| {
                                                                                        mv.selected_server_id = Some(pid.clone());
                                                                                        if let Some(sid) = connected_sid {
                                                                                            if !mv.is_collecting(&pid) {
                                                                                                mv.trigger_collect(pid, Some(sid), mcx);
                                                                                            }
                                                                                        }
                                                                                        mcx.notify();
                                                                                    });
                                                                                }
                                                                                _ => {}
                                                                            }
                                                                            cx.notify();
                                                                        }
                                                                    } else {
                                                                        match this.section {
                                                                            ActiveSection::Workspace => {
                                                                                if let Some(tab_id) = this.tabs.iter().find(|t| {
                                                                                    t.panes.iter().any(|p| p.profile_id(cx).as_deref() == Some(prof_id_sel.as_str()))
                                                                                }).map(|t| t.id.clone()) {
                                                                                    this.active_tab = Some(tab_id);
                                                                                }
                                                                            }
                                                                            ActiveSection::Files => {
                                                                                if let Some(sid) = connected_sid {
                                                                                    this.switch_files_to_profile(
                                                                                        &prof_id_sel,
                                                                                        prof_conn.name.clone(),
                                                                                        sid,
                                                                                        cx,
                                                                                    );
                                                                                }
                                                                            }
                                                                            ActiveSection::Monitor => {
                                                                                let pid = prof_id_sel.clone();
                                                                                this.monitor_view.update(cx, |mv, mcx| {
                                                                                    mv.selected_server_id = Some(pid.clone());
                                                                                    let has_sample = mv.bridge.core.monitor.latest(&pid).is_some();
                                                                                    if !has_sample {
                                                                                        if let Some(sid) = connected_sid {
                                                                                            mv.trigger_collect(pid, Some(sid), mcx);
                                                                                        }
                                                                                    }
                                                                                    mcx.notify();
                                                                                });
                                                                            }
                                                                            ActiveSection::Settings => {}
                                                                        }
                                                                        cx.notify();
                                                                    }
                                                                }),
                                                            )
                                                            .on_mouse_down(
                                                                MouseButton::Right,
                                                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                                    this.selected_profile_id = Some(prof_id_ctx.clone());
                                                                    this.context_menu = Some((prof_id_ctx.clone(), ev.position));
                                                                    cx.notify();
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .gap(px(2.0))
                                                                    .min_w_0()
                                                                    .flex_1()
                                                                    .child(
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap(px(6.0))
                                                                            .child(os_icon_badge(OsKind::detect(&p), 16.0))
                                                                            .child({
                                                                                let live_status = profile_statuses.get(&p.id).copied();
                                                                                let (dot_color, dot_tip) = match live_status {
                                                                                    Some(SessionStatus::Connected) => (theme::status_ok(), tr("已连接", "Connected")),
                                                                                    Some(SessionStatus::Connecting) => (theme::status_warn(), tr("连接中", "Connecting")),
                                                                                    Some(SessionStatus::Error) => (theme::status_crit(), tr("连接失败", "Error")),
                                                                                    _ => (theme::status_offline(), tr("未连接", "Disconnected")),
                                                                                };
                                                                                div()
                                                                                    .id(SharedString::from(format!("dot-{}", p.id)))
                                                                                    .w(px(7.0))
                                                                                    .h(px(7.0))
                                                                                    .rounded_full()
                                                                                    .flex_shrink_0()
                                                                                    .bg(dot_color)
                                                                                    .tooltip(tip(dot_tip))
                                                                            })
                                                                            .child(
                                                                                div()
                                                                                    .text_size(px(ui_fs))
                                                                                    .font_weight(if is_selected {
                                                                                        gpui::FontWeight::SEMIBOLD
                                                                                    } else {
                                                                                        gpui::FontWeight::MEDIUM
                                                                                    })
                                                                                    .text_color(theme::text_primary())
                                                                                    .truncate()
                                                                                    .child(p.name.clone()),
                                                                            )
                                                                            .when(p.auto_connect, |el| {
                                                                                el.child(
                                                                                    div()
                                                                                        .px(px(4.0))
                                                                                        .rounded(px(3.0))
                                                                                        .bg(theme::accent_subtle())
                                                                                        .text_size(px(10.0))
                                                                                        .text_color(theme::accent_mint())
                                                                                        .child(tr("自连", "Auto")),
                                                                                )
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .pl(px(13.0))
                                                                            .text_size(px(ui_sm))
                                                                            .text_color(theme::text_muted())
                                                                            .truncate()
                                                                            .child(subtitle),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.0))
                                                                    .when(is_connected, |el| {
                                                                        el.child(
                                                                            div()
                                                                                .px(px(5.0))
                                                                                .py(px(1.0))
                                                                                .rounded(px(4.0))
                                                                                .bg(theme::accent_subtle())
                                                                                .text_size(px(11.0))
                                                                                .text_color(theme::status_ok())
                                                                                .child(tr("在线", "Online")),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(format!(
                                                                                "edit-{}",
                                                                                p.id
                                                                            )))
                                                                            .p(px(4.0))
                                                                            .rounded(px(4.0))
                                                                            .hover(|s| s.bg(theme::bg_active()))
                                                                            .tooltip(tip(tr("编辑连接配置与密码", "Edit connection & password")))
                                                                            .child(icon(Icon::Edit, 13.0, theme::text_muted()))
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(move |this, _, window, cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.context_menu = None;
                                                                                    let has_pw = this
                                                                                        .bridge
                                                                                        .core
                                                                                        .store
                                                                                        .read()
                                                                                        .secrets
                                                                                        .contains_key(&prof_edit.id);
                                                                                    this.conn_form = Some(
                                                                                        ConnectionForm::from_profile(
                                                                                            &prof_edit,
                                                                                            has_pw,
                                                                                        ),
                                                                                    );
                                                                                    this.active_input =
                                                                                        ActiveInputField::ConnName;
                                                                                    window.focus(&this.focus_handle, cx);
                                                                                    cx.notify();
                                                                                }),
                                                                            ),
                                                                    ),
                                                            )
                                                    }))
                                                })
                                        })),
                                    )
                                    .child(render_vertical_scrollbar("sidebar-scrollbar", &self.sidebar_scroll)),
                                ),
                        )
                        // Sidebar Drag Resize Handle (4px hit target, crisp 1px hairline)
                        .child(
                            div()
                                .id("sidebar-resize-handle")
                                .w(px(4.0))
                                .h_full()
                                .bg(if self.resizing_sidebar {
                                    theme::accent_subtle()
                                } else {
                                    theme::bg_surface()
                                })
                                .border_r_1()
                                .border_color(if self.resizing_sidebar {
                                    theme::accent_mint()
                                } else {
                                    theme::border_subtle()
                                })
                                .hover(|s| s.border_color(theme::accent_mint()))
                                .cursor_col_resize()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.resizing_sidebar = true;
                                        cx.notify();
                                    }),
                                ),
                        )
                    })
                    // Main Workspace Area + Optional Right Auxiliary Panel
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_1()
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(match self.section {
                                        ActiveSection::Settings => render_settings_page(self, cx),
                                        ActiveSection::Files => {
                                            let fv = self.files_view.clone();
                                            let active_pair = focused_session_pair.clone();
                                            div()
                                                .flex_1()
                                                .min_h_0()
                                                .overflow_hidden()
                                                .child(fv.update(cx, |f_view, f_cx| {
                                                    render_winscp_dual_pane(
                                                        f_view,
                                                        active_pair,
                                                        window,
                                                        f_cx,
                                                    )
                                                    .into_any_element()
                                                }))
                                                .into_any_element()
                                        }
                                        ActiveSection::Monitor => {
                                            let mon = self.monitor_view.clone();
                                            let app_for_open = app_entity.clone();
                                            let active_ssh_clone = active_ssh.clone();
                                            div()
                                                .flex_1()
                                                .min_h_0()
                                                .child(mon.update(cx, |m_view, m_cx| {
                                                    render_monitor_panel(
                                                        m_view,
                                                        &active_ssh_clone,
                                                        move |prof, _w, m_cx| {
                                                            let prof_c = prof.clone();
                                                            app_for_open.update(m_cx, |app, app_cx| {
                                                                app.connect_profile(prof_c, false, app_cx);
                                                            });
                                                        },
                                                        window,
                                                        m_cx,
                                                    )
                                                    .into_any_element()
                                                }))
                                                .into_any_element()
                                        }
                                        ActiveSection::Workspace => div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .min_h_0()
                                            // Panes or Practical Welcome Screen (tabs live in integrated top bar)
                                            .child(match active_tab_ref {
                                                None => {
                                                    let mut quick_list: Vec<Profile> = self
                                                        .recent_profile_ids
                                                        .iter()
                                                        .filter_map(|id| {
                                                            self.profiles.iter().find(|p| &p.id == id).cloned()
                                                        })
                                                        .collect();
                                                    if quick_list.is_empty() {
                                                        quick_list = self.profiles.iter().take(4).cloned().collect();
                                                    }
                                                    let quick_heading = if !self.recent_profile_ids.is_empty() {
                                                        tr("最近使用", "Recent Connections")
                                                    } else {
                                                        tr("快速连接", "Quick Connect")
                                                    };
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .justify_center()
                                                        .p(px(24.0))
                                                        .gap(px(20.0))
                                                        .child(
                                                            div()
                                                                .w(px(480.0))
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(16.0))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap(px(4.0))
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(theme::ui_font_title_px() + 2.0))
                                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                .text_color(theme::text_primary())
                                                                                .child(tr("开始新会话", "Start a Session")),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(ui_sm))
                                                                                .text_color(theme::text_muted())
                                                                                .child(tr(
                                                                                    "选择左侧连接、打开本地终端，或使用 Ctrl+K 快速检索主机。",
                                                                                    "Pick a connection on the left, open a local shell, or press Ctrl+K to search.",
                                                                                )),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .gap(px(10.0))
                                                                        .child(
                                                                            div()
                                                                                .id("welcome-new-conn")
                                                                                .h(px(36.0))
                                                                                .px(px(16.0))
                                                                                .rounded(px(6.0))
                                                                                .bg(theme::accent_mint())
                                                                                .hover(|s| s.opacity(0.92))
                                                                                .active(|s| s.opacity(0.84))
                                                                                .cursor_pointer()
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(6.0))
                                                                                .text_size(px(ui_fs))
                                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                .text_color(theme::bg_base())
                                                                                .child(icon(Icon::Plus, 14.0, theme::bg_base()))
                                                                                .child(tr("新建连接", "New Connection"))
                                                                                .on_mouse_down(
                                                                                    MouseButton::Left,
                                                                                    cx.listener(|this, _, window, cx| {
                                                                                        this.conn_form = Some(ConnectionForm::new_ssh());
                                                                                        this.active_input = ActiveInputField::ConnName;
                                                                                        window.focus(&this.focus_handle, cx);
                                                                                        cx.notify();
                                                                                    }),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .id("welcome-local")
                                                                                .h(px(36.0))
                                                                                .px(px(16.0))
                                                                                .rounded(px(6.0))
                                                                                .bg(theme::bg_elevated())
                                                                                .hover(|s| s.bg(theme::bg_hover()))
                                                                                .active(|s| s.bg(theme::bg_active()))
                                                                                .cursor_pointer()
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(6.0))
                                                                                .text_size(px(ui_fs))
                                                                                .text_color(theme::text_primary())
                                                                                .child(icon(Icon::Terminal, 14.0, theme::accent_mint()))
                                                                                .child(if is_en() {
                                                                                    format!("Open Local {local_label}")
                                                                                } else {
                                                                                    format!("打开本地 {local_label}")
                                                                                })
                                                                                .on_mouse_down(
                                                                                    MouseButton::Left,
                                                                                    cx.listener(|this, _, _, cx| {
                                                                                        this.launch_session(
                                                                                            None,
                                                                                            OpenCredentials::default(),
                                                                                            false,
                                                                                            cx,
                                                                                        );
                                                                                    }),
                                                                                ),
                                                                        ),
                                                                )
                                                                .when(!quick_list.is_empty(), |el| {
                                                                    el.child(
                                                                        div()
                                                                            .flex()
                                                                            .flex_col()
                                                                            .gap(px(6.0))
                                                                            .pt(px(4.0))
                                                                            .child(
                                                                                div()
                                                                                    .text_size(px(ui_sm))
                                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                                    .text_color(theme::text_muted())
                                                                                    .child(quick_heading),
                                                                            )
                                                                            .children(quick_list.into_iter().map(|p| {
                                                                                let prof = p.clone();
                                                                                let proto_tag = format!("{:?}", p.protocol).to_uppercase();
                                                                                let host_info = if p.username.is_empty() {
                                                                                    format!("{}:{}", p.host, p.port)
                                                                                } else {
                                                                                    format!("{}@{}:{}", p.username, p.host, p.port)
                                                                                };
                                                                                div()
                                                                                    .id(SharedString::from(format!("wel-prof-{}", p.id)))
                                                                                    .h(px(36.0))
                                                                                    .px(px(12.0))
                                                                                    .rounded(px(6.0))
                                                                                    .bg(theme::bg_surface())
                                                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                                                    .active(|s| s.bg(theme::bg_active()))
                                                                                    .cursor_pointer()
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .justify_between()
                                                                                    .on_mouse_down(
                                                                                        MouseButton::Left,
                                                                                        cx.listener(move |this, _, _, cx| {
                                                                                            this.connect_profile(prof.clone(), false, cx);
                                                                                        }),
                                                                                    )
                                                                                    .child(
                                                                                        div()
                                                                                            .flex()
                                                                                            .items_center()
                                                                                            .gap(px(8.0))
                                                                                            .child(os_icon_badge(OsKind::detect(&p), 18.0))
                                                                                            .child(
                                                                                                div()
                                                                                                    .text_size(px(ui_fs))
                                                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                                                    .text_color(theme::text_primary())
                                                                                                    .child(p.name.clone()),
                                                                                            ),
                                                                                    )
                                                                                    .child(
                                                                                        div()
                                                                                            .text_size(px(ui_sm))
                                                                                            .text_color(theme::text_muted())
                                                                                            .child(format!("{host_info} · {proto_tag}")),
                                                                                    )
                                                                            })),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .pt(px(12.0))
                                                                        .border_t_1()
                                                                        .border_color(theme::border_subtle())
                                                                        .flex()
                                                                        .flex_wrap()
                                                                        .gap(px(16.0))
                                                                        .text_size(px(ui_sm))
                                                                        .text_color(theme::text_muted())
                                                                        .child(tr("Ctrl+Shift+P  搜索连接", "Ctrl+Shift+P  Search"))
                                                                        .child(tr("Ctrl+Shift+T  新建终端", "Ctrl+Shift+T  New Shell"))
                                                                        .child(tr("Ctrl+Shift+B  折叠侧栏", "Ctrl+Shift+B  Sidebar"))
                                                                        .child(tr("Ctrl+Shift+S  界面设置", "Ctrl+Shift+S  Settings")),
                                                                ),
                                                        )
                                                        .into_any_element()
                                                }
                                                Some(tab) => {
                                                    let tid = tab.id.clone();
                                                    let tid_drop_zone = tid.clone();
                                                    let multi_pane = tab.panes.len() > 1;
                                                    div()
                                                        .id("workspace-panes-drop")
                                                        .flex_1()
                                                        .flex()
                                                        .min_h_0()
                                                        .gap(px(if multi_pane { 2.0 } else { 0.0 }))
                                                        .bg(theme::border_subtle())
                                                        .drag_over::<DraggedTab>(|s, _, _, _| {
                                                            s.border_2().border_color(theme::accent_mint())
                                                        })
                                                        .on_drop::<DraggedTab>(cx.listener(
                                                            move |this, dragged: &DraggedTab, _, cx| {
                                                                this.split_tab_into_active(
                                                                    &dragged.tab_id,
                                                                    &tid_drop_zone,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .children(tab.panes.iter().map(|pane| {
                                                            let sid = pane.session_id(cx);
                                                            let pname = pane.name(cx);
                                                            let pstatus = pane.status(cx);
                                                            let perr = pane.error_message(cx);
                                                            let pid_opt = pane.profile_id(cx);
                                                            let is_ssh = pane.protocol(cx) == Protocol::Ssh
                                                                && pid_opt.is_some();
                                                            let is_focused =
                                                                focused_session_id.as_deref() == Some(sid.as_str());
                                                            let tid_c = tid.clone();
                                                            let sid_c = sid.clone();
                                                            let sid_focus = sid.clone();
                                                            let sid_reconn = sid.clone();
                                                            let sid_reconn2 = sid.clone();
                                                            let sid_reauth = sid.clone();
                                                            let sid_reauth2 = sid.clone();
                                                            let has_remote_profile = pid_opt.is_some();
                                                            let pane_for_focus = pane.clone();
                                                            let pane_el = match pane {
                                                                PaneItem::Terminal(e) => {
                                                                    e.clone().into_any_element()
                                                                }
                                                                PaneItem::Rdp(e) => {
                                                                    e.clone().into_any_element()
                                                                }
                                                                PaneItem::Vnc(e) => {
                                                                    e.clone().into_any_element()
                                                                }
                                                            };
                                                            div()
                                                                .id(SharedString::from(format!("pane-wrap-{sid}")))
                                                                .flex_1()
                                                                .h_full()
                                                                .min_w_0()
                                                                .overflow_hidden()
                                                                .bg(theme::bg_base())
                                                                .flex()
                                                                .flex_col()
                                                                .border_1()
                                                                .border_color(if multi_pane && is_focused {
                                                                    theme::accent_mint()
                                                                } else {
                                                                    theme::bg_base()
                                                                })
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    cx.listener(move |this, _, window, cx| {
                                                                        this.active_input = ActiveInputField::None;
                                                                        this.focused_pane = Some(sid_focus.clone());
                                                                        pane_for_focus.focus_pane(window, cx);
                                                                        cx.notify();
                                                                    }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .h(px(32.0))
                                                                        .px(px(10.0))
                                                                        .bg(if is_focused && multi_pane {
                                                                            theme::bg_elevated()
                                                                        } else {
                                                                            theme::bg_surface()
                                                                        })
                                                                        .border_b_1()
                                                                        .border_color(theme::border_subtle())
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .text_size(px(ui_sm))
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(6.0))
                                                                                .min_w_0()
                                                                                .child(
                                                                                    div()
                                                                                        .w(px(7.0))
                                                                                        .h(px(7.0))
                                                                                        .rounded(px(99.0))
                                                                                        .flex_shrink_0()
                                                                                        .bg(pstatus.color()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_primary())
                                                                                        .truncate()
                                                                                        .child(pname),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .text_size(px(11.0))
                                                                                        .text_color(pstatus.color())
                                                                                        .child(pstatus.label()),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(4.0))
                                                                                .when(
                                                                                    pstatus == SessionStatus::Closed
                                                                                        || pstatus == SessionStatus::Error,
                                                                                    |el| {
                                                                                        el.child(
                                                                                            div()
                                                                                                .id(SharedString::from(format!("pane-reconn-{sid}")))
                                                                                                .h(px(22.0))
                                                                                                .px(px(7.0))
                                                                                                .rounded(px(4.0))
                                                                                                .bg(theme::accent_subtle())
                                                                                                .hover(|s| s.bg(theme::bg_hover()))
                                                                                                .active(|s| s.bg(theme::bg_active()))
                                                                                                .cursor_pointer()
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .justify_center()
                                                                                                .gap(px(4.0))
                                                                                                .text_size(px(11.0))
                                                                                                .text_color(theme::accent_mint())
                                                                                                .tooltip(tip(tr("重新连接当前会话", "Reconnect session")))
                                                                                                .child(icon(Icon::Refresh, 11.0, theme::accent_mint()))
                                                                                                .child(tr("重连", "Retry"))
                                                                                                .on_mouse_down(
                                                                                                    MouseButton::Left,
                                                                                                    cx.listener(move |this, _, _, cx| {
                                                                                                        cx.stop_propagation();
                                                                                                        this.reconnect_pane(&sid_reconn, cx);
                                                                                                    }),
                                                                                                ),
                                                                                        )
                                                                                        .when(has_remote_profile, |el| {
                                                                                            el.child(
                                                                                                div()
                                                                                                    .id(SharedString::from(format!("pane-reauth-{sid}")))
                                                                                                    .h(px(22.0))
                                                                                                    .px(px(7.0))
                                                                                                    .rounded(px(4.0))
                                                                                                    .bg(theme::bg_elevated())
                                                                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                                                                    .cursor_pointer()
                                                                                                    .flex()
                                                                                                    .items_center()
                                                                                                    .justify_center()
                                                                                                    .text_size(px(11.0))
                                                                                                    .text_color(theme::text_secondary())
                                                                                                    .tooltip(tip(tr("重新输入密码并连接", "Re-enter password")))
                                                                                                    .child(tr("改密", "Auth"))
                                                                                                    .on_mouse_down(
                                                                                                        MouseButton::Left,
                                                                                                        cx.listener(move |this, _, window, cx| {
                                                                                                            cx.stop_propagation();
                                                                                                            this.prompt_reauth_for_pane(&sid_reauth, window, cx);
                                                                                                        }),
                                                                                                    ),
                                                                                            )
                                                                                        })
                                                                                    },
                                                                                )
                                                                                .when(is_ssh && pstatus == SessionStatus::Connected, |el| {
                                                                                    let lat = pane.latency_ms(cx);
                                                                                    let lat_color = match lat {
                                                                                        Some(ms) if ms < 80 => theme::status_ok(),
                                                                                        Some(ms) if ms <= 200 => theme::status_warn(),
                                                                                        Some(_) => theme::status_crit(),
                                                                                        None => theme::text_muted(),
                                                                                    };
                                                                                    let lat_text = match lat {
                                                                                        Some(ms) => format!("{ms} ms"),
                                                                                        None => "-- ms".to_string(),
                                                                                    };
                                                                                    el.child(
                                                                                        div()
                                                                                            .id(SharedString::from(format!("pane-lat-{sid}")))
                                                                                            .h(px(22.0))
                                                                                            .px(px(6.0))
                                                                                            .rounded(px(5.0))
                                                                                            .flex()
                                                                                            .items_center()
                                                                                            .text_size(px(11.0))
                                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                                            .text_color(lat_color)
                                                                                            .tooltip(tip(tr("SSH 实时往返延迟", "SSH round-trip latency")))
                                                                                            .child(lat_text),
                                                                                    )
                                                                                })
                                                                                .child({
                                                                                    let tid_m = tid_c.clone();
                                                                                    let sid_m = sid_c.clone();
                                                                                    let menu_open_here = self.pane_menu_open.as_ref().is_some_and(|(t, s)| t == &tid_m && s == &sid_m);
                                                                                    div()
                                                                                        .id(SharedString::from(format!("pane-more-{sid}")))
                                                                                        .w(px(24.0))
                                                                                        .h(px(22.0))
                                                                                        .rounded(px(5.0))
                                                                                        .bg(if menu_open_here { theme::bg_elevated() } else { theme::bg_surface() })
                                                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                                                        .active(|s| s.bg(theme::bg_active()))
                                                                                        .cursor_pointer()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .justify_center()
                                                                                        .tooltip(tip(tr("更多会话操作", "More session actions")))
                                                                                        .child(icon(Icon::Dots, 14.0, theme::text_secondary()))
                                                                                        .on_mouse_down(
                                                                                            MouseButton::Left,
                                                                                            cx.listener(move |this, _, _, cx| {
                                                                                                cx.stop_propagation();
                                                                                                if menu_open_here {
                                                                                                    this.pane_menu_open = None;
                                                                                                } else {
                                                                                                    this.pane_menu_open = Some((tid_m.clone(), sid_m.clone()));
                                                                                                }
                                                                                                cx.notify();
                                                                                            }),
                                                                                        )
                                                                                })
                                                                                .when(multi_pane, |el| {
                                                                                    let tid_det = tid_c.clone();
                                                                                    let sid_det = sid_c.clone();
                                                                                    el.child(
                                                                                        div()
                                                                                            .id(SharedString::from(format!("pane-detach-{sid}")))
                                                                                            .w(px(22.0))
                                                                                            .h(px(22.0))
                                                                                            .rounded(px(4.0))
                                                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                                                            .active(|s| s.bg(theme::bg_active()))
                                                                                            .cursor_pointer()
                                                                                            .flex()
                                                                                            .items_center()
                                                                                            .justify_center()
                                                                                            .tooltip(tip(tr("独立为新标签", "Detach to new tab")))
                                                                                            .child(icon(Icon::ExternalLink, 11.0, theme::text_muted()))
                                                                                            .on_mouse_down(
                                                                                                MouseButton::Left,
                                                                                                cx.listener(move |this, _, _, cx| {
                                                                                                    cx.stop_propagation();
                                                                                                    this.detach_pane_to_new_tab(&tid_det, &sid_det, cx);
                                                                                                }),
                                                                                            ),
                                                                                    )
                                                                                })
                                                                                .child(
                                                                                    div()
                                                                                        .id(SharedString::from(format!("pane-close-{sid}")))
                                                                                        .w(px(22.0))
                                                                                        .h(px(22.0))
                                                                                        .rounded(px(4.0))
                                                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                                                        .active(|s| s.bg(theme::bg_active()))
                                                                                        .cursor_pointer()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .justify_center()
                                                                                        .tooltip(tip(tr("关闭当前终端窗格", "Close pane")))
                                                                                        .child(icon(Icon::Close, 11.0, theme::text_muted()))
                                                                                        .on_mouse_down(
                                                                                            MouseButton::Left,
                                                                                            cx.listener(move |this, _, _, cx| {
                                                                                                cx.stop_propagation();
                                                                                                this.close_pane(&tid_c, &sid_c, cx);
                                                                                            }),
                                                                                        ),
                                                                                ),
                                                                        ),
                                                                )
                                                                .when(
                                                                    pstatus == SessionStatus::Closed || pstatus == SessionStatus::Error,
                                                                    |el| {
                                                                        let msg = perr.unwrap_or_else(|| {
                                                                            "会话已断开，可点击重新连接恢复操作。".into()
                                                                        });
                                                                        el.child(
                                                                            div()
                                                                                .px(px(12.0))
                                                                                .py(px(6.0))
                                                                                .bg(theme::bg_elevated())
                                                                                .border_b_1()
                                                                                .border_color(pstatus.color())
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_between()
                                                                                .gap(px(8.0))
                                                                                .text_size(px(ui_sm))
                                                                                .child(
                                                                                    div()
                                                                                        .text_color(pstatus.color())
                                                                                        .truncate()
                                                                                        .child(msg),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .flex()
                                                                                        .items_center()
                                                                                        .gap(px(6.0))
                                                                                        .when(has_remote_profile, |el| {
                                                                                            el.child(
                                                                                                div()
                                                                                                    .id(SharedString::from(format!("pane-banner-reauth-{sid}")))
                                                                                                    .h(px(26.0))
                                                                                                    .px(px(10.0))
                                                                                                    .rounded(px(5.0))
                                                                                                    .bg(theme::bg_base())
                                                                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                                                                    .cursor_pointer()
                                                                                                    .flex()
                                                                                                    .items_center()
                                                                                                    .text_color(theme::text_primary())
                                                                                                    .child("输入密码")
                                                                                                    .on_mouse_down(
                                                                                                        MouseButton::Left,
                                                                                                        cx.listener(move |this, _, window, cx| {
                                                                                                            this.prompt_reauth_for_pane(&sid_reauth2, window, cx);
                                                                                                        }),
                                                                                                    ),
                                                                                            )
                                                                                        })
                                                                                        .child(
                                                                                            div()
                                                                                                .id(SharedString::from(format!("pane-banner-reconn-{sid}")))
                                                                                                .h(px(26.0))
                                                                                                .px(px(10.0))
                                                                                                .rounded(px(5.0))
                                                                                                .bg(theme::accent_mint())
                                                                                                .hover(|s| s.opacity(0.9))
                                                                                                .cursor_pointer()
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                                                .text_color(theme::bg_base())
                                                                                                .child("重新连接")
                                                                                                .on_mouse_down(
                                                                                                    MouseButton::Left,
                                                                                                    cx.listener(move |this, _, _, cx| {
                                                                                                        this.reconnect_pane(&sid_reconn2, cx);
                                                                                                    }),
                                                                                                ),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                    },
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_h_0()
                                                                        .overflow_hidden()
                                                                        .child(pane_el),
                                                                )
                                                        }))
                                                        .into_any_element()
                                                }
                                            })
                                            .into_any_element(),
                                    })
                                    // Bottom Auxiliary Drawer (when aux_panel_position == "bottom")
                                    .when(self.aux_open && !aux_right, |el| {
                                        let aux_tab = self.aux_tab;
                                        let body = self.render_aux_body(
                                            focused_session_pair.clone(),
                                            window,
                                            cx,
                                        );
                                        el.child(
                                            div()
                                                .h(px(270.0))
                                                .w_full()
                                                .bg(theme::bg_surface())
                                                .border_t_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .flex_col()
                                                .child(self.render_aux_switcher(aux_tab, cx))
                                                .child(div().flex_1().min_h_0().child(body)),
                                        )
                                    }),
                            )
                            // Right Auxiliary Panel (hidden in full-screen Files/Monitor or when zoomed)
                            .when(
                                self.aux_open
                                    && aux_right
                                    && !self.pane_zoomed
                                    && !matches!(self.section, ActiveSection::Files | ActiveSection::Monitor),
                                |el| {
                                let aux_tab = self.aux_tab;
                                let body = self.render_aux_body(
                                    focused_session_pair.clone(),
                                    window,
                                    cx,
                                );
                                el.child(
                                    div()
                                        .w(px(340.0))
                                        .h_full()
                                        .bg(theme::bg_surface())
                                        .border_l_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .flex_col()
                                        .child(self.render_aux_switcher(aux_tab, cx))
                                        .child(div().flex_1().min_h_0().child(body)),
                                )
                            })
                            // Dedicated 44px Right Activity Bar (shell-rs inspired)
                            .child(render_right_activity_bar(self, cx)),
                    ),
                                ),
                        ),
            )
            // Standardized 24px Statusbar (WebDAV SyncBadge + Update + Session + GPU + RAM + Version)
            .child(render_status_bar(
                self,
                focused_status_info.as_ref(),
                active_ssh.len(),
                cx,
            ))
            // Command Palette Modal (Fixed 560x440, redesigned)
            .when(self.palette_open, |el| {
                let pq = self.palette_query.to_lowercase();
                let matches: Vec<Profile> = self
                    .profiles
                    .iter()
                    .filter(|p| {
                        pq.is_empty()
                            || p.name.to_lowercase().contains(&pq)
                            || p.host.to_lowercase().contains(&pq)
                            || p.username.to_lowercase().contains(&pq)
                            || p.group.to_lowercase().contains(&pq)
                    })
                    .take(24)
                    .cloned()
                    .collect();
                let sel_idx = self.palette_selected_idx.min(matches.len().saturating_sub(1));
                el.child(modal_backdrop_sized(
                    tr("快速打开", "Quick Open"),
                    560.0,
                    Some(440.0),
                    cx.listener(|this, _, _, cx| {
                        this.palette_open = false;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .h(px(36.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(theme::accent_mint())
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon(Icon::Search, 14.0, theme::accent_mint()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(1.0))
                                        .text_size(px(ui_fs))
                                        .when(!self.palette_query.is_empty(), |el| {
                                            el.text_color(theme::text_primary())
                                                .child(self.palette_query.clone())
                                        })
                                        .when(
                                            self.active_input == ActiveInputField::PaletteQuery,
                                            |el| el.child(input_caret()),
                                        )
                                        .when(self.palette_query.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .child(tr("输入连接名称、主机、用户名或分组…", "Type name, host, user, or group…")),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id("palette-results")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .when(matches.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .py(px(28.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(ui_sm))
                                            .text_color(theme::text_muted())
                                            .child(tr("未找到匹配的连接", "No matching connections")),
                                    )
                                })
                                .children(matches.into_iter().enumerate().map(|(idx, p)| {
                                    let prof = p.clone();
                                    let is_sel = idx == sel_idx;
                                    let proto_tag = format!("{:?}", p.protocol).to_uppercase();
                                    div()
                                        .id(SharedString::from(format!("pal-{}", p.id)))
                                        .px(px(10.0))
                                        .py(px(8.0))
                                        .rounded(px(8.0))
                                        .bg(if is_sel {
                                            theme::accent_subtle()
                                        } else {
                                            theme::bg_base()
                                        })
                                        .border_1()
                                        .border_color(if is_sel {
                                            theme::accent_mint()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.palette_open = false;
                                                this.active_input = ActiveInputField::None;
                                                this.connect_profile(prof.clone(), false, cx);
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .min_w_0()
                                                .child(os_icon_badge(OsKind::detect(&p), 18.0))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .text_size(px(ui_fs))
                                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                                .text_color(theme::text_primary())
                                                                .truncate()
                                                                .child(p.name.clone()),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.0))
                                                                .text_color(theme::text_muted())
                                                                .truncate()
                                                                .child(format!("{}@{}:{} · {}", p.username, p.host, p.port, p.group)),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(theme::bg_elevated())
                                                .text_size(px(10.0))
                                                .text_color(theme::protocol_badge_color(p.protocol))
                                                .child(proto_tag),
                                        )
                                })),
                        )
                        .child(
                            div()
                                .pt(px(6.0))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.0))
                                .text_color(theme::text_muted())
                                .child(tr("Enter 连接 · Esc 关闭", "Enter to connect · Esc to close"))
                                .child(tr("点击任意连接立即打开", "Click any host to open")),
                        ),
                ))
            })
            // Auth Prompt Modal (Fixed 420x270)
            .when_some(self.auth_prompt.as_ref(), |el, prompt| {
                let masked = "*".repeat(prompt.password.chars().count());
                el.child(modal_backdrop_sized(
                    &format!("连接 {}", prompt.profile.name),
                    420.0,
                    Some(270.0),
                    cx.listener(|this, _, _, cx| {
                        this.auth_prompt = None;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .text_xs()
                        .child(
                            div()
                                .text_color(theme::text_muted())
                                .child(format!(
                                    "{}@{}:{}",
                                    prompt.profile.username,
                                    prompt.profile.host,
                                    prompt.profile.port
                                )),
                        )
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(theme::accent_mint())
                                .child(if masked.is_empty() {
                                    "输入登录密码或私钥口令（Enter 确认）".into()
                                } else {
                                    masked
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("auth-remember-toggle")
                                        .px(px(6.0))
                                        .py(px(4.0))
                                        .rounded(px(4.0))
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .text_color(theme::text_secondary())
                                        .child(format!(
                                            "[{}] 记住密码（DPAPI 加密保存）",
                                            if prompt.remember { "✓" } else { " " }
                                        ))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(a) = this.auth_prompt.as_mut() {
                                                    a.remember = !a.remember;
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("auth-submit")
                                        .px(px(14.0))
                                        .py(px(6.0))
                                        .rounded(px(6.0))
                                        .bg(theme::accent_mint())
                                        .hover(|s| s.opacity(0.92))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::bg_base())
                                        .cursor_pointer()
                                        .child("连接服务器")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(p) = this.auth_prompt.take() {
                                                    let creds = OpenCredentials {
                                                        password: p.password.clone(),
                                                        passphrase: p.password,
                                                        remember: p.remember,
                                                        ..Default::default()
                                                    };
                                                    this.active_input = ActiveInputField::None;
                                                    this.launch_session(
                                                        Some(p.profile),
                                                        creds,
                                                        p.split,
                                                        cx,
                                                    );
                                                }
                                            }),
                                        ),
                                ),
                        ),
                ))
            })
            // Connection Editor Modal
            .when_some(self.conn_form.as_ref(), |el, form| {
                let title = if form.id.is_some() {
                    tr("编辑连接", "Edit Connection")
                } else {
                    tr("新建连接", "New Connection")
                };
                let show_user = form.protocol.password();
                let show_ssh_auth = form.protocol == Protocol::Ssh;
                let show_advanced = form.show_advanced;
                el.child(modal_backdrop_sized(
                    title,
                    560.0,
                    Some(560.0),
                    cx.listener(|this, _, _, cx| {
                        this.conn_form = None;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
                        .id("conn-form-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .text_size(px(ui_sm))
                        // Section 1: Connection Type
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_secondary())
                                        .child(tr("1. 连接类型", "1. Protocol")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(5.0))
                                        .children([
                                            (Protocol::Ssh, "SSH", "22"),
                                            (Protocol::Telnet, "Telnet", "23"),
                                            (Protocol::Ftp, "FTP", "21"),
                                            (Protocol::Ftps, "FTPS", "21"),
                                            (Protocol::FtpsImplicit, "FTPS 990", "990"),
                                            (Protocol::Rdp, "RDP", "3389"),
                                            (Protocol::Vnc, "VNC", "5900"),
                                        ]
                                        .into_iter()
                                        .map(|(proto, lbl, def_port)| {
                                            let active = form.protocol == proto;
                                            div()
                                                .id(SharedString::from(format!("proto-{lbl}")))
                                                .px(px(9.0))
                                                .py(px(4.0))
                                                .rounded(px(5.0))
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
                                                .child(lbl)
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        if let Some(f) = this.conn_form.as_mut() {
                                                            f.protocol = proto;
                                                            f.port = def_port.into();
                                                            f.field_errors.clear();
                                                            f.error = None;
                                                        }
                                                        cx.notify();
                                                    }),
                                                )
                                        })),
                                ),
                        )
                        // Section 2: Basic Info
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .pt(px(4.0))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_secondary())
                                        .child(tr("2. 基本信息", "2. Basic Info")),
                                )
                                .child(form_field_err(
                                    tr("连接名称", "Connection Name"),
                                    &form.name,
                                    self.active_input == ActiveInputField::ConnName,
                                    form.field_errors.get("name").map(|s| s.as_str()),
                                    cx.listener(|this, _, window, cx| {
                                        this.active_input = ActiveInputField::ConnName;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(8.0))
                                        .child(
                                            div().flex_1().child(form_field_err(
                                                tr("主机地址", "Host"),
                                                &form.host,
                                                self.active_input == ActiveInputField::ConnHost,
                                                form.field_errors.get("host").map(|s| s.as_str()),
                                                cx.listener(|this, _, window, cx| {
                                                    this.active_input = ActiveInputField::ConnHost;
                                                    window.focus(&this.focus_handle, cx);
                                                    cx.notify();
                                                }),
                                            )),
                                        )
                                        .child(
                                            div().w(px(110.0)).child(form_field_err(
                                                tr("端口", "Port"),
                                                &form.port,
                                                self.active_input == ActiveInputField::ConnPort,
                                                form.field_errors.get("port").map(|s| s.as_str()),
                                                cx.listener(|this, _, window, cx| {
                                                    this.active_input = ActiveInputField::ConnPort;
                                                    window.focus(&this.focus_handle, cx);
                                                    cx.notify();
                                                }),
                                            )),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(8.0))
                                        .when(show_user, |el| {
                                            el.child(
                                                div().flex_1().child(form_field_err(
                                                    tr("用户名", "Username"),
                                                    &form.username,
                                                    self.active_input == ActiveInputField::ConnUser,
                                                    form.field_errors
                                                        .get("username")
                                                        .map(|s| s.as_str()),
                                                    cx.listener(|this, _, window, cx| {
                                                        this.active_input = ActiveInputField::ConnUser;
                                                        window.focus(&this.focus_handle, cx);
                                                        cx.notify();
                                                    }),
                                                )),
                                            )
                                        })
                                        .child(
                                            div().flex_1().child(form_field_err(
                                                tr("分组", "Group"),
                                                &form.group,
                                                self.active_input == ActiveInputField::ConnGroup,
                                                None,
                                                cx.listener(|this, _, window, cx| {
                                                    this.active_input = ActiveInputField::ConnGroup;
                                                    window.focus(&this.focus_handle, cx);
                                                    cx.notify();
                                                }),
                                            )),
                                        ),
                                ),
                        )
                        // Section 3: Authentication (protocol-specific: SSH & FTP/FTPS direct password)
                        .when(show_ssh_auth || form.protocol.ftp(), |el| {
                            let pw_placeholder = if form.has_saved_password && !form.clear_saved_password {
                                tr(
                                    "登录密码（已加密保存；留空保持不变，输入新密码将覆盖）",
                                    "Password (saved encrypted; leave blank to keep or type to replace)",
                                )
                            } else {
                                tr(
                                    "登录密码（可选，保存时通过 DPAPI 加密，连接免弹窗）",
                                    "Password (optional; encrypted via DPAPI for direct login)",
                                )
                            };
                            let pw_masked = "*".repeat(form.password.chars().count());
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .pt(px(4.0))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_secondary())
                                                    .child(tr("3. 认证方式", "3. Authentication")),
                                            )
                                            .when(form.has_saved_password && !form.clear_saved_password, |el| {
                                                el.child(
                                                    div()
                                                        .id("conn-clear-pw")
                                                        .px(px(6.0))
                                                        .py(px(2.0))
                                                        .rounded(px(4.0))
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .cursor_pointer()
                                                        .text_size(px(11.0))
                                                        .text_color(theme::status_crit())
                                                        .child("清除已保存密码")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                if let Some(f) = this.conn_form.as_mut() {
                                                                    f.clear_saved_password = true;
                                                                    f.password.clear();
                                                                }
                                                                cx.notify();
                                                            }),
                                                        ),
                                                )
                                            }),
                                    )
                                    .when(show_ssh_auth, |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(12.0))
                                                .child(
                                                    div()
                                                        .id("conn-agent-toggle")
                                                        .px(px(8.0))
                                                        .py(px(4.0))
                                                        .rounded(px(5.0))
                                                        .bg(if form.ssh_agent {
                                                            theme::accent_subtle()
                                                        } else {
                                                            theme::bg_base()
                                                        })
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .cursor_pointer()
                                                        .text_color(if form.ssh_agent {
                                                            theme::accent_mint()
                                                        } else {
                                                            theme::text_primary()
                                                        })
                                                        .child(format!(
                                                            "[{}] 使用系统 SSH Agent",
                                                            if form.ssh_agent { "✓" } else { " " }
                                                        ))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                if let Some(f) = this.conn_form.as_mut() {
                                                                    f.ssh_agent = !f.ssh_agent;
                                                                    if f.ssh_agent {
                                                                        f.key_path.clear();
                                                                        f.keyboard_interactive = false;
                                                                    }
                                                                }
                                                                cx.notify();
                                                            }),
                                                        ),
                                                ),
                                        )
                                    })
                                    .when(!form.ssh_agent && !form.keyboard_interactive, |el| {
                                        el.child(form_field_err(
                                            pw_placeholder,
                                            &pw_masked,
                                            self.active_input == ActiveInputField::ConnPassword,
                                            None,
                                            cx.listener(|this, _, window, cx| {
                                                this.active_input = ActiveInputField::ConnPassword;
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            }),
                                        ))
                                    })
                                    .when(show_ssh_auth && !form.ssh_agent, |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .items_end()
                                                .gap(px(6.0))
                                                .child(
                                                    div().flex_1().child(form_field_err(
                                                        "私钥路径（留空则使用密码登录）",
                                                        &form.key_path,
                                                        self.active_input == ActiveInputField::ConnKeyPath,
                                                        None,
                                                        cx.listener(|this, _, window, cx| {
                                                            this.active_input = ActiveInputField::ConnKeyPath;
                                                            window.focus(&this.focus_handle, cx);
                                                            cx.notify();
                                                        }),
                                                    )),
                                                )
                                                .child(
                                                    div()
                                                        .id("conn-pick-key")
                                                        .h(px(30.0))
                                                        .px(px(10.0))
                                                        .rounded(px(5.0))
                                                        .bg(theme::bg_base())
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .active(|s| s.bg(theme::bg_active()))
                                                        .border_1()
                                                        .border_color(theme::border_subtle())
                                                        .flex()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .child("浏览…")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                if let Some(path) = rfd::FileDialog::new()
                                                                    .set_title("选择 SSH 私钥")
                                                                    .pick_file()
                                                                {
                                                                    if let Some(f) = this.conn_form.as_mut() {
                                                                        f.key_path =
                                                                            path.to_string_lossy().into_owned();
                                                                    }
                                                                    cx.notify();
                                                                }
                                                            }),
                                                        ),
                                                ),
                                        )
                                    }),
                            )
                        })
                        // Section 4: OS Icon & Startup Auto-Connect
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .pt(px(4.0))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .child(setting_row(
                                    tr("启动时自动连接", "Auto-connect on Startup"),
                                    div()
                                        .flex()
                                        .gap(px(6.0))
                                        .child(setting_pill(
                                            "conn-auto-on",
                                            tr("开启", "On"),
                                            form.auto_connect,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(f) = this.conn_form.as_mut() {
                                                    f.auto_connect = true;
                                                }
                                                cx.notify();
                                            }),
                                        ))
                                        .child(setting_pill(
                                            "conn-auto-off",
                                            tr("关闭", "Off"),
                                            !form.auto_connect,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(f) = this.conn_form.as_mut() {
                                                    f.auto_connect = false;
                                                }
                                                cx.notify();
                                            }),
                                        )),
                                ))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(theme::text_secondary())
                                                .child(tr("系统图标（留空或选自动将按名称/主机智能识别）", "OS Icon (auto-detected from name/host)")),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(4.0))
                                                .children(OsKind::all_selectable().iter().map(|&kind| {
                                                    let key = kind.as_key().to_string();
                                                    let active = OsKind::from_key(&form.os_icon) == kind;
                                                    setting_pill(
                                                        &format!("conn-os-{}", if key.is_empty() { "auto" } else { &key }),
                                                        kind.label(),
                                                        active,
                                                        cx.listener(move |this, _, _, cx| {
                                                            if let Some(f) = this.conn_form.as_mut() {
                                                                f.os_icon = key.clone();
                                                            }
                                                            cx.notify();
                                                        }),
                                                    )
                                                })),
                                        ),
                                ),
                        )
                        // Section 5: Collapsible Advanced Options
                        .when(show_ssh_auth || form.protocol.ftps_tls(), |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .pt(px(4.0))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                                    .child(
                                        div()
                                            .id("conn-adv-toggle")
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .cursor_pointer()
                                            .text_color(theme::text_muted())
                                            .hover(|s| s.text_color(theme::text_primary()))
                                            .child(icon(
                                                if show_advanced {
                                                    Icon::ChevronDown
                                                } else {
                                                    Icon::ChevronRight
                                                },
                                                12.0,
                                                theme::text_muted(),
                                            ))
                                            .child("高级选项")
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    if let Some(f) = this.conn_form.as_mut() {
                                                        f.show_advanced = !f.show_advanced;
                                                    }
                                                    cx.notify();
                                                }),
                                            ),
                                    )
                                    .when(show_advanced && show_ssh_auth, |el| {
                                        el.child(
                                            div()
                                                .id("conn-kbd-toggle")
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(5.0))
                                                .bg(theme::bg_base())
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .cursor_pointer()
                                                .text_color(theme::text_primary())
                                                .child(format!(
                                                    "[{}] 启用 Keyboard-Interactive 交互认证（如 2FA/OTP）",
                                                    if form.keyboard_interactive { "✓" } else { " " }
                                                ))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        if let Some(f) = this.conn_form.as_mut() {
                                                            f.keyboard_interactive = !f.keyboard_interactive;
                                                            if f.keyboard_interactive {
                                                                f.ssh_agent = false;
                                                                f.key_path.clear();
                                                            }
                                                        }
                                                        cx.notify();
                                                    }),
                                                ),
                                        )
                                    }),
                            )
                        })
                        .when_some(form.error.clone(), |el, err| {
                            el.child(
                                div()
                                    .px(px(8.0))
                                    .py(px(5.0))
                                    .rounded(px(5.0))
                                    .bg(theme::bg_base())
                                    .border_1()
                                    .border_color(theme::status_crit())
                                    .text_color(theme::status_crit())
                                    .child(err),
                            )
                        })
                        // Footer Buttons: Cancel / Save / Save & Connect
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pt(px(8.0))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme::text_muted())
                                        .child("Tab 切换字段 · Esc 取消"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .id("conn-save")
                                                .h(px(32.0))
                                                .px(px(12.0))
                                                .rounded(px(6.0))
                                                .bg(theme::bg_base())
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .active(|s| s.bg(theme::bg_active()))
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .items_center()
                                                .text_color(theme::text_primary())
                                                .cursor_pointer()
                                                .child(tr("保存", "Save"))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.save_connection_form(false, cx);
                                                    }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("conn-save-connect")
                                                .h(px(32.0))
                                                .px(px(14.0))
                                                .rounded(px(6.0))
                                                .bg(theme::accent_mint())
                                                .hover(|s| s.opacity(0.92))
                                                .active(|s| s.opacity(0.84))
                                                .flex()
                                                .items_center()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::bg_base())
                                                .cursor_pointer()
                                                .child(tr("保存并连接", "Save & Connect"))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, _, cx| {
                                                        this.save_connection_form(true, cx);
                                                    }),
                                                ),
                                        ),
                                ),
                        ),
                ))
            })
            // Settings Modal removed: Settings is now a full-page integrated workspace (ActiveSection::Settings).
            .when(false, |el| {
                let hosts = self.bridge.core.store.read().hosts;
                let auto_profiles_list = self.profiles.clone();
                let active_tab = self.settings_tab;
                el.child(modal_backdrop_sized(
                    tr("工作台设置", "Workbench Settings"),
                    640.0,
                    Some(540.0),
                    cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        cx.notify();
                    }),
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .text_size(px(ui_sm))
                        // Settings Tabs
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .gap(px(6.0))
                                .p(px(3.0))
                                .rounded(px(7.0))
                                .bg(theme::bg_base())
                                .children([
                                    (SettingsTab::Appearance, tr("外观", "Appearance")),
                                    (SettingsTab::Terminal, tr("终端", "Terminal")),
                                    (SettingsTab::Sync, tr("WebDAV 同步", "WebDAV")),
                                    (SettingsTab::About, tr("关于", "About")),
                                ]
                                .into_iter()
                                .map(|(tab, lbl)| {
                                    let is_cur = active_tab == tab;
                                    div()
                                        .id(SharedString::from(format!("stab-{lbl}")))
                                        .flex_1()
                                        .py(px(6.0))
                                        .rounded(px(5.0))
                                        .bg(if is_cur {
                                            theme::bg_elevated()
                                        } else {
                                            theme::bg_base()
                                        })
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .font_weight(if is_cur {
                                            gpui::FontWeight::SEMIBOLD
                                        } else {
                                            gpui::FontWeight::NORMAL
                                        })
                                        .text_color(if is_cur {
                                            theme::accent_mint()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .child(lbl)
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
                                .id("settings-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .pr(px(4.0))
                        // Tab 1: UI Design & Interaction Settings
                        .when(active_tab == SettingsTab::Appearance, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    // Language (Chinese / English)
                                    .child(setting_row(
                                        tr("界面语言", "Language"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "lang-zh",
                                                "简体中文",
                                                prefs.ui_language != "en",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.ui_language = "zh".into(),
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "lang-en",
                                                "English",
                                                prefs.ui_language == "en",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.ui_language = "en".into(),
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    // Theme palette (supports zzjun4ai Flat Dark & Light + JSON themes)
                                    .child(setting_row(
                                        tr("界面主题", "UI Theme"),
                                        div().flex().flex_wrap().gap(px(4.0)).children(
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
                                                    &format!("thm-{k}"),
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
                                    // Accent color
                                    .child(setting_row(
                                        tr("品牌强调色", "Accent Color"),
                                        div().flex().gap(px(6.0)).children(
                                            [
                                                ("mint", tr("薄荷绿", "Mint"), 0x6ee0b8_u32),
                                                ("blue", tr("冰川蓝", "Blue"), 0x6cb4f5_u32),
                                                ("amber", tr("琥珀金", "Amber"), 0xeab66a_u32),
                                                ("violet", tr("紫罗兰", "Violet"), 0xa78bfa_u32),
                                            ]
                                            .into_iter()
                                            .map(|(k, lbl, hex)| {
                                                let k_s = k.to_string();
                                                let active = prefs.accent_color == k;
                                                div()
                                                    .id(SharedString::from(format!("acc-{k}")))
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(5.0))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .bg(if active {
                                                        theme::bg_hover()
                                                    } else {
                                                        theme::bg_base()
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        gpui::rgb(hex).into()
                                                    } else {
                                                        theme::border_subtle()
                                                    })
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .text_color(theme::text_primary())
                                                    .child(
                                                        div()
                                                            .w(px(8.0))
                                                            .h(px(8.0))
                                                            .rounded(px(99.0))
                                                            .bg(gpui::rgb(hex)),
                                                    )
                                                    .child(lbl)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            let v = k_s.clone();
                                                            this.update_preferences(
                                                                |p| p.accent_color = v,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                            }),
                                        ),
                                    ))
                                    // UI Density
                                    .child(setting_row(
                                        tr("界面密度", "UI Density"),
                                        div().flex().gap(px(6.0)).children(
                                            [
                                                ("standard", tr("标准", "Standard")),
                                                ("compact", tr("紧凑", "Compact")),
                                            ]
                                                .into_iter()
                                                .map(|(k, lbl)| {
                                                    let k_s = k.to_string();
                                                    setting_pill(
                                                        &format!("den-{k}"),
                                                        lbl,
                                                        prefs.ui_density == k,
                                                        cx.listener(move |this, _, _, cx| {
                                                            let v = k_s.clone();
                                                            this.update_preferences(
                                                                |p| p.ui_density = v,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                                }),
                                        ),
                                    ))
                                    // UI Font Size
                                    .child(setting_row(
                                        tr("界面字号", "UI Font Size"),
                                        div().flex().gap(px(6.0)).children(
                                            [12_u8, 13, 14, 15].into_iter().map(|sz| {
                                                setting_pill(
                                                    &format!("uifs-{sz}"),
                                                    &format!("{sz} px"),
                                                    prefs.ui_font_size == sz,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.update_preferences(
                                                            |p| p.ui_font_size = sz,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    // Terminal Font Size
                                    .child(setting_row(
                                        tr("终端字号", "Terminal Font"),
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "tfs-dec",
                                                " − ",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| {
                                                            p.terminal_font_size =
                                                                p.terminal_font_size.saturating_sub(1).max(11)
                                                        },
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(
                                                div()
                                                    .w(px(52.0))
                                                    .text_center()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_primary())
                                                    .child(format!("{} px", prefs.terminal_font_size)),
                                            )
                                            .child(setting_pill(
                                                "tfs-inc",
                                                " + ",
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| {
                                                            p.terminal_font_size =
                                                                (p.terminal_font_size + 1).min(24)
                                                        },
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    // Left Icon Rail Style
                                    .child(setting_row(
                                        tr("侧边导航栏", "Navigation Rail"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "rail-icon-only",
                                                tr("仅图标（推荐）", "Icons Only"),
                                                !prefs.show_rail_labels,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.show_rail_labels = false,
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "rail-icon-label",
                                                tr("图标 + 文字", "Icons + Labels"),
                                                prefs.show_rail_labels,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.show_rail_labels = true,
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    // Auxiliary Panel Position
                                    .child(setting_row(
                                        tr("辅助区位置", "Auxiliary Panel"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "aux-right",
                                                tr("右侧辅助区", "Right Panel"),
                                                prefs.aux_panel_position != "bottom",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.aux_panel_position = "right".into(),
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "aux-bottom",
                                                tr("底部抽屉", "Bottom Drawer"),
                                                prefs.aux_panel_position == "bottom",
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.aux_panel_position = "bottom".into(),
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    // Connection Open Behavior
                                    .child(setting_row(
                                        tr("连接打开方式", "Open Connection"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "open-dbl",
                                                tr("双击 / Enter 打开", "Double-Click / Enter"),
                                                !prefs.single_click_connect,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.single_click_connect = false,
                                                        cx,
                                                    );
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "open-sgl",
                                                tr("单击直接打开", "Single-Click"),
                                                prefs.single_click_connect,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| p.single_click_connect = true,
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ))
                                    // Sidebar width info & reset
                                    .child(setting_row(
                                        tr("连接侧栏布局", "Sidebar Layout"),
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .child(if is_en() {
                                                        format!("Width {} px", prefs.sidebar_width)
                                                    } else {
                                                        format!("当前宽度 {} px", prefs.sidebar_width)
                                                    }),
                                            )
                                            .child(setting_pill(
                                                "reset-sidebar",
                                                tr("恢复默认", "Reset"),
                                                false,
                                                cx.listener(|this, _, _, cx| {
                                                    this.update_preferences(
                                                        |p| {
                                                            p.sidebar_width = 260;
                                                            p.sidebar_collapsed = false;
                                                        },
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    )),
                            )
                        })
                        // Tab 2: Terminal & Security
                        .when(active_tab == SettingsTab::Terminal, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.0))
                                    .child(setting_row(
                                        tr("默认本地 Shell", "Default Local Shell"),
                                        div().flex().gap(px(6.0)).children(
                                            [
                                                ("powershell", "PowerShell"),
                                                ("pwsh", "PowerShell 7"),
                                                ("cmd", "CMD"),
                                            ]
                                            .into_iter()
                                            .map(|(kind, lbl)| {
                                                let kind_owned = kind.to_string();
                                                setting_pill(
                                                    &format!("sh-{kind}"),
                                                    lbl,
                                                    prefs.shell == kind,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let next_shell = kind_owned.clone();
                                                        this.update_preferences(
                                                            |p| p.shell = next_shell,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("回滚缓冲行数", "Scrollback Lines"),
                                        div().flex().gap(px(6.0)).children(
                                            [1000_u32, 3000, 10000, 30000].into_iter().map(|n| {
                                                setting_pill(
                                                    &format!("sb-{n}"),
                                                    &format!("{n}"),
                                                    prefs.scrollback == n,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.update_preferences(
                                                            |p| p.scrollback = n,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(setting_row(
                                        tr("SFTP 并行传输线程", "SFTP Concurrency"),
                                        div().flex().gap(px(6.0)).children(
                                            [1_u8, 2, 4, 6, 8].into_iter().map(|n| {
                                                setting_pill(
                                                    &format!("conc-{n}"),
                                                    &format!("{n}x"),
                                                    prefs.transfer_concurrency == n,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.update_preferences(
                                                            |p| p.transfer_concurrency = n,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .pt(px(6.0))
                                            .border_t_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .child(tr("启动时自动连接", "Auto-connect on Startup")),
                                            )
                                            .when(auto_profiles_list.is_empty(), |el| {
                                                el.child(
                                                    div()
                                                        .py(px(4.0))
                                                        .text_color(theme::text_muted())
                                                        .child(tr("暂无已保存连接。", "No saved connections.")),
                                                )
                                            })
                                            .children(auto_profiles_list.into_iter().map(|p| {
                                                let pid_t = p.id.clone();
                                                let is_auto = p.auto_connect;
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .px(px(8.0))
                                                    .py(px(4.0))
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
                                                        &format!("set-auto-{pid_t}"),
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
                                    )
                                    .child(
                                        div()
                                            .pt(px(6.0))
                                            .border_t_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .child(format!("已信任 SSH 主机指纹 ({} 条)", hosts.len())),
                                            )
                                            .when(hosts.is_empty(), |el| {
                                                el.child(
                                                    div()
                                                        .py(px(8.0))
                                                        .text_color(theme::text_muted())
                                                        .child("暂无已保存的主机指纹。"),
                                                )
                                            })
                                            .children(hosts.into_iter().take(6).map(|(target, fp)| {
                                                let t_del = target.clone();
                                                let f_del = fp.clone();
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(5.0))
                                                    .bg(theme::bg_base())
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_color(theme::text_primary())
                                                            .child(format!(
                                                                "{target} · {}",
                                                                &fp[..fp.len().min(18)]
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!("fk-{target}")))
                                                            .px(px(6.0))
                                                            .py(px(2.0))
                                                            .rounded(px(4.0))
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .cursor_pointer()
                                                            .text_color(theme::status_crit())
                                                            .child("移除")
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                cx.listener(move |this, _, _, cx| {
                                                                    let _ = this
                                                                        .bridge
                                                                        .core
                                                                        .store
                                                                        .forget_host_key(&t_del, &f_del);
                                                                    cx.notify();
                                                                }),
                                                            ),
                                                    )
                                            })),
                                    ),
                            )
                        })
                        // Tab 3: WebDAV Sync
                        .when(active_tab == SettingsTab::Sync, |el| {
                            el.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_color(theme::text_muted())
                                            .child("同步文件保存在所填目录下的 AllTerm/allterm-config.json"),
                                    )
                                    .child(form_field(
                                        "WebDAV 父目录地址 (https://...)",
                                        &self.webdav_url,
                                        self.active_input == ActiveInputField::WebdavUrl,
                                        cx.listener(|this, _, window, cx| {
                                            this.active_input = ActiveInputField::WebdavUrl;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(form_field(
                                        "WebDAV 用户名",
                                        &self.webdav_user,
                                        self.active_input == ActiveInputField::WebdavUser,
                                        cx.listener(|this, _, window, cx| {
                                            this.active_input = ActiveInputField::WebdavUser;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(form_field(
                                        "WebDAV 密码 / 应用密码（留空保留已保存密码）",
                                        &"*".repeat(self.webdav_pass.chars().count()),
                                        self.active_input == ActiveInputField::WebdavPass,
                                        cx.listener(|this, _, window, cx| {
                                            this.active_input = ActiveInputField::WebdavPass;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(form_field(
                                        "端到端加密口令（留空则明文 JSON 同步）",
                                        &"*".repeat(self.webdav_e2ee_pass.chars().count()),
                                        self.active_input == ActiveInputField::WebdavE2eePass,
                                        cx.listener(|this, _, window, cx| {
                                            this.active_input = ActiveInputField::WebdavE2eePass;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(setting_row(
                                        tr("变更后自动上传（防抖 3s）", "Auto-Upload on Change"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "dav-auto-on",
                                                tr("开启", "On"),
                                                self.webdav_auto_upload,
                                                cx.listener(|this, _, _, cx| {
                                                    this.webdav_auto_upload = true;
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "dav-auto-off",
                                                tr("关闭", "Off"),
                                                !self.webdav_auto_upload,
                                                cx.listener(|this, _, _, cx| {
                                                    this.webdav_auto_upload = false;
                                                    cx.notify();
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("冲突解决策略", "Conflict Policy"),
                                        div().flex().gap(px(4.0)).children(
                                            [
                                                ("keep_both", tr("保留双方", "Keep Both")),
                                                ("local_wins", tr("本地优先", "Local Wins")),
                                                ("remote_wins", tr("远端优先", "Remote Wins")),
                                            ]
                                            .into_iter()
                                            .map(|(k, lbl)| {
                                                let k_s = k.to_string();
                                                setting_pill(
                                                    &format!("dav-pol-{k}"),
                                                    lbl,
                                                    self.webdav_conflict_policy == k,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.webdav_conflict_policy = k_s.clone();
                                                        cx.notify();
                                                    }),
                                                )
                                            }),
                                        ),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .id("dav-save-btn")
                                                    .px(px(12.0))
                                                    .py(px(6.0))
                                                    .rounded(px(6.0))
                                                    .bg(theme::bg_base())
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .cursor_pointer()
                                                    .child("保存设置")
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            let val = serde_json::json!({
                                                                "url": this.webdav_url,
                                                                "username": this.webdav_user,
                                                                "password": this.webdav_pass,
                                                                "autoUpload": this.webdav_auto_upload,
                                                                "conflictPolicy": this.webdav_conflict_policy,
                                                            });
                                                            match this.bridge.core.dav.save(&this.bridge.core.store, val) {
                                                                Ok(_) => {
                                                                    this.webdav_pass.clear();
                                                                    this.webdav_status = Some("WebDAV 设置已保存".into());
                                                                }
                                                                Err(e) => this.webdav_status = Some(e),
                                                            }
                                                            cx.notify();
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("dav-e2ee-up")
                                                    .px(px(12.0))
                                                    .py(px(6.0))
                                                    .rounded(px(5.0))
                                                    .bg(theme::accent_mint())
                                                    .hover(|s| s.opacity(0.92))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::bg_base())
                                                    .cursor_pointer()
                                                    .child(if self.webdav_e2ee_pass.is_empty() { "上传配置" } else { "加密上传" })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            let bridge = this.bridge.clone();
                                                            let pass = this.webdav_e2ee_pass.clone();
                                                            let (tx, rx) = tokio::sync::oneshot::channel();
                                                            let rt = bridge.rt.clone();
                                                            rt.spawn(async move {
                                                                let p = (!pass.is_empty()).then_some(pass.as_str());
                                                                let res = bridge.core.dav.sync_with_passphrase(bridge.core.store.clone(), "upload", p).await;
                                                                let _ = tx.send(res);
                                                            });
                                                            cx.spawn(async move |this, cx| {
                                                                if let Ok(res) = rx.await {
                                                                    let _ = this.update(cx, |app, cx| {
                                                                        app.webdav_status = Some(match res {
                                                                            Ok(v) => v["message"].as_str().unwrap_or("已同步").to_string(),
                                                                            Err(e) => e,
                                                                        });
                                                                        cx.notify();
                                                                    });
                                                                }
                                                            }).detach();
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("dav-e2ee-down")
                                                    .px(px(12.0))
                                                    .py(px(6.0))
                                                    .rounded(px(5.0))
                                                    .bg(theme::bg_base())
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .cursor_pointer()
                                                    .child("解密恢复")
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            let bridge = this.bridge.clone();
                                                            let pass = this.webdav_e2ee_pass.clone();
                                                            let (tx, rx) = tokio::sync::oneshot::channel();
                                                            let rt = bridge.rt.clone();
                                                            rt.spawn(async move {
                                                                let p = (!pass.is_empty()).then_some(pass.as_str());
                                                                let res = bridge.core.dav.sync_with_passphrase(bridge.core.store.clone(), "download", p).await;
                                                                let _ = tx.send(res);
                                                            });
                                                            cx.spawn(async move |this, cx| {
                                                                if let Ok(res) = rx.await {
                                                                    let _ = this.update(cx, |app, cx| {
                                                                        match res {
                                                                            Ok(v) => {
                                                                                app.reload_profiles();
                                                                                let restored_prefs = app.bridge.core.store.read().preferences;
                                                                                theme::apply_preferences(&restored_prefs);
                                                                                app.bridge.core.transfers.set_concurrency(restored_prefs.transfer_concurrency as usize);
                                                                                app.bridge.core.transfers.set_conflict_policy(&restored_prefs.sftp_conflict_policy);
                                                                                app.sidebar_width = restored_prefs.sidebar_width as f32;
                                                                                app.sidebar_collapsed = restored_prefs.sidebar_collapsed;
                                                                                app.files_view.update(cx, |fv, fcx| fv.sync_from_preferences(fcx));
                                                                                app.webdav_status = Some(v["message"].as_str().unwrap_or("已恢复").to_string());
                                                                            }
                                                                            Err(e) => app.webdav_status = Some(e),
                                                                        }
                                                                        cx.notify();
                                                                    });
                                                                }
                                                            }).detach();
                                                        }),
                                                    ),
                                            ),
                                    )
                                    .when_some(self.webdav_status.clone(), |el, msg| {
                                        el.child(div().text_color(theme::accent_mint()).child(msg))
                                    }),
                            )
                        })
                        // Tab 4: GitHub Selective Updates & Standardized Storage Paths
                        .when(active_tab == SettingsTab::About, |el| {
                            let paths = &self.bridge.core.paths;
                            let root_str = paths.root_dir.display().to_string();
                            let logs_str = paths.logs_dir.display().to_string();
                            el.child(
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
                                                "upd-ch-stable",
                                                "Stable",
                                                self.updater_cfg.channel == UpdateChannel::Stable,
                                                cx.listener(|this, _, _, cx| {
                                                    this.updater_cfg.channel = UpdateChannel::Stable;
                                                    let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "upd-ch-beta",
                                                "Beta",
                                                self.updater_cfg.channel == UpdateChannel::Beta,
                                                cx.listener(|this, _, _, cx| {
                                                    this.updater_cfg.channel = UpdateChannel::Beta;
                                                    let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                    cx.notify();
                                                }),
                                            )),
                                    ))
                                    .child(setting_row(
                                        tr("启动时自动检查更新", "Auto-check on Startup"),
                                        div()
                                            .flex()
                                            .gap(px(6.0))
                                            .child(setting_pill(
                                                "upd-auto-on",
                                                tr("开启", "On"),
                                                self.updater_cfg.auto_check,
                                                cx.listener(|this, _, _, cx| {
                                                    this.updater_cfg.auto_check = true;
                                                    let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                    cx.notify();
                                                }),
                                            ))
                                            .child(setting_pill(
                                                "upd-auto-off",
                                                tr("关闭", "Off"),
                                                !self.updater_cfg.auto_check,
                                                cx.listener(|this, _, _, cx| {
                                                    this.updater_cfg.auto_check = false;
                                                    let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                    cx.notify();
                                                }),
                                            )),
                                    ))
                                    .child(form_field(
                                        tr("GitHub 下载镜像前缀（可选，失败自动回退直连）", "Download Mirror Prefix (Optional)"),
                                        &self.updater_mirror_input,
                                        self.active_input == ActiveInputField::UpdaterMirror,
                                        cx.listener(|this, _, window, cx| {
                                            this.active_input = ActiveInputField::UpdaterMirror;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .id("upd-save-mirror")
                                                    .px(px(12.0))
                                                    .py(px(6.0))
                                                    .rounded(px(6.0))
                                                    .bg(theme::bg_base())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .cursor_pointer()
                                                    .child(tr("保存镜像设置", "Save Mirror"))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            let trimmed = this.updater_mirror_input.trim().to_string();
                                                            this.updater_cfg.mirror_prefix = (!trimmed.is_empty()).then_some(trimmed);
                                                            let _ = this.updater_cfg.save(&this.bridge.core.paths.updater_file());
                                                            this.update_status = Some(tr("更新设置已保存", "Updater settings saved").into());
                                                            cx.notify();
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("upd-check-now")
                                                    .px(px(12.0))
                                                    .py(px(6.0))
                                                    .rounded(px(6.0))
                                                    .bg(theme::accent_mint())
                                                    .hover(|s| s.opacity(0.92))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::bg_base())
                                                    .cursor_pointer()
                                                    .child(if self.update_checking {
                                                        tr("检查中...", "Checking...")
                                                    } else {
                                                        tr("立即检查更新", "Check for Updates")
                                                    })
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.check_for_updates(true, cx);
                                                        }),
                                                    ),
                                            ),
                                    )
                                    .when_some(self.update_status.clone(), |el, msg| {
                                        el.child(div().text_color(theme::accent_mint()).child(msg))
                                    })
                                    .child(
                                        div()
                                            .pt(px(8.0))
                                            .border_t_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.0))
                                            .text_size(px(11.0))
                                            .text_color(theme::text_muted())
                                            .child(format!("App ID: {} (v{CURRENT_VERSION})", paths.app_id))
                                            .child(format!("{} {root_str}", tr("数据目录:", "Data Dir:")))
                                            .child(format!("{} {logs_str}", tr("日志目录:", "Logs Dir:"))),
                                    ),
                            )
                        }),
                        ),
                ))
            })
            .when(self.update_dialog_open, |el| {
                el.child(render_update_dialog(self, cx))
            })
            // New Connection Group Modal (Fixed 400x200)
            .when(self.new_group_open, |el| {
                el.child(modal_backdrop_sized(
                    tr("新建连接分组", "New Connection Group"),
                    400.0,
                    Some(200.0),
                    cx.listener(|this, _, _, cx| {
                        this.new_group_open = false;
                        this.active_input = ActiveInputField::None;
                        this.input_select_all = false;
                        cx.notify();
                    }),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(form_field(
                            tr("分组名称", "Group Name"),
                            &self.new_group_name,
                            self.active_input == ActiveInputField::NewGroupName,
                            cx.listener(|this, _, window, cx| {
                                this.active_input = ActiveInputField::NewGroupName;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(setting_pill(
                                    "grp-cancel",
                                    tr("取消", "Cancel"),
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.new_group_open = false;
                                        this.active_input = ActiveInputField::None;
                                        cx.notify();
                                    }),
                                ))
                                .child(setting_pill(
                                    "grp-create",
                                    tr("创建分组", "Create Group"),
                                    true,
                                    cx.listener(|this, _, _, cx| {
                                        this.create_group(cx);
                                    }),
                                )),
                        ),
                ))
            })
            .when_some(self.tunnels_session.clone(), |el, sid| {
                el.child(modal_backdrop_sized(
                    "SSH 端口转发（监听 127.0.0.1）",
                    560.0,
                    Some(440.0),
                    cx.listener(|this, _, _, cx| {
                        this.tunnels_session = None;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
                        .id("tunnels-modal-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("tun-mode")
                                        .px(px(8.0))
                                        .py(px(4.0))
                                        .rounded(px(4.0))
                                        .bg(theme::bg_base())
                                        .border_1()
                                        .border_color(theme::accent_mint())
                                        .cursor_pointer()
                                        .child(if self.tunnel_remote {
                                            "模式: 远程转发 (-R)"
                                        } else {
                                            "模式: 本地转发 (-L)"
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.tunnel_remote = !this.tunnel_remote;
                                                cx.notify();
                                            }),
                                        ),
                                ),
                        )
                        .child(form_field(
                            "监听端口 (0 为自动分配)",
                            &self.tunnel_listen_port,
                            self.active_input == ActiveInputField::TunnelListenPort,
                            cx.listener(|this, _, window, cx| {
                                this.active_input = ActiveInputField::TunnelListenPort;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }),
                        ))
                        .child(form_field(
                            "目标主机",
                            &self.tunnel_target_host,
                            self.active_input == ActiveInputField::TunnelTargetHost,
                            cx.listener(|this, _, window, cx| {
                                this.active_input = ActiveInputField::TunnelTargetHost;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }),
                        ))
                        .child(form_field(
                            "目标端口",
                            &self.tunnel_target_port,
                            self.active_input == ActiveInputField::TunnelTargetPort,
                            cx.listener(|this, _, window, cx| {
                                this.active_input = ActiveInputField::TunnelTargetPort;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }),
                        ))
                        .child({
                            let sid_create = sid.clone();
                            div()
                                .id("tun-create")
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(theme::accent_mint())
                                .text_color(theme::bg_base())
                                .text_center()
                                .cursor_pointer()
                                .child("启动端口转发")
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let Ok(lp) = this.tunnel_listen_port.trim().parse::<u16>() else {
                                            this.tunnel_error = Some("监听端口无效".into());
                                            cx.notify();
                                            return;
                                        };
                                        let Ok(tp) = this.tunnel_target_port.trim().parse::<u16>() else {
                                            this.tunnel_error = Some("目标端口无效".into());
                                            cx.notify();
                                            return;
                                        };
                                        let rule = tunnels::Rule {
                                            id: Uuid::new_v4().to_string(),
                                            kind: if this.tunnel_remote { "remote".into() } else { "local".into() },
                                            listen_port: lp,
                                            target_host: this.tunnel_target_host.trim().into(),
                                            target_port: tp,
                                        };
                                        let bridge = this.bridge.clone();
                                        let sid_bg = sid_create.clone();
                                        let (tx, rx) = tokio::sync::oneshot::channel();
                                        let rt = bridge.rt.clone();
                                        rt.spawn(async move {
                                            let res = tunnels::create(&bridge.core.sessions, &sid_bg, rule).await;
                                            let _ = tx.send(res);
                                        });
                                        let sid_ui = sid_create.clone();
                                        cx.spawn(async move |this, cx| {
                                            if let Ok(res) = rx.await {
                                                let _ = this.update(cx, |app, cx| {
                                                    match res {
                                                        Ok(_) => app.open_tunnels(sid_ui, cx),
                                                        Err(e) => app.tunnel_error = Some(e),
                                                    }
                                                    cx.notify();
                                                });
                                            }
                                        }).detach();
                                    }),
                                )
                        })
                        .when_some(self.tunnel_error.clone(), |el, err| {
                            el.child(div().text_color(theme::status_crit()).child(err))
                        })
                        .children(self.tunnel_rules.iter().map(|r| {
                            let tid = r["id"].as_str().unwrap_or("").to_string();
                            let kind = r["kind"].as_str().unwrap_or("local");
                            let lp = r["listenPort"].as_u64().unwrap_or(0);
                            let th = r["targetHost"].as_str().unwrap_or("");
                            let tp = r["targetPort"].as_u64().unwrap_or(0);
                            let sid_rm = sid.clone();
                            let tid_rm = tid.clone();
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(theme::bg_base())
                                .child(format!("{kind} 127.0.0.1:{lp} → {th}:{tp}"))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("tun-rm-{tid}")))
                                        .cursor_pointer()
                                        .text_color(theme::status_crit())
                                        .child("停止")
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                let bridge = this.bridge.clone();
                                                let s = sid_rm.clone();
                                                let t = tid_rm.clone();
                                                let (tx, rx) = tokio::sync::oneshot::channel();
                                                let rt = bridge.rt.clone();
                                                rt.spawn(async move {
                                                    let res = tunnels::remove(&bridge.core.sessions, &s, &t).await;
                                                    let _ = tx.send(res);
                                                });
                                                let s_ui = sid_rm.clone();
                                                cx.spawn(async move |this, cx| {
                                                    if rx.await.is_ok() {
                                                        let _ = this.update(cx, |app, cx| {
                                                            app.open_tunnels(s_ui, cx);
                                                        });
                                                    }
                                                }).detach();
                                            }),
                                        ),
                                )
                        })),
                ))
            })
            // Right-Click Connection Context Menu
            .when_some(self.context_menu.clone(), |el, (pid, pos)| {
                let Some(prof) = self.profiles.iter().find(|p| p.id == pid).cloned() else {
                    return el;
                };
                let p_open = prof.clone();
                let p_split = prof.clone();
                let p_edit = prof.clone();
                let p_dup = prof.clone();
                let p_del = prof.id.clone();
                el.child(
                    div()
                        .id("ctx-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.context_menu = None;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("ctx-menu-card")
                                .absolute()
                                .left(pos.x)
                                .top(pos.y)
                                .w(px(164.0))
                                .p(px(4.0))
                                .rounded(px(8.0))
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .text_size(px(ui_sm))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(ctx_menu_item(
                                    "ctx-open",
                                    Icon::Terminal,
                                    tr("打开连接", "Connect"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        this.connect_profile(p_open.clone(), false, cx);
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "ctx-split",
                                    Icon::Split,
                                    tr("分屏打开", "Open in Split"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        this.connect_profile(p_split.clone(), true, cx);
                                    }),
                                ))
                                .child(
                                    div()
                                        .h(px(1.0))
                                        .my(px(2.0))
                                        .bg(theme::border_subtle()),
                                )
                                .child(ctx_menu_item(
                                    "ctx-edit",
                                    Icon::Edit,
                                    tr("编辑连接", "Edit"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, window, cx| {
                                        this.context_menu = None;
                                        let has_pw = this
                                            .bridge
                                            .core
                                            .store
                                            .read()
                                            .secrets
                                            .contains_key(&p_edit.id);
                                        this.conn_form = Some(ConnectionForm::from_profile(
                                            &p_edit,
                                            has_pw,
                                        ));
                                        this.active_input = ActiveInputField::ConnName;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "ctx-auto-conn",
                                    Icon::Activity,
                                    if prof.auto_connect {
                                        tr("取消启动自连", "Disable Auto-Connect")
                                    } else {
                                        tr("设为启动自连", "Auto-Connect on Startup")
                                    },
                                    theme::accent_mint(),
                                    cx.listener({
                                        let pid_ac = prof.id.clone();
                                        move |this, _, _, cx| {
                                            this.context_menu = None;
                                            this.toggle_auto_connect(&pid_ac, cx);
                                        }
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "ctx-dup",
                                    Icon::Copy,
                                    tr("复制连接", "Duplicate"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        this.duplicate_profile(&p_dup, cx);
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "ctx-del",
                                    Icon::Trash,
                                    tr("删除连接", "Delete"),
                                    theme::status_crit(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.context_menu = None;
                                        this.delete_profile(&p_del, cx);
                                    }),
                                )),
                        ),
                )
            })
            // Pane `...` Dropdown Menu (matching reference screenshot 1, all Tabler Icons)
            .when_some(self.pane_menu_open.clone(), |el, (tid, sid)| {
                let pane_opt = self
                    .tabs
                    .iter()
                    .find(|t| t.id == tid)
                    .and_then(|t| t.panes.iter().find(|p| p.session_id(cx) == sid))
                    .cloned();
                let pane_name = pane_opt.as_ref().map(|p| p.name(cx)).unwrap_or_default();
                let pid_opt = pane_opt.as_ref().and_then(|p| p.profile_id(cx));
                let prof_opt = pid_opt
                    .as_deref()
                    .and_then(|id| self.profiles.iter().find(|p| p.id == id).cloned());
                let host_ip = prof_opt
                    .as_ref()
                    .map(|p| p.host.clone())
                    .unwrap_or_default();
                let copy_id_val = pid_opt.clone().unwrap_or_else(|| sid.clone());
                let p_status = pane_opt
                    .as_ref()
                    .map(|p| p.status(cx))
                    .unwrap_or(SessionStatus::Closed);
                let p_err = pane_opt
                    .as_ref()
                    .and_then(|p| p.error_message(cx))
                    .unwrap_or_default();
                let log_body = format!(
                    "会话名称: {pane_name}\n会话 ID: {sid}\n状态: {}\n主机: {host_ip}\n{}",
                    p_status.label(),
                    if p_err.is_empty() {
                        "无错误记录".to_string()
                    } else {
                        format!("最近错误:\n{p_err}")
                    }
                );
                let tid_close = tid.clone();
                let sid_close = sid.clone();
                let tid_left = tid.clone();
                let tid_right = tid.clone();
                let tid_other = tid.clone();
                let sid_reconn = sid.clone();
                let sid_rename = sid.clone();
                let sid_sftp = sid.clone();
                let name_rename = pane_name.clone();
                let prof_dup = prof_opt.clone();
                let prof_edit = prof_opt.clone();
                let pid_loc = pid_opt.clone();
                let zoomed = self.pane_zoomed;

                el.child(
                    div()
                        .id("pane-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.pane_menu_open = None;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("pane-menu-card")
                                .absolute()
                                .top(px(74.0))
                                .right(px(58.0))
                                .w(px(210.0))
                                .p(px(6.0))
                                .rounded(px(8.0))
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .text_size(px(ui_sm))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(ctx_menu_item(
                                    "pm-rename",
                                    Icon::Edit,
                                    tr("重命名标签...", "Rename Tab..."),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, window, cx| {
                                        this.pane_menu_open = None;
                                        this.rename_tab_modal =
                                            Some((sid_rename.clone(), name_rename.clone()));
                                        this.active_input = ActiveInputField::RenameTab;
                                        this.input_select_all = true;
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-dup",
                                    Icon::CopyPlus,
                                    tr("复制会话", "Duplicate Session"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        if let Some(p) = prof_dup.clone() {
                                            this.connect_profile(p, false, cx);
                                        } else {
                                            this.launch_session(
                                                None,
                                                OpenCredentials::default(),
                                                false,
                                                cx,
                                            );
                                        }
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-sftp",
                                    Icon::Folder,
                                    tr("打开 SFTP", "Open SFTP"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.section = ActiveSection::Files;
                                        this.aux_open = false;
                                        this.files_view.update(cx, |fv, fcx| {
                                            fv.load_dir(sid_sftp.clone(), ".".into(), fcx);
                                            fv.refresh_jobs(fcx);
                                        });
                                        cx.notify();
                                    }),
                                ))
                                .when(!host_ip.is_empty(), |el| {
                                    el.child(ctx_menu_item(
                                        "pm-copy-ip",
                                        Icon::Copy,
                                        tr("复制 IP", "Copy IP"),
                                        theme::text_primary(),
                                        cx.listener(move |this, _, _, cx| {
                                            this.pane_menu_open = None;
                                            this.copy_text_with_toast(
                                                &host_ip,
                                                tr("已复制主机地址", "Copied host address"),
                                                cx,
                                            );
                                        }),
                                    ))
                                })
                                .child(ctx_menu_item(
                                    "pm-copy-id",
                                    Icon::Copy,
                                    tr("复制 ID", "Copy ID"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.copy_text_with_toast(
                                            &copy_id_val,
                                            tr("已复制 ID", "Copied ID"),
                                            cx,
                                        );
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-reconn",
                                    Icon::Refresh,
                                    tr("重新连接", "Reconnect"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.reconnect_pane(&sid_reconn, cx);
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-log",
                                    Icon::FileText,
                                    tr("连接日志", "Connection Log"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.session_log_modal =
                                            Some((pane_name.clone(), log_body.clone()));
                                        cx.notify();
                                    }),
                                ))
                                .when_some(prof_edit, |el, pe| {
                                    el.child(ctx_menu_item(
                                        "pm-edit",
                                        Icon::Edit,
                                        tr("编辑主机...", "Edit Host..."),
                                        theme::text_primary(),
                                        cx.listener(move |this, _, window, cx| {
                                            this.pane_menu_open = None;
                                            let has_pw = this
                                                .bridge
                                                .core
                                                .store
                                                .inspect(|c| c.secrets.contains_key(&pe.id));
                                            this.conn_form =
                                                Some(ConnectionForm::from_profile(&pe, has_pw));
                                            this.active_input = ActiveInputField::ConnName;
                                            window.focus(&this.focus_handle, cx);
                                            cx.notify();
                                        }),
                                    ))
                                })
                                .when_some(pid_loc, |el, pid| {
                                    el.child(ctx_menu_item(
                                        "pm-locate",
                                        Icon::Target,
                                        tr("在主机列表中定位", "Locate in Host List"),
                                        theme::text_primary(),
                                        cx.listener(move |this, _, _, cx| {
                                            this.pane_menu_open = None;
                                            this.locate_profile_in_sidebar(&pid, cx);
                                        }),
                                    ))
                                })
                                .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                                .child(ctx_menu_item(
                                    "pm-close",
                                    Icon::Close,
                                    tr("关闭", "Close"),
                                    theme::text_primary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.close_pane(&tid_close, &sid_close, cx);
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-close-left",
                                    Icon::Close,
                                    tr("关闭左侧", "Close to the Left"),
                                    theme::text_secondary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.close_tabs_left(&tid_left, cx);
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-close-right",
                                    Icon::Close,
                                    tr("关闭右侧", "Close to the Right"),
                                    theme::text_secondary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.close_tabs_right(&tid_right, cx);
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-close-other",
                                    Icon::Close,
                                    tr("关闭其他", "Close Others"),
                                    theme::text_secondary(),
                                    cx.listener(move |this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.close_other_tabs(&tid_other, cx);
                                    }),
                                ))
                                .child(ctx_menu_item(
                                    "pm-close-all",
                                    Icon::Trash,
                                    tr("关闭全部", "Close All"),
                                    theme::status_crit(),
                                    cx.listener(|this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.close_all_tabs(cx);
                                    }),
                                ))
                                .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                                .child(ctx_menu_item(
                                    "pm-zoom",
                                    if zoomed {
                                        Icon::Minimize
                                    } else {
                                        Icon::Maximize
                                    },
                                    if zoomed {
                                        tr("还原视图", "Restore Pane")
                                    } else {
                                        tr("放大", "Zoom Pane")
                                    },
                                    theme::accent_mint(),
                                    cx.listener(|this, _, _, cx| {
                                        this.pane_menu_open = None;
                                        this.pane_zoomed = !this.pane_zoomed;
                                        cx.notify();
                                    }),
                                )),
                        ),
                )
            })
            // Unified Host-Key Fingerprint Confirm Modal (Fixed 480x270)
            .when_some(self.confirm_prompt.as_ref(), |el, cp| {
                el.child(modal_backdrop_sized(
                    &cp.title,
                    480.0,
                    Some(270.0),
                    cx.listener(|this, _, _, cx| {
                        if let Some(mut c) = this.confirm_prompt.take() {
                            if let Some(tx) = c.reply.take() {
                                let _ = tx.send(false);
                            }
                        }
                        cx.notify();
                    }),
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .text_size(px(ui_sm))
                                        .text_color(theme::status_warn())
                                        .child(icon(Icon::Shield, 16.0, theme::status_warn()))
                                        .child(tr("请核对以下服务器主机指纹：", "Please verify the server host fingerprint:")),
                                )
                                .child(
                                    div()
                                        .p(px(10.0))
                                        .rounded(px(6.0))
                                        .bg(theme::bg_base())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .text_size(px(12.0))
                                        .text_color(theme::text_primary())
                                        .child(cp.message.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("confirm-cancel")
                                        .h(px(32.0))
                                        .px(px(14.0))
                                        .rounded(px(6.0))
                                        .bg(theme::bg_base())
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .text_size(px(ui_sm))
                                        .text_color(theme::text_secondary())
                                        .child(tr("取消", "Cancel"))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(mut c) = this.confirm_prompt.take() {
                                                    if let Some(tx) = c.reply.take() {
                                                        let _ = tx.send(false);
                                                    }
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("confirm-accept")
                                        .h(px(32.0))
                                        .px(px(14.0))
                                        .rounded(px(6.0))
                                        .bg(theme::accent_mint())
                                        .hover(|s| s.opacity(0.9))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_size(px(ui_sm))
                                        .text_color(theme::bg_base())
                                        .child(tr("信任并连接", "Trust & Connect"))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(mut c) = this.confirm_prompt.take() {
                                                    if let Some(tx) = c.reply.take() {
                                                        let _ = tx.send(true);
                                                    }
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                ),
                        ),
                ))
            })
            // Split Pane Device Picker Modal (Fixed 440x440)
            .when(self.split_picker_open, |el| {
                let profiles_snap = self.profiles.clone();
                let local_shells_snap = self.local_shells.clone();
                let status_snap = profile_statuses.clone();
                el.child(modal_backdrop_sized(
                    tr("选择分屏设备", "Choose Device to Split"),
                    440.0,
                    Some(440.0),
                    cx.listener(|this, _, _, cx| {
                        this.split_picker_open = false;
                        cx.notify();
                    }),
                    div()
                        .id("split-picker-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_muted())
                                .child(tr("远程连接", "Remote Connections")),
                        )
                        .when(profiles_snap.is_empty(), |el| {
                            el.child(
                                div()
                                    .p(px(10.0))
                                    .rounded(px(6.0))
                                    .bg(theme::bg_base())
                                    .text_xs()
                                    .text_color(theme::text_muted())
                                    .child(tr("暂无已保存的远程连接", "No saved remote connections")),
                            )
                        })
                        .children(profiles_snap.into_iter().map(|prof| {
                            let prof_go = prof.clone();
                            let live_status = status_snap.get(&prof.id).copied();
                            let dot_color = live_status
                                .map(|s| s.color())
                                .unwrap_or_else(theme::text_muted);
                            let sub = if prof.protocol == Protocol::Serial {
                                "Serial".to_string()
                            } else {
                                format!("{}@{}:{}", prof.username, prof.host, prof.port)
                            };
                            div()
                                .id(SharedString::from(format!("split-prof-{}", prof.id)))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .min_w_0()
                                        .child(os_icon_badge(OsKind::detect(&prof), 16.0))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .truncate()
                                                        .child(prof.name),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme::text_muted())
                                                        .truncate()
                                                        .child(sub),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(7.0))
                                        .h(px(7.0))
                                        .rounded_full()
                                        .flex_shrink_0()
                                        .bg(dot_color),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.split_picker_open = false;
                                        this.sidebar_host_focused = false;
                                        this.connect_profile(prof_go.clone(), true, cx);
                                    }),
                                )
                        }))
                        .child(
                            div()
                                .pt(px(6.0))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_muted())
                                .child(tr("本地终端", "Local Shells")),
                        )
                        .children(local_shells_snap.into_iter().map(|sh| {
                            let sh_id = sh.id.clone();
                            let sh_label = sh.name.clone();
                            let sh_spec = sh.clone();
                            div()
                                .id(SharedString::from(format!("split-local-{sh_id}")))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon(Icon::Terminal, 14.0, theme::accent_mint()))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(sh_label),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.split_picker_open = false;
                                        this.sidebar_host_focused = false;
                                        let creds = OpenCredentials {
                                            local_shell: Some(sh_spec.clone()),
                                            ..Default::default()
                                        };
                                        this.launch_session(None, creds, true, cx);
                                    }),
                                )
                        })),
                ))
            })
            // Rename Tab Modal (Fixed 420x200)
            .when_some(self.rename_tab_modal.as_ref(), |el, (_, cur_name)| {
                el.child(modal_backdrop_sized(
                    tr("重命名标签", "Rename Tab"),
                    420.0,
                    Some(200.0),
                    cx.listener(|this, _, _, cx| {
                        this.rename_tab_modal = None;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .gap(px(10.0))
                        .child(form_field(
                            tr("新标签名称", "New Tab Name"),
                            cur_name,
                            self.active_input == ActiveInputField::RenameTab,
                            cx.listener(|this, _, window, cx| {
                                this.active_input = ActiveInputField::RenameTab;
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(setting_pill(
                                    "rename-tab-save",
                                    tr("保存", "Save"),
                                    true,
                                    cx.listener(|this, _, _, cx| {
                                        this.apply_rename_tab(cx);
                                    }),
                                )),
                        ),
                ))
            })
            // Session Connection Log Modal (Fixed 520x360)
            .when_some(self.session_log_modal.clone(), |el, (title, body)| {
                el.child(modal_backdrop_sized(
                    &format!("连接日志 · {title}"),
                    520.0,
                    Some(360.0),
                    cx.listener(|this, _, _, cx| {
                        this.session_log_modal = None;
                        cx.notify();
                    }),
                    div()
                        .id("session-log-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(10.0))
                        .rounded(px(6.0))
                        .bg(theme::bg_base())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .text_size(px(12.0))
                        .text_color(theme::text_primary())
                        .child(body),
                ))
            })
            // Auto-Dismiss Toast Notification
            .when_some(self.toast_message.clone(), |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .right(px(16.0))
                        .bottom(px(40.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::accent_mint())
                        .text_size(px(ui_sm))
                        .text_color(theme::text_primary())
                        .child(msg),
                )
            })
            .when(editor_open, |el| {
                let fv = self.files_view.clone();
                let modal = fv.update(cx, |f_view, f_cx| {
                    render_remote_editor_modal(f_view, window, f_cx).map(|m| m.into_any_element())
                });
                match modal {
                    Some(m) => el.child(m),
                    None => el,
                }
            })
    }
}
