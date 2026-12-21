use crate::bridge::AppBridge;
use crate::files_view::{render_files_panel, render_remote_editor_modal, FilesView};
use crate::i18n::{is_en, tr};
use crate::icons::{icon, Icon};
use crate::monitor_view::{render_compact_monitor_panel, render_monitor_panel, MonitorView};
use crate::rdp::RdpPaneView;
use crate::terminal::{OpenCredentials, SessionStatus, TerminalPaneView};
use crate::theme;
use crate::tooltip::{tip, tip_key};
use crate::vnc::VncPaneView;
use allterm_core::store::{connection_chain, encrypt, Preferences, Profile, Protocol};
use allterm_core::tunnels;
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
    Monitor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Terminal,
    Sync,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxTab {
    Files,
    Monitor,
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

    pub fn focus_pane(&self, window: &mut Window, cx: &mut gpui::App) {
        if let Self::Terminal(e) = self {
            let fh = e.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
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
    pub tabs: Vec<TabGroup>,
    pub active_tab: Option<String>,
    pub focused_pane: Option<String>,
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
    pub collapsed_groups: HashSet<String>,
    pub recent_profile_ids: Vec<String>,
    pub sidebar_width: f32,
    pub sidebar_collapsed: bool,
    pub resizing_sidebar: bool,
    pub context_menu: Option<(String, Point<Pixels>)>,
    pub auth_prompt: Option<AuthPrompt>,
    pub conn_form: Option<ConnectionForm>,
    pub active_input: ActiveInputField,
    pub global_error: Option<String>,
    pub toast_message: Option<String>,
    pub webdav_url: String,
    pub webdav_user: String,
    pub webdav_pass: String,
    pub webdav_e2ee_pass: String,
    pub webdav_status: Option<String>,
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
        let dav_cfg = cfg.webdav;
        let prefs = cfg.preferences;
        theme::apply_preferences(&prefs);
        bridge
            .core
            .transfers
            .set_concurrency(prefs.transfer_concurrency as usize);
        let monitor_view = cx.new(|_| MonitorView::new(bridge.clone()));
        let files_view = cx.new(|cx| FilesView::new(bridge.clone(), cx));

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
                    let (auto_poll, collecting, selected) = {
                        let mv = app.monitor_view.read(cx);
                        (mv.auto_poll, mv.collecting, mv.selected_server_id.clone())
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

        Self {
            bridge,
            focus_handle: cx.focus_handle(),
            section: ActiveSection::Workspace,
            profiles,
            tabs: Vec::new(),
            active_tab: None,
            focused_pane: None,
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
            collapsed_groups: HashSet::new(),
            recent_profile_ids: Vec::new(),
            sidebar_width: prefs.sidebar_width as f32,
            sidebar_collapsed: prefs.sidebar_collapsed,
            resizing_sidebar: false,
            context_menu: None,
            auth_prompt: None,
            conn_form: None,
            active_input: ActiveInputField::None,
            global_error: None,
            toast_message: None,
            webdav_url: dav_cfg.as_ref().map(|d| d.url.clone()).unwrap_or_default(),
            webdav_user: dav_cfg.as_ref().map(|d| d.username.clone()).unwrap_or_default(),
            webdav_pass: String::new(),
            webdav_e2ee_pass: String::new(),
            webdav_status: None,
            tunnels_session: None,
            tunnel_rules: Vec::new(),
            tunnel_listen_port: "0".into(),
            tunnel_target_host: "127.0.0.1".into(),
            tunnel_target_port: "80".into(),
            tunnel_remote: false,
            tunnel_error: None,
        }
    }

    pub fn reload_profiles(&mut self) {
        self.profiles = self.bridge.core.store.read().profiles;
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
                    self.sidebar_width = valid.sidebar_width as f32;
                    self.sidebar_collapsed = valid.sidebar_collapsed;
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
                self.show_toast(format!("已删除连接：{name}"), cx);
            }
            Err(e) => {
                self.global_error = Some(e);
                cx.notify();
            }
        }
    }

    fn active_ssh_monitor_target(&self, cx: &gpui::App) -> Option<(String, String, String)> {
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

    pub fn open_aux_panel(&mut self, tab: AuxTab, cx: &mut Context<Self>) {
        if self.aux_open && self.aux_tab == tab {
            self.aux_open = false;
        } else {
            self.aux_open = true;
            self.aux_tab = tab;
            if tab == AuxTab::Monitor {
                if let Some((pid, sid, _)) = self.active_ssh_monitor_target(cx) {
                    let has_data = self.bridge.core.monitor.latest(&pid).is_some();
                    if !has_data {
                        self.monitor_view.update(cx, |mv, mcx| {
                            mv.trigger_collect(pid, Some(sid), mcx);
                        });
                    }
                }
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
        div()
            .h(px(34.0))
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
                    .gap(px(4.0))
                    .p(px(2.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_base())
                    .children([
                        (
                            AuxTab::Files,
                            Icon::Folder,
                            tr("文件", "Files"),
                            tr("远程文件传输与管理", "Remote file transfer & management"),
                        ),
                        (
                            AuxTab::Monitor,
                            Icon::Activity,
                            tr("资源", "Monitor"),
                            tr("实时 GPU / 内存 / CPU 监控", "Live GPU / Memory / CPU monitor"),
                        ),
                    ]
                    .into_iter()
                    .map(|(tab, ic, lbl, tip_str)| {
                        let active = active_tab == tab;
                        div()
                            .id(SharedString::from(format!("aux-tab-{lbl}")))
                            .h(px(24.0))
                            .px(px(10.0))
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .bg(if active {
                                theme::bg_elevated()
                            } else {
                                theme::bg_base()
                            })
                            .hover(|s| s.bg(theme::bg_hover()))
                            .text_size(px(12.0))
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if active {
                                theme::accent_mint()
                            } else {
                                theme::text_muted()
                            })
                            .tooltip(tip(tip_str))
                            .child(icon(
                                ic,
                                12.0,
                                if active {
                                    theme::accent_mint()
                                } else {
                                    theme::text_muted()
                                },
                            ))
                            .child(lbl)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.aux_tab = tab;
                                    if tab == AuxTab::Monitor {
                                        if let Some((pid, sid, _)) =
                                            this.active_ssh_monitor_target(cx)
                                        {
                                            if this.bridge.core.monitor.latest(&pid).is_none() {
                                                this.monitor_view.update(cx, |mv, mcx| {
                                                    mv.trigger_collect(pid, Some(sid), mcx);
                                                });
                                            }
                                        }
                                    }
                                    cx.notify();
                                }),
                            )
                    })),
            )
            .child(
                div()
                    .id("aux-panel-close")
                    .w(px(24.0))
                    .h(px(24.0))
                    .rounded(px(5.0))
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
                            let _ = app_for_pin.update(app_cx, |app, acx| {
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
                            let _ = app_for_pin.update(app_cx, |app, acx| {
                                if app.pinned_monitor_target.is_some() {
                                    app.pinned_monitor_target = None;
                                } else {
                                    app.pinned_monitor_target = target_for_pin.clone();
                                }
                                acx.notify();
                            });
                        },
                        move |pid_opt, _, app_cx| {
                            let _ = app_for_full.update(app_cx, |app, acx| {
                                app.section = ActiveSection::Monitor;
                                if let Some(pid) = pid_opt.clone() {
                                    app.monitor_view.update(acx, |mv, _| {
                                        mv.selected_server_id = Some(pid);
                                    });
                                }
                                acx.notify();
                            });
                        },
                        window,
                        m_cx,
                    )
                    .into_any_element()
                })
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
            _ => PaneItem::Terminal(cx.new(move |cx| {
                TerminalPaneView::new(sid_clone, profile, scrollback, creds, bridge, cx)
            })),
        };

        if split {
            if let Some(active_id) = &self.active_tab {
                if let Some(tab) = self.tabs.iter_mut().find(|t| &t.id == active_id) {
                    if tab.panes.len() < 3 {
                        tab.panes.push(pane);
                        self.focused_pane = Some(sid);
                        self.section = ActiveSection::Workspace;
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
        self.focused_pane = Some(sid);
        self.section = ActiveSection::Workspace;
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        if ks.modifiers.control && ks.key.eq_ignore_ascii_case("k") && !ks.modifiers.shift {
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
        if ks.modifiers.control && ks.key.eq_ignore_ascii_case("b") && !ks.modifiers.shift {
            let next_collapsed = !self.sidebar_collapsed;
            self.update_preferences(|p| p.sidebar_collapsed = next_collapsed, cx);
            return;
        }
        if ks.modifiers.control && ks.key == "," {
            self.settings_open = !self.settings_open;
            self.context_menu = None;
            cx.notify();
            return;
        }
        if ks.modifiers.control && ks.modifiers.shift && ks.key.eq_ignore_ascii_case("t") {
            self.launch_session(None, OpenCredentials::default(), false, cx);
            return;
        }

        if ks.key == "escape" {
            self.palette_open = false;
            self.auth_prompt = None;
            self.conn_form = None;
            self.settings_open = false;
            self.tunnels_session = None;
            self.context_menu = None;
            self.active_input = ActiveInputField::None;
            cx.notify();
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
            if ks.key == "enter" {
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
                ActiveInputField::PaletteQuery => {
                    let pq = self.palette_query.to_lowercase();
                    if let Some(prof) = self
                        .profiles
                        .iter()
                        .find(|p| {
                            pq.is_empty()
                                || p.name.to_lowercase().contains(&pq)
                                || p.host.to_lowercase().contains(&pq)
                                || p.username.to_lowercase().contains(&pq)
                                || p.group.to_lowercase().contains(&pq)
                        })
                        .cloned()
                    {
                        self.palette_open = false;
                        self.active_input = ActiveInputField::None;
                        self.connect_profile(prof, false, cx);
                    }
                }
                _ => {}
            }
            return;
        }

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
            ActiveInputField::None => None,
        };

        if let Some(buf) = target {
            if ks.key == "backspace" {
                buf.pop();
                cx.notify();
            } else if let Some(ch) = &ks.key_char {
                buf.push_str(ch);
                cx.notify();
            }
        }
    }
}

impl Render for AllTermApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active_ssh = self.collect_active_ssh_sessions(cx);
        let editor_open = self.files_view.read(cx).editor.is_some();
        let any_modal = self.palette_open
            || self.settings_open
            || self.auth_prompt.is_some()
            || self.conn_form.is_some()
            || self.tunnels_session.is_some()
            || editor_open
            || self.section == ActiveSection::Monitor;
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

        let prefs = self.bridge.core.store.read().preferences;
        theme::apply_preferences(&prefs);
        let local_label = match prefs.shell.as_str() {
            "pwsh" => "PowerShell 7",
            "cmd" => "Command Prompt",
            _ => "PowerShell",
        };
        let ui_fs = theme::ui_font_px();
        let ui_sm = theme::ui_font_sm_px();
        let rail_w = if prefs.show_rail_labels { 58.0 } else { 48.0 };
        let single_click_open = prefs.single_click_connect;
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
            // Custom Frameless Titlebar / Topbar (native WindowControlArea hit-testing)
            .child({
                let is_maximized = window.is_maximized();
                let mut close_hover: gpui::Hsla = gpui::rgb(0xd14d52).into();
                close_hover.a = 0.9;
                div()
                    .id("custom-titlebar")
                    .h(px(40.0))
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
                                gpui::img(LOGO.get_or_init(|| Arc::new(gpui::Image::from_bytes(
                                    gpui::ImageFormat::Png,
                                    include_bytes!("../../../assets/logo-0.3.0.png").to_vec(),
                                ))).clone()).w(px(22.0)).h(px(22.0))
                            })
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(theme::text_primary())
                                    .child("AllTerm"),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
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
                                    .py(px(5.0))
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
                                            .px(px(5.0))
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
                                    .child(match self.section {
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
                                    .hover(move |s| {
                                        s.bg(close_hover).text_color(gpui::rgb(0xffffff))
                                    })
                                    .window_control_area(gpui::WindowControlArea::Close)
                                    .child("✕"),
                            ),
                    )
            })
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
                                .rounded(px(4.0))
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
            // Workbench Body
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    // Left Icon Navigation Rail
                    .child(
                        div()
                            .w(px(rail_w))
                            .h_full()
                            .bg(theme::bg_surface())
                            .border_r_1()
                            .border_color(theme::border_subtle())
                            .py(px(8.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(6.0))
                            .child(rail_icon_btn(
                                "workspace",
                                Icon::Terminal,
                                tr("终端", "Shell"),
                                tr("终端工作台", "Terminal Workbench"),
                                None,
                                self.section == ActiveSection::Workspace,
                                prefs.show_rail_labels,
                                cx.listener(|this, _, _, cx| {
                                    this.context_menu = None;
                                    this.section = ActiveSection::Workspace;
                                    cx.notify();
                                }),
                            ))
                            .child(rail_icon_btn(
                                "monitor",
                                Icon::Activity,
                                tr("监控", "Monitor"),
                                tr("全屏服务器资源监控", "Full Server Monitor"),
                                None,
                                self.section == ActiveSection::Monitor,
                                prefs.show_rail_labels,
                                cx.listener(|this, _, _, cx| {
                                    this.context_menu = None;
                                    this.section = ActiveSection::Monitor;
                                    cx.notify();
                                }),
                            ))
                            .child(rail_icon_btn(
                                "files",
                                Icon::Folder,
                                tr("文件", "Files"),
                                tr("右侧文件传输与管理", "Remote Files Panel"),
                                None,
                                self.aux_open && self.aux_tab == AuxTab::Files,
                                prefs.show_rail_labels,
                                cx.listener(|this, _, _, cx| {
                                    this.context_menu = None;
                                    this.open_aux_panel(AuxTab::Files, cx);
                                }),
                            ))
                            .child(rail_icon_btn(
                                "quick-monitor",
                                Icon::Server,
                                tr("资源", "Stats"),
                                tr(
                                    "右侧实时资源摘要（GPU / 内存 / CPU）",
                                    "Live Resource Panel (GPU / Mem / CPU)",
                                ),
                                None,
                                self.aux_open && self.aux_tab == AuxTab::Monitor,
                                prefs.show_rail_labels,
                                cx.listener(|this, _, _, cx| {
                                    this.context_menu = None;
                                    this.open_aux_panel(AuxTab::Monitor, cx);
                                }),
                            ))
                            .child(
                                div()
                                    .w(px(24.0))
                                    .h(px(1.0))
                                    .my(px(4.0))
                                    .bg(theme::border_subtle()),
                            )
                            .child(rail_icon_btn(
                                "sidebar-toggle",
                                Icon::PanelLeft,
                                tr("侧栏", "Sidebar"),
                                tr("折叠或展开连接侧栏", "Toggle Connection Sidebar"),
                                Some("Ctrl+B"),
                                !self.sidebar_collapsed,
                                prefs.show_rail_labels,
                                cx.listener(|this, _, _, cx| {
                                    this.context_menu = None;
                                    let next = !this.sidebar_collapsed;
                                    this.update_preferences(|p| p.sidebar_collapsed = next, cx);
                                }),
                            ))
                            .child(div().flex_1())
                            .child(rail_icon_btn(
                                "settings",
                                Icon::Settings,
                                tr("设置", "Settings"),
                                tr("工作台与界面设置", "Workbench & UI Settings"),
                                Some("Ctrl+,"),
                                self.settings_open,
                                prefs.show_rail_labels,
                                cx.listener(|this, _, _, cx| {
                                    this.context_menu = None;
                                    this.settings_open = !this.settings_open;
                                    cx.notify();
                                }),
                            )),
                    )
                    // Collapsible & Resizable Connection Sidebar
                    .when(!self.sidebar_collapsed, |el| {
                        el.child(
                            div()
                                .w(px(self.sidebar_width))
                                .h_full()
                                .bg(theme::bg_surface())
                                .flex()
                                .flex_col()
                                .p(px(theme::pad_md()))
                                .gap(px(8.0))
                                // Sidebar Header
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(px(ui_fs))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(theme::text_primary())
                                                        .child(tr("连接", "Connections")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(ui_sm))
                                                        .text_color(theme::text_muted())
                                                        .child(format!("({})", self.profiles.len())),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("btn-new-conn")
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(5.0))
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
                                                        window.focus(&this.focus_handle, cx);
                                                        cx.notify();
                                                    }),
                                                ),
                                        ),
                                )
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
                                                .child(
                                                    div()
                                                        .text_size(px(ui_sm))
                                                        .truncate()
                                                        .text_color(if self.sidebar_query.is_empty() {
                                                            theme::text_muted()
                                                        } else {
                                                            theme::text_primary()
                                                        })
                                                        .child(if self.sidebar_query.is_empty() {
                                                            tr(
                                                                "按名称、主机、用户或分组筛选…",
                                                                "Filter by name, host, user, or group…",
                                                            )
                                                            .to_string()
                                                        } else {
                                                            self.sidebar_query.clone()
                                                        }),
                                                ),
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
                                                            this.sidebar_query.clear();
                                                            cx.notify();
                                                        }),
                                                    ),
                                            )
                                        }),
                                )
                                // Unambiguous Local Terminal Action Button
                                .child(
                                    div()
                                        .id("btn-local-shell")
                                        .h(px(theme::row_height()))
                                        .px(px(10.0))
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
                                            cx.listener(|this, _, _, cx| {
                                                this.context_menu = None;
                                                this.launch_session(
                                                    None,
                                                    OpenCredentials::default(),
                                                    false,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .child(icon(Icon::Terminal, 14.0, theme::accent_mint()))
                                                .child(
                                                    div()
                                                        .text_size(px(ui_fs))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .child(if is_en() {
                                                            format!("Open Local {local_label}")
                                                        } else {
                                                            format!("打开本地 {local_label}")
                                                        }),
                                                ),
                                        )
                                        .child(icon(Icon::Plus, 13.0, theme::text_muted())),
                                )
                                // Connection Groups & Items
                                .child(
                                    div()
                                        .id("sidebar-list")
                                        .flex_1()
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
                                                        let proto_col = theme::protocol_badge_color(p.protocol);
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
                                                            .px(px(8.0))
                                                            .py(px(if theme::is_compact() { 5.0 } else { 7.0 }))
                                                            .rounded(px(6.0))
                                                            .bg(if is_selected {
                                                                theme::bg_elevated()
                                                            } else {
                                                                theme::bg_surface()
                                                            })
                                                            .border_l_2()
                                                            .border_color(if is_selected {
                                                                theme::accent_mint()
                                                            } else {
                                                                theme::bg_surface()
                                                            })
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .active(|s| s.bg(theme::bg_active()))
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
                                                                    window.focus(&this.focus_handle, cx);
                                                                    if single_click_open || ev.click_count >= 2 {
                                                                        this.connect_profile(
                                                                            prof_conn.clone(),
                                                                            false,
                                                                            cx,
                                                                        );
                                                                    } else {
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
                                                                            .child(
                                                                                div()
                                                                                    .w(px(7.0))
                                                                                    .h(px(7.0))
                                                                                    .rounded(px(99.0))
                                                                                    .flex_shrink_0()
                                                                                    .bg(if is_connected {
                                                                                        theme::status_ok()
                                                                                    } else {
                                                                                        proto_col
                                                                                    }),
                                                                            )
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
                                                                            ),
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
                                // Sidebar Footer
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
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.0))
                                                .child(icon(Icon::Shield, 12.0, theme::text_muted()))
                                                .child(tr("DPAPI 加密保存", "DPAPI Encrypted")),
                                        )
                                        .child(if single_click_open {
                                            tr("单击打开", "Single-click open")
                                        } else {
                                            tr("双击打开 · 右键更多", "Double-click · Right-click")
                                        }),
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
                                                            let _ = app_for_open.update(m_cx, |app, app_cx| {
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
                                            // TabBar
                                            .child(
                                                div()
                                                    .h(px(if theme::is_compact() { 34.0 } else { 38.0 }))
                                                    .px(px(8.0))
                                                    .bg(theme::bg_surface())
                                                    .border_b_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div()
                                                            .id("tabs-scroll")
                                                            .flex_1()
                                                            .min_w_0()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.0))
                                                            .overflow_x_scroll()
                                                            .children(self.tabs.iter().map(|t| {
                                                                let tid = t.id.clone();
                                                                let tid_close = t.id.clone();
                                                                let is_active =
                                                                    self.active_tab.as_deref() == Some(&t.id);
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
                                                                let first_sid = first_pane.map(|p| p.session_id(cx));
                                                                div()
                                                                    .id(SharedString::from(format!("tab-{}", t.id)))
                                                                    .h(px(if theme::is_compact() { 26.0 } else { 30.0 }))
                                                                    .px(px(10.0))
                                                                    .rounded(px(6.0))
                                                                    .bg(if is_active {
                                                                        theme::bg_elevated()
                                                                    } else {
                                                                        theme::bg_surface()
                                                                    })
                                                                    .border_b_2()
                                                                    .border_color(if is_active {
                                                                        theme::accent_mint()
                                                                    } else {
                                                                        theme::bg_surface()
                                                                    })
                                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                                    .active(|s| s.bg(theme::bg_active()))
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
                                                                        cx.listener(move |this, _, _, cx| {
                                                                            this.active_tab = Some(tid.clone());
                                                                            if let Some(sid) = first_sid.clone() {
                                                                                this.focused_pane = Some(sid);
                                                                            }
                                                                            cx.notify();
                                                                        }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .w(px(7.0))
                                                                            .h(px(7.0))
                                                                            .rounded(px(99.0))
                                                                            .bg(tab_status.color()),
                                                                    )
                                                                    .child(title)
                                                                    .when(tab_status == SessionStatus::Closed || tab_status == SessionStatus::Error, |el| {
                                                                        el.child(
                                                                            div()
                                                                                .text_size(px(11.0))
                                                                                .text_color(tab_status.color())
                                                                                .child(tab_status.label()),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(format!(
                                                                                "tab-close-{}",
                                                                                t.id
                                                                            )))
                                                                            .p(px(2.0))
                                                                            .rounded(px(4.0))
                                                                            .hover(|s| s.bg(theme::bg_active()))
                                                                            .child(icon(Icon::Close, 11.0, theme::text_muted()))
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                cx.listener(move |this, _, _, cx| {
                                                                                    this.close_tab(&tid_close, cx);
                                                                                }),
                                                                            ),
                                                                    )
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("tab-add-local")
                                                            .w(px(28.0))
                                                            .h(px(28.0))
                                                            .rounded(px(6.0))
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
                                                                    this.launch_session(
                                                                        None,
                                                                        OpenCredentials::default(),
                                                                        false,
                                                                        cx,
                                                                    );
                                                                }),
                                                            ),
                                                    )
                                                    .when(
                                                        active_tab_ref.is_some_and(|t| t.panes.len() < 3),
                                                        |el| {
                                                            el.child(
                                                                div()
                                                                    .id("tab-split")
                                                                    .px(px(8.0))
                                                                    .h(px(28.0))
                                                                    .rounded(px(6.0))
                                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                                    .active(|s| s.bg(theme::bg_active()))
                                                                    .cursor_pointer()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(5.0))
                                                                    .text_size(px(ui_sm))
                                                                    .text_color(theme::text_secondary())
                                                                    .tooltip(tip(tr("在当前标签新增分屏窗格", "Split pane in current tab")))
                                                                    .child(icon(Icon::Split, 13.0, theme::text_muted()))
                                                                    .child(tr("分屏", "Split"))
                                                                    .on_mouse_down(
                                                                        MouseButton::Left,
                                                                        cx.listener(|this, _, _, cx| {
                                                                            this.launch_session(
                                                                                None,
                                                                                OpenCredentials::default(),
                                                                                true,
                                                                                cx,
                                                                            );
                                                                        }),
                                                                    ),
                                                            )
                                                        },
                                                    ),
                                            )
                                            // Panes or Practical Welcome Screen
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
                                                                                            .child(icon(Icon::Server, 13.0, theme::protocol_badge_color(p.protocol)))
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
                                                                        .child(tr("Ctrl+K  搜索连接", "Ctrl+K  Search"))
                                                                        .child(tr("Ctrl+Shift+T  新建终端", "Ctrl+Shift+T  New Shell"))
                                                                        .child(tr("Ctrl+B  折叠侧栏", "Ctrl+B  Sidebar"))
                                                                        .child(tr("Ctrl+,  界面设置", "Ctrl+,  Settings")),
                                                                ),
                                                        )
                                                        .into_any_element()
                                                }
                                                Some(tab) => {
                                                    let tid = tab.id.clone();
                                                    let multi_pane = tab.panes.len() > 1;
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .min_h_0()
                                                        .gap(px(if multi_pane { 2.0 } else { 0.0 }))
                                                        .bg(theme::border_subtle())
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
                                                            let sid_res = sid.clone();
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
                                                                                                            this.prompt_reauth_for_pane(&sid_reauth, window, cx);
                                                                                                        }),
                                                                                                    ),
                                                                                            )
                                                                                        })
                                                                                    },
                                                                                )
                                                                                .when(is_ssh && pstatus == SessionStatus::Connected, |el| {
                                                                                    let pid_mon = pid_opt.clone().unwrap();
                                                                                    let sid_tun = sid_res.clone();
                                                                                    let sid_pass = sid_res.clone();
                                                                                    el.child(
                                                                                        div()
                                                                                            .id(SharedString::from(format!("pane-tun-{sid}")))
                                                                                            .h(px(22.0))
                                                                                            .px(px(7.0))
                                                                                            .rounded(px(4.0))
                                                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                                                            .active(|s| s.bg(theme::bg_active()))
                                                                                            .cursor_pointer()
                                                                                            .flex()
                                                                                            .items_center()
                                                                                            .justify_center()
                                                                                            .text_size(px(11.0))
                                                                                            .text_color(theme::accent_blue())
                                                                                            .tooltip(tip(tr("配置 SSH 端口转发隧道", "SSH port forwarding tunnels")))
                                                                                            .child(tr("隧道", "Tunnels"))
                                                                                            .on_mouse_down(
                                                                                                MouseButton::Left,
                                                                                                cx.listener(move |this, _, _, cx| {
                                                                                                    this.open_tunnels(sid_tun.clone(), cx);
                                                                                                }),
                                                                                            ),
                                                                                    )
                                                                                    .child(
                                                                                        div()
                                                                                            .id(SharedString::from(format!("pane-mon-{sid}")))
                                                                                            .h(px(22.0))
                                                                                            .px(px(7.0))
                                                                                            .rounded(px(4.0))
                                                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                                                            .active(|s| s.bg(theme::bg_active()))
                                                                                            .cursor_pointer()
                                                                                            .flex()
                                                                                            .items_center()
                                                                                            .justify_center()
                                                                                            .gap(px(4.0))
                                                                                            .text_size(px(11.0))
                                                                                            .text_color(theme::accent_mint())
                                                                                            .tooltip(tip(tr("在右侧实时查看 GPU / 内存 / CPU 占用", "Live GPU / Memory / CPU panel")))
                                                                                            .child(icon(Icon::Activity, 11.0, theme::accent_mint()))
                                                                                            .child(tr("资源", "Stats"))
                                                                                            .on_mouse_down(
                                                                                                MouseButton::Left,
                                                                                                cx.listener(move |this, _, _, cx| {
                                                                                                    this.aux_open = true;
                                                                                                    this.aux_tab = AuxTab::Monitor;
                                                                                                    let pid_c = pid_mon.clone();
                                                                                                    let sid_c = sid_pass.clone();
                                                                                                    this.monitor_view.update(cx, |mv, mcx| {
                                                                                                        mv.trigger_collect(pid_c, Some(sid_c), mcx);
                                                                                                    });
                                                                                                    cx.notify();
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
                            // Right Auxiliary Panel (default: aux_panel_position == "right")
                            .when(self.aux_open && aux_right, |el| {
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
                            }),
                    ),
            )
            // Context-Only Statusbar
            .child(
                div()
                    .h(px(28.0))
                    .px(px(12.0))
                    .bg(theme::bg_surface())
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(ui_sm))
                    .text_color(theme::text_muted())
                    .child(match &focused_status_info {
                        Some((name, proto, status, _, is_remote)) => {
                            let proto_str = if *is_remote {
                                format!("{proto:?}").to_uppercase()
                            } else {
                                "LOCAL".into()
                            };
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .w(px(7.0))
                                        .h(px(7.0))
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
                        None => div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(if is_en() {
                                format!(
                                    "Ready · {} saved · {} active SSH",
                                    self.profiles.len(),
                                    active_ssh.len()
                                )
                            } else {
                                format!(
                                    "就绪 · {} 个已保存连接 · {} 个活跃 SSH",
                                    self.profiles.len(),
                                    active_ssh.len()
                                )
                            }),
                    })
                    .child({
                        let gpu_pill = self
                            .active_ssh_monitor_target(cx)
                            .and_then(|(pid, _, _)| self.bridge.core.monitor.latest(&pid))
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
                                        .tooltip(tip("点击切换右侧实时 GPU 资源面板"))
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
                                focused_status_info.as_ref().and_then(|(_, _, _, sz, _)| *sz),
                                |el, (cols, rows)| el.child(format!("{cols} × {rows}")),
                            )
                            .child("UTF-8")
                            .child(if theme::is_compact() {
                                tr("紧凑", "Compact")
                            } else {
                                tr("标准", "Standard")
                            })
                    }),
            )
            // Command Palette Modal
            .when(self.palette_open, |el| {
                let pq = self.palette_query.to_lowercase();
                let matches: Vec<Profile> = self
                    .profiles
                    .iter()
                    .filter(|p| {
                        pq.is_empty()
                            || p.name.to_lowercase().contains(&pq)
                            || p.host.to_lowercase().contains(&pq)
                    })
                    .take(12)
                    .cloned()
                    .collect();
                el.child(modal_backdrop(
                    "快速打开 [Ctrl+K]",
                    cx.listener(|this, _, _, cx| {
                        this.palette_open = false;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_base())
                                .border_1()
                                .border_color(theme::accent_mint())
                                .text_xs()
                                .child(if self.palette_query.is_empty() {
                                    "输入连接名称或主机…".to_string()
                                } else {
                                    self.palette_query.clone()
                                }),
                        )
                        .children(matches.into_iter().map(|p| {
                            let prof = p.clone();
                            div()
                                .id(SharedString::from(format!("pal-{}", p.id)))
                                .px(px(10.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(theme::bg_base())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .justify_between()
                                .text_xs()
                                .child(p.name.clone())
                                .child(
                                    div()
                                        .text_color(theme::text_muted())
                                        .child(format!("{}@{}", p.username, p.host)),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.palette_open = false;
                                        this.active_input = ActiveInputField::None;
                                        this.connect_profile(prof.clone(), false, cx);
                                    }),
                                )
                        })),
                ))
            })
            // Auth Prompt Modal
            .when_some(self.auth_prompt.as_ref(), |el, prompt| {
                let masked = "*".repeat(prompt.password.chars().count());
                el.child(modal_backdrop(
                    &format!("连接 {}", prompt.profile.name),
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
                el.child(modal_backdrop(
                    title,
                    cx.listener(|this, _, _, cx| {
                        this.conn_form = None;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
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
                        // Section 4: Collapsible Advanced Options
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
            // Settings Modal (Tabbed: UI & Interaction / Terminal & Security / WebDAV Sync)
            .when(self.settings_open, |el| {
                let hosts = self.bridge.core.store.read().hosts;
                let active_tab = self.settings_tab;
                el.child(modal_backdrop(
                    tr("工作台设置", "Workbench Settings"),
                    cx.listener(|this, _, _, cx| {
                        this.settings_open = false;
                        cx.notify();
                    }),
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .text_size(px(ui_sm))
                        // Settings Tabs
                        .child(
                            div()
                                .flex()
                                .gap(px(6.0))
                                .p(px(3.0))
                                .rounded(px(7.0))
                                .bg(theme::bg_base())
                                .children([
                                    (SettingsTab::Appearance, tr("界面与交互", "Appearance & UI")),
                                    (SettingsTab::Terminal, tr("终端与安全", "Terminal & Security")),
                                    (SettingsTab::Sync, tr("WebDAV 同步", "WebDAV Sync")),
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
                                    // Theme palette
                                    .child(setting_row(
                                        tr("深色主题", "Dark Theme"),
                                        div().flex().gap(px(6.0)).children(
                                            [
                                                ("dark", tr("默认深色", "Default Dark")),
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
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .id("dav-save-btn")
                                                    .px(px(12.0))
                                                    .py(px(6.0))
                                                    .rounded(px(5.0))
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
                        }),
                ))
            })
            .when_some(self.tunnels_session.clone(), |el, sid| {
                el.child(modal_backdrop(
                    "SSH 端口转发（监听 127.0.0.1）",
                    cx.listener(|this, _, _, cx| {
                        this.tunnels_session = None;
                        this.active_input = ActiveInputField::None;
                        cx.notify();
                    }),
                    div()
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
                                                    if let Ok(_) = rx.await {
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

fn rail_icon_btn(
    id: &str,
    kind: Icon,
    label: &str,
    tooltip_text: &'static str,
    shortcut: Option<&'static str>,
    active: bool,
    show_label: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let fg = if active {
        theme::accent_mint()
    } else {
        theme::text_muted()
    };
    let el = div()
        .id(SharedString::from(format!("rail-{id}")))
        .relative()
        .w(px(if show_label { 46.0 } else { 36.0 }))
        .h(px(if show_label { 44.0 } else { 36.0 }))
        .rounded(px(8.0))
        .cursor_pointer()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .bg(if active {
            theme::accent_subtle()
        } else {
            theme::bg_surface()
        })
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .when(active, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(-6.0))
                    .top(px(7.0))
                    .bottom(px(7.0))
                    .w(px(3.0))
                    .rounded(px(99.0))
                    .bg(theme::accent_mint()),
            )
        })
        .child(icon(kind, 18.0, fg))
        .when(show_label, |el| {
            el.child(
                div()
                    .text_size(px(10.0))
                    .text_color(fg)
                    .child(label.to_string()),
            )
        })
        .on_mouse_down(MouseButton::Left, on_click);
    match shortcut {
        Some(sc) => el.tooltip(tip_key(tooltip_text, sc)),
        None => el.tooltip(tip(tooltip_text)),
    }
}

fn ctx_menu_item(
    id: &str,
    kind: Icon,
    label: &str,
    color: gpui::Hsla,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id.to_string()))
        .h(px(30.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(8.0))
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .text_color(color)
        .child(icon(kind, 13.0, color))
        .child(label.to_string())
        .on_mouse_down(MouseButton::Left, on_click)
}

fn setting_row(label: &str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .min_h(px(30.0))
        .child(
            div()
                .text_color(theme::text_secondary())
                .child(label.to_string()),
        )
        .child(control)
}

fn setting_pill(
    id: &str,
    label: &str,
    active: bool,
    on_click: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(SharedString::from(id.to_string()))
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
        .active(|s| s.bg(theme::bg_active()))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        })
        .text_color(if active {
            theme::bg_base()
        } else {
            theme::text_primary()
        })
        .child(label.to_string())
        .on_mouse_down(MouseButton::Left, on_click)
}

fn form_field(
    label: &str,
    value: &str,
    focused: bool,
    on_focus: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    form_field_err(label, value, focused, None, on_focus)
}

fn form_field_err(
    label: &str,
    value: &str,
    focused: bool,
    error: Option<&str>,
    on_focus: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let has_err = error.is_some();
    div()
        .id(SharedString::from(format!("field-{label}")))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .cursor_text()
        .on_mouse_down(MouseButton::Left, on_focus)
        .child(
            div()
                .text_size(px(theme::ui_font_sm_px()))
                .text_color(theme::text_secondary())
                .child(label.to_string()),
        )
        .child(
            div()
                .min_h(px(30.0))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(if has_err {
                    theme::status_crit()
                } else if focused {
                    theme::accent_mint()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .items_center()
                .text_size(px(theme::ui_font_px()))
                .text_color(theme::text_primary())
                .child(if value.is_empty() {
                    " ".to_string()
                } else {
                    value.to_string()
                }),
        )
        .when_some(error.map(|s| s.to_string()), |el, err| {
            el.child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme::status_crit())
                    .child(err),
            )
        })
}

fn modal_backdrop(
    title: &str,
    on_close: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    body: impl IntoElement,
) -> impl IntoElement {
    let mut overlay: gpui::Hsla = gpui::rgb(0x000000).into();
    overlay.a = 0.62;
    div()
        .absolute()
        .inset_0()
        .bg(overlay)
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(520.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(theme::ui_font_title_px()))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .child(title.to_string()),
                        )
                        .child(
                            div()
                                .id("modal-close")
                                .p(px(4.0))
                                .rounded(px(5.0))
                                .hover(|s| s.bg(theme::bg_hover()))
                                .active(|s| s.bg(theme::bg_active()))
                                .cursor_pointer()
                                .child(icon(Icon::Close, 14.0, theme::text_muted()))
                                .on_mouse_down(MouseButton::Left, on_close),
                        ),
                )
                .child(body),
        )
}
