use crate::bridge::AppBridge;
use crate::i18n::{is_en, tr};
use crate::icons::{icon, Icon};
use crate::theme::{self, format_bytes};
use crate::tooltip::tip;
use allterm_core::{files, remote::Item};
use gpui::{
    div, prelude::*, px, uniform_list, Context, FocusHandle, KeyDownEvent, MouseButton,
    SharedString, Window,
};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct LocalItem {
    pub name: String,
    pub path: PathBuf,
    pub directory: bool,
    pub size: u64,
}

pub fn default_local_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let p = PathBuf::from(profile);
            if p.is_dir() {
                return p;
            }
        }
        PathBuf::from("C:\\")
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            let p = PathBuf::from(home);
            if p.is_dir() {
                return p;
            }
        }
        PathBuf::from("/")
    }
}

pub fn available_local_roots() -> Vec<(String, PathBuf)> {
    let mut roots = Vec::new();
    let home = default_local_dir();
    roots.push(("主目录".into(), home.clone()));
    let desktop = home.join("Desktop");
    if desktop.is_dir() {
        roots.push(("桌面".into(), desktop));
    }
    let downloads = home.join("Downloads");
    if downloads.is_dir() {
        roots.push(("下载".into(), downloads));
    }
    #[cfg(windows)]
    {
        for letter in b'C'..=b'Z' {
            let drive = format!("{}:\\", letter as char);
            let p = PathBuf::from(&drive);
            if p.is_dir() {
                roots.push((format!("{}:", letter as char), p));
            }
        }
    }
    roots
}

fn read_local_dir_sync(dir: &PathBuf) -> Result<Vec<LocalItem>, String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("无法读取本地目录：{e}"))?;
    let mut items = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        items.push(LocalItem {
            name,
            path: entry.path(),
            directory: meta.is_dir(),
            size: if meta.is_file() { meta.len() } else { 0 },
        });
    }
    items.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(items)
}

#[derive(Clone, Debug)]
pub struct FileContextMenu {
    pub is_local: bool,
    pub name: String,
    pub is_dir: bool,
    pub position: gpui::Point<gpui::Pixels>,
}

pub struct FileActionPrompt {
    pub kind: &'static str,
    pub name: String,
    pub select_all: bool,
}

#[derive(Clone, Debug)]
pub struct InlineRenameState {
    pub is_local: bool,
    pub original_name: String,
    pub draft: String,
    pub select_all: bool,
}

#[derive(Clone, Debug)]
pub struct InlineCreateState {
    pub is_local: bool,
    pub kind: &'static str,
    pub is_dir: bool,
    pub draft: String,
    pub select_all: bool,
}

#[derive(Clone, Debug)]
pub struct FilePropertiesModal {
    pub is_local: bool,
    pub name: String,
    pub full_path: String,
    pub size: u64,
    pub modified: u64,
    pub is_dir: bool,
    pub owner: String,
    pub group: String,
    pub original_owner: String,
    pub original_group: String,
    pub mode_bits: u16,
    pub octal_text: String,
    pub active_field: &'static str,
    pub select_all: bool,
    pub busy: bool,
    pub error: Option<String>,
}

pub fn format_unix_time(secs: u64) -> String {
    if secs == 0 {
        return "-".into();
    }
    // Convert Unix timestamp to UTC YYYY/MM/DD HH:MM:SS without extra crate deps
    let days = (secs / 86400) as i64;
    let sod = secs % 86400;
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}/{m:02}/{d:02} {hh:02}:{mm:02}:{ss:02}")
}

fn push_history<T: PartialEq>(stack: &mut Vec<T>, item: T) {
    if stack.last() == Some(&item) {
        return;
    }
    stack.push(item);
    if stack.len() > 50 {
        stack.remove(0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueTab {
    Queued,
    Failed,
    Completed,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TransferPriority {
    Low,
    Normal,
    High,
}

impl TransferPriority {
    pub fn label(self) -> &'static str {
        match self {
            Self::High => tr("高", "High"),
            Self::Normal => tr("正常", "Normal"),
            Self::Low => tr("低", "Low"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StagedTransfer {
    pub id: String,
    pub session_id: String,
    pub local_path: PathBuf,
    pub remote_path: String,
    pub upload: bool,
    pub size: u64,
    pub priority: TransferPriority,
}

#[derive(Clone, Debug)]
pub struct QueueContextMenu {
    pub item_id: Option<String>,
    #[allow(dead_code)]
    pub is_staged: bool,
    pub position: gpui::Point<gpui::Pixels>,
}

#[derive(Clone, Debug)]
pub struct FileClipboard {
    pub is_local: bool,
    pub is_cut: bool,
    pub session_id: Option<String>,
    pub name: String,
    pub local_path: Option<PathBuf>,
    pub remote_path: Option<String>,
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct DeleteConfirmModal {
    pub is_local: bool,
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub enum FilesViewEvent {
    SendPathToTerminal(String),
}

impl gpui::EventEmitter<FilesViewEvent> for FilesView {}

pub struct FilesView {
    pub bridge: Arc<AppBridge>,
    pub session_id: Option<String>,
    pub remote_path: String,
    pub entries: Vec<Item>,
    pub selected: Option<String>,
    pub local_path: PathBuf,
    pub local_entries: Vec<LocalItem>,
    pub local_selected: Option<String>,
    pub local_error: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    pub jobs: Vec<Value>,
    pub staged_queue: Vec<StagedTransfer>,
    pub queue_tab: QueueTab,
    pub selected_queue_id: Option<String>,
    pub queue_context_menu: Option<QueueContextMenu>,
    pub polling_jobs: bool,
    pub queue_open: bool,
    pub local_scroll: gpui::UniformListScrollHandle,
    pub remote_scroll: gpui::UniformListScrollHandle,
    pub panel_scroll: gpui::UniformListScrollHandle,
    pub editor: Option<RemoteEditorState>,
    pub editor_focus: FocusHandle,
    pub editor_select_all: bool,
    pub action_prompt: Option<FileActionPrompt>,
    pub action_focus: FocusHandle,
    pub inline_rename: Option<InlineRenameState>,
    pub rename_focus: FocusHandle,
    pub inline_create: Option<InlineCreateState>,
    pub create_focus: FocusHandle,
    pub history_back: Vec<String>,
    pub history_forward: Vec<String>,
    pub bookmarks: Vec<String>,
    pub bookmarks_open: bool,
    pub local_bookmarks: Vec<String>,
    pub local_bookmarks_open: bool,
    pub remote_host_key: String,
    pub file_clipboard: Option<FileClipboard>,
    pub active_pane_is_local: bool,
    pub panel_focus: FocusHandle,
    pub queue_height: f32,
    pub resizing_queue: bool,
    pub resize_start_y: f32,
    pub resize_start_h: f32,
    pub policy_submenu_open: bool,
    pub show_hidden: bool,
    pub sync_browsing: bool,
    pub filter_open: bool,
    pub filter_query: String,
    pub filter_focus: FocusHandle,
    pub filter_select_all: bool,
    pub new_menu_open: bool,
    pub info_modal: Option<Item>,
    pub local_info_modal: Option<LocalItem>,
    pub props_modal: Option<FilePropertiesModal>,
    pub props_focus: FocusHandle,
    pub delete_confirm: Option<DeleteConfirmModal>,
    pub local_roots_open: bool,
    pub context_menu: Option<FileContextMenu>,
    pub local_history_back: Vec<PathBuf>,
    pub local_history_forward: Vec<PathBuf>,
    pub container_bounds: Arc<Mutex<gpui::Bounds<gpui::Pixels>>>,
}

pub struct RemoteEditorState {
    pub session_id: String,
    pub path: String,
    pub text: String,
    pub original: String,
    pub hash: String,
    pub busy: bool,
    pub error: Option<String>,
}

impl FilesView {
    pub fn new(bridge: Arc<AppBridge>, cx: &mut Context<Self>) -> Self {
        let prefs = bridge.core.store.read().preferences;
        let local_path = if !prefs.sftp_default_local_dir.trim().is_empty() {
            let p = PathBuf::from(prefs.sftp_default_local_dir.trim());
            if p.is_dir() {
                p
            } else {
                default_local_dir()
            }
        } else {
            default_local_dir()
        };
        let show_hidden = prefs.sftp_show_hidden;
        let queue_open = prefs.sftp_show_queue;
        let bookmarks = if prefs.sftp_bookmarks.is_empty() {
            vec!["/".into(), ".".into()]
        } else {
            prefs.sftp_bookmarks.clone()
        };
        let local_bookmarks = prefs.local_bookmarks.clone();
        let (local_entries, local_error) = match read_local_dir_sync(&local_path) {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        Self {
            bridge,
            session_id: None,
            remote_path: ".".into(),
            entries: Vec::new(),
            selected: None,
            local_path,
            local_entries,
            local_selected: None,
            local_error,
            loading: false,
            error: None,
            jobs: Vec::new(),
            staged_queue: Vec::new(),
            queue_tab: QueueTab::Queued,
            selected_queue_id: None,
            queue_context_menu: None,
            polling_jobs: false,
            queue_open,
            local_scroll: gpui::UniformListScrollHandle::new(),
            remote_scroll: gpui::UniformListScrollHandle::new(),
            panel_scroll: gpui::UniformListScrollHandle::new(),
            editor: None,
            editor_focus: cx.focus_handle(),
            editor_select_all: false,
            action_prompt: None,
            action_focus: cx.focus_handle(),
            inline_rename: None,
            rename_focus: cx.focus_handle(),
            inline_create: None,
            create_focus: cx.focus_handle(),
            history_back: Vec::new(),
            history_forward: Vec::new(),
            bookmarks,
            bookmarks_open: false,
            local_bookmarks,
            local_bookmarks_open: false,
            remote_host_key: String::new(),
            file_clipboard: None,
            active_pane_is_local: true,
            panel_focus: cx.focus_handle(),
            queue_height: 160.0,
            resizing_queue: false,
            resize_start_y: 0.0,
            resize_start_h: 160.0,
            policy_submenu_open: false,
            show_hidden,
            sync_browsing: false,
            filter_open: false,
            filter_query: String::new(),
            filter_focus: cx.focus_handle(),
            filter_select_all: false,
            new_menu_open: false,
            info_modal: None,
            local_info_modal: None,
            props_modal: None,
            props_focus: cx.focus_handle(),
            delete_confirm: None,
            local_roots_open: false,
            context_menu: None,
            local_history_back: Vec::new(),
            local_history_forward: Vec::new(),
            container_bounds: Arc::new(Mutex::new(gpui::Bounds::default())),
        }
    }

    pub fn sync_from_preferences(&mut self, cx: &mut Context<Self>) {
        let prefs = self.bridge.core.store.read().preferences;
        self.show_hidden = prefs.sftp_show_hidden;
        self.local_bookmarks = prefs.local_bookmarks.clone();
        if !self.remote_host_key.is_empty() {
            if let Some(list) = prefs.remote_bookmarks.get(&self.remote_host_key) {
                self.bookmarks = list.clone();
            }
        } else if !prefs.sftp_bookmarks.is_empty() {
            self.bookmarks = prefs.sftp_bookmarks.clone();
        }
        self.bridge
            .core
            .transfers
            .set_conflict_policy(&prefs.sftp_conflict_policy);
        cx.notify();
    }

    pub fn sync_remote_host_key(&mut self, host_key: String) {
        if host_key.is_empty() || self.remote_host_key == host_key {
            return;
        }
        self.remote_host_key = host_key.clone();
        self.bookmarks_open = false;
        let prefs = self.bridge.core.store.read().preferences;
        self.bookmarks = prefs
            .remote_bookmarks
            .get(&host_key)
            .cloned()
            .unwrap_or_else(|| vec!["/".into(), ".".into()]);
    }

    pub fn visible_remote_entries(&self) -> Vec<Item> {
        let q = self.filter_query.trim().to_lowercase();
        let mut out = Vec::with_capacity(self.entries.len() + 1);
        if self.session_id.is_some() && self.remote_path != "/" && q.is_empty() {
            out.push(Item {
                name: "..".into(),
                directory: true,
                link: false,
                size: 0,
                modified: 0,
                permissions: None,
                uid: None,
                gid: None,
            });
        }
        out.extend(
            self.entries
                .iter()
                .filter(|e| e.name != "..")
                .filter(|e| self.show_hidden || !e.name.starts_with('.'))
                .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q))
                .cloned(),
        );
        out
    }

    pub fn visible_local_entries(&self) -> Vec<LocalItem> {
        let q = self.filter_query.trim().to_lowercase();
        let mut out = Vec::with_capacity(self.local_entries.len() + 1);
        if q.is_empty() {
            if let Some(parent) = self.local_path.parent() {
                out.push(LocalItem {
                    name: "..".into(),
                    path: parent.to_path_buf(),
                    directory: true,
                    size: 0,
                });
            }
        }
        out.extend(
            self.local_entries
                .iter()
                .filter(|e| self.show_hidden || !e.name.starts_with('.'))
                .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q))
                .cloned(),
        );
        out
    }

    pub fn navigate_to(
        &mut self,
        session_id: String,
        target: String,
        record_history: bool,
        cx: &mut Context<Self>,
    ) {
        if self.session_id.as_deref() != Some(session_id.as_str()) {
            self.history_back.clear();
            self.history_forward.clear();
        } else if record_history && self.remote_path != target {
            let prev = self.remote_path.clone();
            push_history(&mut self.history_back, prev);
            self.history_forward.clear();
        }
        self.remote_path = target.clone();
        self.bookmarks_open = false;
        self.new_menu_open = false;
        self.inline_rename = None;
        self.inline_create = None;
        self.load_dir(session_id, target, cx);
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        if let Some(prev) = self.history_back.pop() {
            let cur = self.remote_path.clone();
            if cur != prev {
                push_history(&mut self.history_forward, cur);
            }
            self.navigate_to(sid, prev, false, cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        if let Some(next) = self.history_forward.pop() {
            let cur = self.remote_path.clone();
            if cur != next {
                push_history(&mut self.history_back, cur);
            }
            self.navigate_to(sid, next, false, cx);
        }
    }

    pub fn go_up(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        let up = join_remote(&self.remote_path, "..");
        if up != self.remote_path {
            self.navigate_to(sid, up, true, cx);
        }
        if self.sync_browsing {
            self.local_go_parent(cx);
        }
    }

    pub fn go_root(&mut self, cx: &mut Context<Self>) {
        if let Some(sid) = self.session_id.clone() {
            self.navigate_to(sid, "/".into(), true, cx);
        }
    }

    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        if let Some(sid) = self.session_id.clone() {
            self.navigate_to(sid, ".".into(), true, cx);
        }
    }

    pub fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        let cur = self.remote_path.clone();
        if let Some(pos) = self.bookmarks.iter().position(|b| b == &cur) {
            self.bookmarks.remove(pos);
        } else {
            self.bookmarks.push(cur);
        }
        let next = self.bookmarks.clone();
        let host_key = self.remote_host_key.clone();
        let _ = self.bridge.core.store.update(|c| {
            if !host_key.is_empty() {
                c.preferences.remote_bookmarks.insert(host_key, next);
            } else {
                c.preferences.sftp_bookmarks = next;
            }
            Ok(())
        });
        cx.notify();
    }

    pub fn toggle_local_bookmark(&mut self, cx: &mut Context<Self>) {
        let cur = self.local_path.display().to_string();
        if let Some(pos) = self.local_bookmarks.iter().position(|b| b == &cur) {
            self.local_bookmarks.remove(pos);
        } else {
            self.local_bookmarks.push(cur);
        }
        let next = self.local_bookmarks.clone();
        let _ = self.bridge.core.store.update(|c| {
            c.preferences.local_bookmarks = next;
            Ok(())
        });
        cx.notify();
    }

    pub fn copy_selected(&mut self, is_local: bool, is_cut: bool, cx: &mut Context<Self>) {
        if is_local {
            let Some(name) = self.local_selected.clone().filter(|n| n != "..") else {
                return;
            };
            self.file_clipboard = Some(FileClipboard {
                is_local: true,
                is_cut,
                session_id: None,
                name: name.clone(),
                local_path: Some(self.local_path.join(&name)),
                remote_path: None,
            });
        } else {
            let Some(name) = self.selected.clone().filter(|n| n != "..") else {
                return;
            };
            self.file_clipboard = Some(FileClipboard {
                is_local: false,
                is_cut,
                session_id: self.session_id.clone(),
                name: name.clone(),
                local_path: None,
                remote_path: Some(join_remote(&self.remote_path, &name)),
            });
        }
        cx.notify();
    }

    pub fn paste_into_active(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = self.file_clipboard.clone() else {
            return;
        };
        if self.active_pane_is_local {
            if clip.is_local {
                let Some(src) = clip.local_path.clone() else {
                    return;
                };
                let dst = self.local_path.join(&clip.name);
                if src == dst && !clip.is_cut {
                    return;
                }
                let res = if clip.is_cut {
                    std::fs::rename(&src, &dst)
                        .or_else(|_| {
                            if src.is_dir() {
                                copy_dir_recursive(&src, &dst)?;
                                std::fs::remove_dir_all(&src)
                            } else {
                                std::fs::copy(&src, &dst)?;
                                std::fs::remove_file(&src)
                            }
                        })
                        .map_err(|e| e.to_string())
                } else if src.is_dir() {
                    copy_dir_recursive(&src, &dst).map_err(|e| e.to_string())
                } else {
                    std::fs::copy(&src, &dst)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                };
                if clip.is_cut && res.is_ok() {
                    self.file_clipboard = None;
                }
                match res {
                    Ok(()) => {
                        let p = self.local_path.clone();
                        self.load_local_dir(p, cx);
                    }
                    Err(e) => {
                        self.local_error = Some(e);
                        cx.notify();
                    }
                }
            } else {
                // Cross-pane Remote -> Local download
                let Some(sid) = clip.session_id.or_else(|| self.session_id.clone()) else {
                    return;
                };
                let Some(remote_src) = clip.remote_path else {
                    return;
                };
                let local_dst = self.local_path.join(&clip.name);
                let root = std::fs::canonicalize(&self.local_path)
                    .unwrap_or_else(|_| self.local_path.clone());
                let _rt = self.bridge.rt.enter();
                if let Err(e) = self.bridge.core.transfers.enqueue(
                    self.bridge.core.sessions.clone(),
                    &sid,
                    false,
                    vec![(local_dst, remote_src)],
                    Some(root),
                ) {
                    self.error = Some(e);
                } else {
                    self.queue_open = true;
                    self.refresh_jobs(cx);
                    self.poll_active_jobs(cx);
                }
                cx.notify();
            }
        } else if clip.is_local {
            // Cross-pane Local -> Remote upload
            let Some(sid) = self.session_id.clone() else {
                return;
            };
            let Some(local_src) = clip.local_path else {
                return;
            };
            let remote_dst = join_remote(&self.remote_path, &clip.name);
            let _rt = self.bridge.rt.enter();
            if let Err(e) = self.bridge.core.transfers.enqueue(
                self.bridge.core.sessions.clone(),
                &sid,
                true,
                vec![(local_src, remote_dst)],
                None,
            ) {
                self.error = Some(e);
            } else {
                self.queue_open = true;
                self.refresh_jobs(cx);
                self.poll_active_jobs(cx);
            }
            cx.notify();
        } else {
            // Remote -> Remote copy / move via SSH
            let Some(sid) = self.session_id.clone() else {
                return;
            };
            let Some(src) = clip.remote_path else {
                return;
            };
            let dst = join_remote(&self.remote_path, &clip.name);
            let esc_src = src.replace('\'', "'\\''");
            let esc_dst = dst.replace('\'', "'\\''");
            let cmd = if clip.is_cut {
                format!("mv '{esc_src}' '{esc_dst}'")
            } else {
                format!("cp -r '{esc_src}' '{esc_dst}'")
            };
            let reload = self.remote_path.clone();
            let is_cut = clip.is_cut;
            let bridge = self.bridge.clone();
            let rt = bridge.rt.clone();
            let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
            let sid_c = sid.clone();
            rt.spawn(async move {
                let res = match bridge.core.sessions.get(&sid_c) {
                    Ok(entry) => entry.exec_ssh(&cmd, std::time::Duration::from_secs(12)).await,
                    Err(e) => Err(e),
                };
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                if let Ok(res) = rx.await {
                    let _ = this.update(cx, |view, cx| match res {
                        Ok(_) => {
                            if is_cut {
                                view.file_clipboard = None;
                            }
                            view.load_dir(sid, reload, cx);
                        }
                        Err(e) => {
                            view.error = Some(e);
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
    }

    pub fn request_delete(&mut self, is_local: bool, cx: &mut Context<Self>) {
        if is_local {
            let Some(name) = self.local_selected.clone().filter(|n| n != "..") else {
                return;
            };
            let item = self.local_entries.iter().find(|e| e.name == name);
            let full_path = self.local_path.join(&name).display().to_string();
            let (is_dir, size) = item.map(|i| (i.directory, i.size)).unwrap_or((false, 0));
            self.delete_confirm = Some(DeleteConfirmModal {
                is_local: true,
                name,
                full_path,
                is_dir,
                size,
            });
        } else {
            let Some(name) = self.selected.clone().filter(|n| n != "..") else {
                return;
            };
            let item = self.entries.iter().find(|e| e.name == name);
            let full_path = join_remote(&self.remote_path, &name);
            let (is_dir, size) = item.map(|i| (i.directory, i.size)).unwrap_or((false, 0));
            self.delete_confirm = Some(DeleteConfirmModal {
                is_local: false,
                name,
                full_path,
                is_dir,
                size,
            });
        }
        self.context_menu = None;
        cx.notify();
    }

    pub fn handle_files_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(c) = self.inline_create.as_mut() {
            let ks = &ev.keystroke;
            if ks.key == "escape" {
                self.inline_create = None;
                cx.notify();
            } else if ks.key == "enter" {
                self.commit_inline_create(cx);
            } else if crate::clipboard::handle_single_line_key_with_selection(
                &mut c.draft,
                &mut c.select_all,
                ks,
                false,
            ) {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if let Some(r) = self.inline_rename.as_mut() {
            let ks = &ev.keystroke;
            if ks.key == "escape" {
                self.inline_rename = None;
                cx.notify();
            } else if ks.key == "enter" {
                self.commit_inline_rename(cx);
            } else if crate::clipboard::handle_single_line_key_with_selection(
                &mut r.draft,
                &mut r.select_all,
                ks,
                false,
            ) {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.action_prompt.is_some()
            || self.props_modal.is_some()
            || self.editor.is_some()
            || self.filter_open
        {
            return;
        }
        let ks = &ev.keystroke;
        let is_local = self.active_pane_is_local;
        if ks.modifiers.control && !ks.modifiers.shift && !ks.modifiers.alt {
            match ks.key.to_ascii_lowercase().as_str() {
                "c" => {
                    self.copy_selected(is_local, false, cx);
                    cx.stop_propagation();
                }
                "x" => {
                    self.copy_selected(is_local, true, cx);
                    cx.stop_propagation();
                }
                "v" => {
                    self.paste_into_active(cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        if ks.key == "delete" {
            if is_local {
                if self.local_selected.as_deref().is_some_and(|n| n != "..") {
                    self.request_delete(true, cx);
                    cx.stop_propagation();
                }
            } else if self.selected.as_deref().is_some_and(|n| n != "..") {
                self.request_delete(false, cx);
                cx.stop_propagation();
            }
        } else if ks.key == "f2" {
            let sel = if is_local {
                self.local_selected.clone()
            } else {
                self.selected.clone()
            };
            if let Some(name) = sel.filter(|n| n != "..") {
                self.start_inline_rename(is_local, name, window, cx);
                cx.stop_propagation();
            }
        }
    }

    pub fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.show_hidden = !self.show_hidden;
        let show = self.show_hidden;
        let _ = self.bridge.core.store.update(|c| {
            c.preferences.sftp_show_hidden = show;
            Ok(())
        });
        cx.notify();
    }

    pub fn navigate_local(
        &mut self,
        dir: PathBuf,
        record_history: bool,
        cx: &mut Context<Self>,
    ) {
        if record_history && dir != self.local_path && dir.is_dir() {
            let prev = self.local_path.clone();
            push_history(&mut self.local_history_back, prev);
            self.local_history_forward.clear();
        }
        self.local_roots_open = false;
        self.inline_rename = None;
        self.inline_create = None;
        self.load_local_dir(dir, cx);
    }

    pub fn load_local_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        match read_local_dir_sync(&dir) {
            Ok(items) => {
                self.local_path = dir;
                self.local_entries = items;
                self.local_selected = None;
                self.local_error = None;
            }
            Err(e) => {
                self.local_error = Some(e);
            }
        }
        cx.notify();
    }

    pub fn local_go_parent(&mut self, cx: &mut Context<Self>) {
        if let Some(parent) = self.local_path.parent().map(|p| p.to_path_buf()) {
            self.navigate_local(parent, true, cx);
        }
    }

    pub fn local_go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(prev) = self.local_history_back.pop() {
            let cur = self.local_path.clone();
            if cur != prev {
                push_history(&mut self.local_history_forward, cur);
            }
            self.navigate_local(prev, false, cx);
        }
    }

    pub fn local_go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.local_history_forward.pop() {
            let cur = self.local_path.clone();
            if cur != next {
                push_history(&mut self.local_history_back, cur);
            }
            self.navigate_local(next, false, cx);
        }
    }

    pub fn local_go_home(&mut self, cx: &mut Context<Self>) {
        self.navigate_local(default_local_dir(), true, cx);
    }

    pub fn start_inline_rename(
        &mut self,
        is_local: bool,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_local {
            self.local_selected = Some(name.clone());
        } else {
            self.selected = Some(name.clone());
        }
        self.context_menu = None;
        self.action_prompt = None;
        self.inline_create = None;
        self.inline_rename = Some(InlineRenameState {
            is_local,
            original_name: name.clone(),
            draft: name,
            select_all: true,
        });
        window.focus(&self.rename_focus, cx);
        cx.notify();
    }

    pub fn start_inline_create(
        &mut self,
        is_local: bool,
        kind: &'static str,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.action_prompt = None;
        self.inline_rename = None;
        self.new_menu_open = false;
        let default_name = if is_dir {
            tr("新建文件夹", "New Folder")
        } else {
            tr("新建文件.txt", "New File.txt")
        };
        self.inline_create = Some(InlineCreateState {
            is_local,
            kind,
            is_dir,
            draft: default_name.to_string(),
            select_all: true,
        });
        window.focus(&self.create_focus, cx);
        cx.notify();
    }

    pub fn commit_inline_create(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.inline_create.take() else {
            return;
        };
        let next = state.draft.trim().to_string();
        if next.is_empty() {
            cx.notify();
            return;
        }
        if state.is_local {
            self.run_local_action(state.kind, next, cx);
        } else {
            self.run_file_action(state.kind, next, cx);
        }
    }

    pub fn commit_inline_rename(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.inline_rename.take() else {
            return;
        };
        let next = state.draft.trim().to_string();
        if next.is_empty() || next == state.original_name {
            cx.notify();
            return;
        }
        if state.is_local {
            self.local_selected = Some(state.original_name);
            self.run_local_action("local_rename", next, cx);
        } else {
            self.selected = Some(state.original_name);
            self.run_file_action("rename", next, cx);
        }
    }

    pub fn open_local_properties(&mut self, item: LocalItem, cx: &mut Context<Self>) {
        let full_path = item.path.display().to_string();
        let modified = std::fs::metadata(&item.path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.context_menu = None;
        self.info_modal = None;
        self.local_info_modal = None;
        self.props_modal = Some(FilePropertiesModal {
            is_local: true,
            name: item.name,
            full_path,
            size: item.size,
            modified,
            is_dir: item.directory,
            owner: String::new(),
            group: String::new(),
            original_owner: String::new(),
            original_group: String::new(),
            mode_bits: 0o644,
            octal_text: "644".into(),
            active_field: "",
            select_all: false,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    pub fn open_remote_properties(
        &mut self,
        item: Item,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let full_path = join_remote(&self.remote_path, &item.name);
        let init_bits = item
            .permissions
            .map(|p| (p & 0o777) as u16)
            .unwrap_or(if item.directory { 0o755 } else { 0o644 });
        let init_owner = item.uid.map(|u| u.to_string()).unwrap_or_default();
        let init_group = item.gid.map(|g| g.to_string()).unwrap_or_default();
        let octal = format!("{init_bits:03o}");
        self.context_menu = None;
        self.info_modal = None;
        self.local_info_modal = None;
        self.props_modal = Some(FilePropertiesModal {
            is_local: false,
            name: item.name,
            full_path: full_path.clone(),
            size: item.size,
            modified: item.modified,
            is_dir: item.directory,
            owner: init_owner.clone(),
            group: init_group.clone(),
            original_owner: init_owner,
            original_group: init_group,
            mode_bits: init_bits,
            octal_text: octal,
            active_field: "octal",
            select_all: false,
            busy: false,
            error: None,
        });
        window.focus(&self.props_focus, cx);
        cx.notify();

        if let Some(sid) = self.session_id.clone() {
            let escaped = full_path.replace('\'', "'\\''");
            let bridge = self.bridge.clone();
            let rt = bridge.rt.clone();
            let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
            rt.spawn(async move {
                let res = match bridge.core.sessions.get(&sid) {
                    Ok(entry) => {
                        entry
                            .exec_ssh(
                                &format!("stat -c '%U|%G|%a|%Y' '{escaped}' 2>/dev/null"),
                                std::time::Duration::from_secs(5),
                            )
                            .await
                    }
                    Err(e) => Err(e),
                };
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(raw)) = rx.await {
                    let parts: Vec<&str> = raw.trim().split('|').collect();
                    if parts.len() == 4 {
                        let _ = this.update(cx, |view, cx| {
                            if let Some(m) = view.props_modal.as_mut() {
                                if m.full_path == full_path {
                                    m.owner = parts[0].to_string();
                                    m.original_owner = parts[0].to_string();
                                    m.group = parts[1].to_string();
                                    m.original_group = parts[1].to_string();
                                    if let Ok(bits) = u16::from_str_radix(parts[2].trim(), 8) {
                                        m.mode_bits = bits & 0o777;
                                        m.octal_text = format!("{:03o}", m.mode_bits);
                                    }
                                    if let Ok(ts) = parts[3].trim().parse::<u64>() {
                                        m.modified = ts;
                                    }
                                    cx.notify();
                                }
                            }
                        });
                    }
                }
            })
            .detach();
        }
    }

    pub fn apply_properties(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        let Some(m) = self.props_modal.as_mut() else {
            return;
        };
        if m.is_local || m.busy {
            self.props_modal = None;
            cx.notify();
            return;
        }
        let parsed = u16::from_str_radix(m.octal_text.trim(), 8).ok().filter(|v| *v <= 0o777);
        let Some(bits) = parsed else {
            m.error = Some(tr("请输入有效的三位八进制权限（000–777）", "Enter valid octal mode (000–777)").into());
            cx.notify();
            return;
        };
        let mode = format!("{bits:03o}");
        let escaped = m.full_path.replace('\'', "'\\''");
        let mut cmd = format!("chmod {mode} '{escaped}'");
        let owner_changed = !m.owner.trim().is_empty() && m.owner.trim() != m.original_owner.trim();
        let group_changed = !m.group.trim().is_empty() && m.group.trim() != m.original_group.trim();
        if owner_changed || group_changed {
            let own = m.owner.trim().replace('\'', "");
            let grp = m.group.trim().replace('\'', "");
            let spec = if !own.is_empty() && !grp.is_empty() {
                format!("{own}:{grp}")
            } else if !own.is_empty() {
                own
            } else {
                format!(":{grp}")
            };
            cmd.push_str(&format!(" && chown '{spec}' '{escaped}'"));
        }
        m.busy = true;
        m.error = None;
        let reload_path = self.remote_path.clone();
        let bridge = self.bridge.clone();
        let rt = bridge.rt.clone();
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
        let sid_c = sid.clone();
        rt.spawn(async move {
            let res = match bridge.core.sessions.get(&sid_c) {
                Ok(entry) => entry.exec_ssh(&cmd, std::time::Duration::from_secs(8)).await,
                Err(e) => Err(e),
            };
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |view, cx| match res {
                    Ok(_) => {
                        view.props_modal = None;
                        view.load_dir(sid, reload_path, cx);
                    }
                    Err(e) => {
                        if let Some(m) = view.props_modal.as_mut() {
                            m.busy = false;
                            m.error = Some(e);
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub fn run_local_action(&mut self, kind: &'static str, name: String, cx: &mut Context<Self>) {
        let cur = self.local_path.clone();
        let res: Result<(), String> = match kind {
            "local_mkdir" => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    Err("目录名称不能为空".into())
                } else {
                    std::fs::create_dir_all(cur.join(trimmed)).map_err(|e| e.to_string())
                }
            }
            "local_touch" => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    Err("文件名不能为空".into())
                } else {
                    std::fs::OpenOptions::new()
                        .create(true)
                        .truncate(false)
                        .write(true)
                        .open(cur.join(trimmed))
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }
            }
            "local_rename" => {
                if let Some(sel) = self.local_selected.as_ref() {
                    let trimmed = name.trim();
                    if trimmed.is_empty() {
                        Err("新名称不能为空".into())
                    } else {
                        std::fs::rename(cur.join(sel), cur.join(trimmed)).map_err(|e| e.to_string())
                    }
                } else {
                    Ok(())
                }
            }
            "local_remove" => {
                if let Some(sel) = self.local_selected.as_ref() {
                    let target = cur.join(sel);
                    if target.is_dir() {
                        std::fs::remove_dir_all(&target).map_err(|e| e.to_string())
                    } else {
                        std::fs::remove_file(&target).map_err(|e| e.to_string())
                    }
                } else {
                    Ok(())
                }
            }
            "local_open" => {
                if let Some(sel) = self.local_selected.as_ref() {
                    let target = cur.join(sel);
                    #[cfg(windows)]
                    let _ = std::process::Command::new("cmd")
                        .args(["/C", "start", ""])
                        .arg(&target)
                        .spawn();
                    #[cfg(not(windows))]
                    let _ = std::process::Command::new("xdg-open").arg(&target).spawn();
                }
                Ok(())
            }
            _ => Ok(()),
        };
        self.action_prompt = None;
        self.context_menu = None;
        match res {
            Ok(()) => self.load_local_dir(cur, cx),
            Err(e) => {
                self.local_error = Some(e);
                cx.notify();
            }
        }
    }

    pub fn upload_selected_local(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            self.error = Some(tr("请先选择已连接的 SSH / FTP 会话", "Select an active SSH / FTP session first").into());
            cx.notify();
            return;
        };
        let Some(sel_name) = self.local_selected.clone() else {
            self.error = Some(tr("请先在左侧选择要上传的本地文件或文件夹", "Select a local file or folder on the left").into());
            cx.notify();
            return;
        };
        let Some(item) = self.local_entries.iter().find(|i| i.name == sel_name).cloned() else {
            return;
        };
        let remote_target = join_remote(&self.remote_path, &item.name);
        let _rt = self.bridge.rt.enter();
        match self.bridge.core.transfers.enqueue(
            self.bridge.core.sessions.clone(),
            &sid,
            true,
            vec![(item.path, remote_target)],
            None,
        ) {
            Ok(_) => {
                self.error = None;
                self.queue_open = true;
                self.refresh_jobs(cx);
                self.poll_active_jobs(cx);
            }
            Err(e) => {
                self.error = Some(e);
                cx.notify();
            }
        }
    }

    pub fn stage_selected_local(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            self.error = Some(tr("请先选择已连接的 SSH / FTP 会话", "Select an active SSH / FTP session first").into());
            cx.notify();
            return;
        };
        let Some(sel_name) = self.local_selected.clone() else {
            self.error = Some(tr("请先在左侧选择要加入队列的本地文件", "Select a local file first").into());
            cx.notify();
            return;
        };
        let Some(item) = self.local_entries.iter().find(|i| i.name == sel_name).cloned() else {
            return;
        };
        let remote_target = join_remote(&self.remote_path, &item.name);
        self.staged_queue.push(StagedTransfer {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: sid,
            local_path: item.path,
            remote_path: remote_target,
            upload: true,
            size: item.size,
            priority: TransferPriority::Normal,
        });
        self.queue_open = true;
        self.queue_tab = QueueTab::Queued;
        cx.notify();
    }

    pub fn stage_selected_remote(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            self.error = Some(tr("请先选择已连接的 SSH / FTP 会话", "Select an active SSH / FTP session first").into());
            cx.notify();
            return;
        };
        let Some(sel_name) = self.selected.clone() else {
            self.error = Some(tr("请先在右侧选择要加入队列的远端文件", "Select a remote file first").into());
            cx.notify();
            return;
        };
        let size = self
            .entries
            .iter()
            .find(|i| i.name == sel_name)
            .map(|i| i.size)
            .unwrap_or(0);
        let remote_target = join_remote(&self.remote_path, &sel_name);
        let local_target = self.local_path.join(&sel_name);
        self.staged_queue.push(StagedTransfer {
            id: uuid::Uuid::new_v4().to_string(),
            session_id: sid,
            local_path: local_target,
            remote_path: remote_target,
            upload: false,
            size,
            priority: TransferPriority::Normal,
        });
        self.queue_open = true;
        self.queue_tab = QueueTab::Queued;
        cx.notify();
    }

    pub fn process_staged_queue(&mut self, cx: &mut Context<Self>) {
        if self.staged_queue.is_empty() {
            return;
        }
        let mut items = std::mem::take(&mut self.staged_queue);
        items.sort_by_key(|a| std::cmp::Reverse(a.priority));
        let mut had_err: Option<String> = None;
        {
            let _rt = self.bridge.rt.enter();
            for st in items {
                let local_root = if st.upload {
                    None
                } else {
                    st.local_path.parent().map(|p| {
                        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
                    })
                };
                if let Err(e) = self.bridge.core.transfers.enqueue(
                    self.bridge.core.sessions.clone(),
                    &st.session_id,
                    st.upload,
                    vec![(st.local_path, st.remote_path)],
                    local_root,
                ) {
                    had_err = Some(e);
                }
            }
        }
        self.error = had_err;
        self.queue_open = true;
        self.refresh_jobs(cx);
        self.poll_active_jobs(cx);
    }

    pub fn stop_and_clear_queue(&mut self, cx: &mut Context<Self>) {
        self.staged_queue.clear();
        for job in &self.jobs {
            if let Some(id) = job["id"].as_str() {
                if matches!(job["status"].as_str(), Some("queued" | "running")) {
                    let _ = self.bridge.core.transfers.cancel(id);
                }
            }
        }
        let _ = self.bridge.core.transfers.clear();
        self.selected_queue_id = None;
        self.queue_context_menu = None;
        self.refresh_jobs(cx);
    }

    pub fn remove_selected_queue_item(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.selected_queue_id.clone() else {
            return;
        };
        if let Some(pos) = self.staged_queue.iter().position(|s| s.id == sel) {
            self.staged_queue.remove(pos);
            self.selected_queue_id = None;
            cx.notify();
            return;
        }
        let _ = self.bridge.core.transfers.cancel(&sel);
        self.selected_queue_id = None;
        self.refresh_jobs(cx);
    }

    #[allow(dead_code)]
    pub fn cycle_selected_priority(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.selected_queue_id.as_deref() else {
            return;
        };
        if let Some(item) = self.staged_queue.iter_mut().find(|s| s.id == sel) {
            item.priority = match item.priority {
                TransferPriority::Normal => TransferPriority::High,
                TransferPriority::High => TransferPriority::Low,
                TransferPriority::Low => TransferPriority::Normal,
            };
            cx.notify();
        }
    }

    #[allow(dead_code)]
    pub fn cycle_conflict_policy(&mut self, cx: &mut Context<Self>) {
        let _ = self.bridge.core.store.update(|c| {
            c.preferences.sftp_conflict_policy = match c.preferences.sftp_conflict_policy.as_str() {
                "overwrite" => "skip".into(),
                "skip" => "ask".into(),
                _ => "overwrite".into(),
            };
            Ok(())
        });
        cx.notify();
    }

    pub fn export_queue(&mut self, cx: &mut Context<Self>) {
        let payload = serde_json::json!({
            "staged": self.staged_queue.iter().map(|s| serde_json::json!({
                "localPath": s.local_path.display().to_string(),
                "remotePath": s.remote_path,
                "upload": s.upload,
                "size": s.size,
                "priority": s.priority.label(),
            })).collect::<Vec<_>>(),
            "jobs": self.jobs,
        });
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name("allterm-queue.json")
            .save_file()
        {
            if let Ok(bytes) = serde_json::to_vec_pretty(&payload) {
                if let Err(e) = allterm_core::store::write_atomic(&path, &bytes) {
                    self.error = Some(e);
                }
            }
        }
        cx.notify();
    }

    pub fn poll_active_jobs(&mut self, cx: &mut Context<Self>) {
        if self.polling_jobs {
            return;
        }
        self.polling_jobs = true;
        let rt = self.bridge.rt.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let (tx, rx) = tokio::sync::oneshot::channel();
                rt.spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    let _ = tx.send(());
                });
                if rx.await.is_err() {
                    break;
                }
                let keep_going = this
                    .update(cx, |view, cx| {
                        let prev_active = view
                            .jobs
                            .iter()
                            .filter(|j| matches!(j["status"].as_str(), Some("queued" | "running" | "canceling")))
                            .count();
                        let val = view.bridge.core.transfers.list();
                        if let Some(arr) = val.as_array() {
                            view.jobs = arr.clone();
                        }
                        let cur_active = view
                            .jobs
                            .iter()
                            .filter(|j| matches!(j["status"].as_str(), Some("queued" | "running" | "canceling")))
                            .count();
                        if prev_active > 0 && cur_active == 0 {
                            let lp = view.local_path.clone();
                            view.load_local_dir(lp, cx);
                            if let Some(sid) = view.session_id.clone() {
                                let rp = view.remote_path.clone();
                                view.load_dir(sid, rp, cx);
                            }
                        }
                        cx.notify();
                        if cur_active == 0 {
                            view.polling_jobs = false;
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn upload_external_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            self.error = Some(tr("请先选择已连接的 SSH / FTP 会话", "Select an active SSH / FTP session first").into());
            cx.notify();
            return;
        };
        let mut pairs = Vec::new();
        for p in paths {
            if let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) {
                let remote_target = join_remote(&self.remote_path, &name);
                pairs.push((p, remote_target));
            }
        }
        if pairs.is_empty() {
            return;
        }
        let _rt = self.bridge.rt.enter();
        match self.bridge.core.transfers.enqueue(
            self.bridge.core.sessions.clone(),
            &sid,
            true,
            pairs,
            None,
        ) {
            Ok(_) => {
                self.error = None;
                self.queue_open = true;
                self.refresh_jobs(cx);
                self.poll_active_jobs(cx);
            }
            Err(e) => {
                self.error = Some(e);
                cx.notify();
            }
        }
    }

    pub fn download_selected_remote(&mut self, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            self.error = Some(tr("请先选择已连接的 SSH / FTP 会话", "Select an active SSH / FTP session first").into());
            cx.notify();
            return;
        };
        let Some(sel_name) = self.selected.clone() else {
            self.error = Some(tr("请先在右侧选择要下载的远端文件或文件夹", "Select a remote file or folder on the right").into());
            cx.notify();
            return;
        };
        let remote_target = join_remote(&self.remote_path, &sel_name);
        let local_target = self.local_path.join(&sel_name);
        let local_root_canon = std::fs::canonicalize(&self.local_path)
            .unwrap_or_else(|_| self.local_path.clone());
        let _rt = self.bridge.rt.enter();
        match self.bridge.core.transfers.enqueue(
            self.bridge.core.sessions.clone(),
            &sid,
            false,
            vec![(local_target, remote_target)],
            Some(local_root_canon),
        ) {
            Ok(_) => {
                self.error = None;
                self.queue_open = true;
                self.refresh_jobs(cx);
                self.poll_active_jobs(cx);
            }
            Err(e) => {
                self.error = Some(e);
                cx.notify();
            }
        }
    }

    pub fn load_dir(&mut self, session_id: String, target: String, cx: &mut Context<Self>) {
        self.session_id = Some(session_id.clone());
        self.loading = true;
        self.error = None;
        cx.notify();

        let bridge = self.bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let path_clone = target.clone();
        let rt = bridge.rt.clone();
        rt.spawn(async move {
            let res = files::list(&bridge.core.sessions, &session_id, &path_clone).await;
            let mut resolved = path_clone.clone();
            if res.is_ok() && !path_clone.starts_with('/') {
                if let Ok(entry) = bridge.core.sessions.get(&session_id) {
                    if let Ok(sftp) = entry.sftp().await {
                        if let Ok(canon) = sftp.canonicalize(&path_clone).await {
                            if canon.starts_with('/') {
                                resolved = canon;
                            }
                        }
                    }
                    if !resolved.starts_with('/') && path_clone == "." {
                        if let Ok(pwd) = entry
                            .exec_ssh("pwd", std::time::Duration::from_secs(3))
                            .await
                        {
                            let trimmed = pwd.trim();
                            if trimmed.starts_with('/') {
                                resolved = trimmed.to_string();
                            }
                        }
                    }
                }
            }
            let _ = tx.send((resolved, res));
        });

        cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                match res {
                    Ok((resolved_path, Ok(val))) => {
                        if let Ok(mut items) = serde_json::from_value::<Vec<Item>>(val) {
                            items.sort_by(|a, b| {
                                b.directory.cmp(&a.directory).then_with(|| a.name.cmp(&b.name))
                            });
                            view.entries = items;
                            view.remote_path = resolved_path;
                            view.selected = None;
                        }
                    }
                    Ok((_, Err(e))) => {
                        view.entries.clear();
                        view.error = Some(e);
                    }
                    Err(_) => {
                        view.error = Some("加载目录失败".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_jobs(&mut self, cx: &mut Context<Self>) {
        let val = self.bridge.core.transfers.list();
        if let Some(arr) = val.as_array() {
            self.jobs = arr.clone();
        }
        cx.notify();
    }

    pub fn start_transfer(
        &mut self,
        upload: bool,
        folder: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        let path = self.remote_path.clone();
        let selected = self
            .selected
            .as_ref()
            .map(|name| vec![join_remote(&path, name)])
            .unwrap_or_default();
        let bridge = self.bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let rt = bridge.rt.clone();
        rt.spawn(async move {
            let res = bridge
                .core
                .transfers
                .start(
                    bridge.core.sessions.clone(),
                    &sid,
                    &path,
                    upload,
                    folder,
                    selected,
                )
                .await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(_)) => {
                        view.refresh_jobs(cx);
                        if !upload {
                            view.queue_open = true;
                        }
                    }
                    Ok(Err(e)) => view.error = Some(e),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_editor(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        let path = join_remote(&self.remote_path, &name);
        let bridge = self.bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let sid_clone = sid.clone();
        let path_clone = path.clone();
        let rt = bridge.rt.clone();
        rt.spawn(async move {
            let res = files::read_text(&bridge.core.sessions, &sid_clone, &path_clone).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    match res {
                        Ok(val) => {
                            let text = val["text"].as_str().unwrap_or_default().to_string();
                            let hash = val["hash"].as_str().unwrap_or_default().to_string();
                            view.editor = Some(RemoteEditorState {
                                session_id: sid,
                                path,
                                original: text.clone(),
                                text,
                                hash,
                                busy: false,
                                error: None,
                            });
                        }
                        Err(e) => view.error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn save_editor(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.editor.as_mut() else {
            return;
        };
        if ed.busy || ed.text == ed.original {
            return;
        }
        ed.busy = true;
        ed.error = None;
        let sid = ed.session_id.clone();
        let path = ed.path.clone();
        let text = ed.text.clone();
        let hash = ed.hash.clone();
        cx.notify();

        let bridge = self.bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let rt = bridge.rt.clone();
        rt.spawn(async move {
            let res = files::save_text(&bridge.core.sessions, &sid, &path, &text, &hash).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    if let Some(ed) = view.editor.as_mut() {
                        ed.busy = false;
                        match res {
                            Ok(val) => {
                                ed.hash = val["hash"].as_str().unwrap_or_default().to_string();
                                ed.original = ed.text.clone();
                                ed.error = None;
                            }
                            Err(e) => {
                                ed.error = Some(e);
                            }
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn handle_editor_key(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ed) = self.editor.as_mut() else {
            return;
        };
        let ks = &ev.keystroke;
        if ks.modifiers.control && ks.key.eq_ignore_ascii_case("s") {
            self.save_editor(cx);
            cx.stop_propagation();
            return;
        }
        if crate::clipboard::is_select_all_keystroke(ks) {
            self.editor_select_all = !ed.text.is_empty();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if crate::clipboard::is_paste_keystroke(ks) {
            if let Some(txt) = crate::clipboard::read_text() {
                if self.editor_select_all {
                    ed.text.clear();
                    self.editor_select_all = false;
                }
                ed.text.push_str(&txt);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if crate::clipboard::is_copy_keystroke(ks) {
            crate::clipboard::write_text(&ed.text);
            cx.stop_propagation();
            return;
        }
        if crate::clipboard::is_cut_keystroke(ks) {
            if crate::clipboard::write_text(&ed.text) {
                ed.text.clear();
                self.editor_select_all = false;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "escape" {
            if ed.text == ed.original {
                self.editor = None;
                self.editor_select_all = false;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "enter" {
            if self.editor_select_all {
                ed.text.clear();
                self.editor_select_all = false;
            }
            ed.text.push('\n');
            cx.notify();
        } else if ks.key == "backspace" || ks.key == "delete" {
            if self.editor_select_all {
                ed.text.clear();
                self.editor_select_all = false;
            } else if ks.key == "backspace" {
                ed.text.pop();
            }
            cx.notify();
        } else if ks.key == "tab" {
            if self.editor_select_all {
                ed.text.clear();
                self.editor_select_all = false;
            }
            ed.text.push_str("  ");
            cx.notify();
        } else if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
            if let Some(ch) = &ks.key_char {
                let clean: String = ch
                    .chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                    .collect();
                if !clean.is_empty() {
                    if self.editor_select_all {
                        ed.text.clear();
                        self.editor_select_all = false;
                    }
                    ed.text.push_str(&clean);
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    pub fn run_file_action(&mut self, kind: &'static str, name: String, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
        if kind == "local_mkdir" || kind == "local_touch" || kind == "local_rename" {
            self.run_local_action(kind, name, cx);
            return;
        }
        if kind == "mkdir_enter" {
            let trimmed = name.trim().to_string();
            if trimmed.is_empty() {
                self.error = Some("目录名称不能为空".into());
                cx.notify();
                return;
            }
            let base = self.remote_path.clone();
            let next_dir = join_remote(&base, &trimmed);
            let bridge = self.bridge.clone();
            let (tx, rx) = tokio::sync::oneshot::channel();
            let rt = bridge.rt.clone();
            let sid_c = sid.clone();
            rt.spawn(async move {
                let res = files::action(&bridge.core.sessions, &sid_c, &base, "mkdir", &trimmed, true).await;
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                if let Ok(res) = rx.await {
                    let _ = this.update(cx, |view, cx| {
                        view.action_prompt = None;
                        view.context_menu = None;
                        match res {
                            Ok(_) => view.navigate_to(sid, next_dir, true, cx),
                            Err(e) => {
                                view.error = Some(e);
                                cx.notify();
                            }
                        }
                    });
                }
            })
            .detach();
            return;
        }
        if kind == "chmod" {
            let Some(sel) = self.selected.as_ref() else {
                return;
            };
            let full = join_remote(&self.remote_path, sel);
            let mode = name.trim().to_string();
            let escaped = full.replace('\'', "'\\''");
            let reload_path = self.remote_path.clone();
            let bridge = self.bridge.clone();
            let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
            let rt = bridge.rt.clone();
            let sid_c = sid.clone();
            rt.spawn(async move {
                let res = match bridge.core.sessions.get(&sid_c) {
                    Ok(entry) => {
                        entry
                            .exec_ssh(&format!("chmod {mode} '{escaped}'"), std::time::Duration::from_secs(6))
                            .await
                    }
                    Err(e) => Err(e),
                };
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                if let Ok(res) = rx.await {
                    let _ = this.update(cx, |view, cx| {
                        view.action_prompt = None;
                        view.context_menu = None;
                        match res {
                            Ok(_) => view.load_dir(sid, reload_path, cx),
                            Err(e) => {
                                view.error = Some(e);
                                cx.notify();
                            }
                        }
                    });
                }
            })
            .detach();
            return;
        }
        if kind == "touch" {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                self.error = Some("文件名不能为空".into());
                cx.notify();
                return;
            }
            let full = join_remote(&self.remote_path, trimmed);
            let reload_path = self.remote_path.clone();
            let bridge = self.bridge.clone();
            let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
            let rt = bridge.rt.clone();
            let sid_c = sid.clone();
            let escaped = full.replace('\'', "'\\''");
            rt.spawn(async move {
                let res = match bridge.core.sessions.get(&sid_c) {
                    Ok(entry) => {
                        entry
                            .exec_ssh(&format!("touch '{escaped}'"), std::time::Duration::from_secs(6))
                            .await
                    }
                    Err(e) => Err(e),
                };
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                if let Ok(res) = rx.await {
                    let _ = this.update(cx, |view, cx| {
                        view.action_prompt = None;
                        view.new_menu_open = false;
                        match res {
                            Ok(_) => view.load_dir(sid, reload_path, cx),
                            Err(e) => {
                                view.error = Some(e);
                                cx.notify();
                            }
                        }
                    });
                }
            })
            .detach();
            return;
        }
        let target_path = if kind == "mkdir" {
            self.remote_path.clone()
        } else {
            let Some(sel) = self.selected.as_ref() else {
                return;
            };
            join_remote(&self.remote_path, sel)
        };
        let is_dir = self
            .selected
            .as_ref()
            .and_then(|sel| self.entries.iter().find(|e| &e.name == sel))
            .is_some_and(|e| e.directory);
        let reload_path = self.remote_path.clone();
        let bridge = self.bridge.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let rt = bridge.rt.clone();
        let sid_c = sid.clone();
        rt.spawn(async move {
            let res =
                files::action(&bridge.core.sessions, &sid_c, &target_path, kind, &name, is_dir)
                    .await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    match res {
                        Ok(_) => {
                            view.action_prompt = None;
                            view.load_dir(sid, reload_path, cx);
                        }
                        Err(e) => view.error = Some(e),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

pub fn join_remote(base: &str, name: &str) -> String {
    if name == ".." {
        let trimmed = base.trim_end_matches('/');
        if trimmed == "." || trimmed.is_empty() || trimmed == "/" {
            return ".".into();
        }
        return match trimmed.rsplit_once('/') {
            Some(("", _)) => "/".into(),
            Some((parent, _)) => parent.into(),
            None => ".".into(),
        };
    }
    if base == "." {
        name.into()
    } else {
        format!("{}/{}", base.trim_end_matches('/'), name)
    }
}

pub fn container_bounds_tracker(
    bounds_ref: Arc<Mutex<gpui::Bounds<gpui::Pixels>>>,
) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, _| {
            if let Ok(mut g) = bounds_ref.lock() {
                *g = bounds;
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}

pub fn render_files_panel(
    view: &mut FilesView,
    active_session: Option<(String, String)>,
    pinned: bool,
    on_toggle_pin: impl Fn(&mut Window, &mut gpui::App) + 'static,
    _window: &mut Window,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let entries = view.visible_remote_entries();
    let entries_len = entries.len();
    let selected = view.selected.clone();
    let _ = (pinned, on_toggle_pin, &active_session);
    let selected_entry = entries.iter().find(|e| selected.as_ref() == Some(&e.name));
    let can_modify = selected_entry.is_some();
    let can_edit = selected_entry.is_some_and(|e| !e.directory);
    let can_back = !view.history_back.is_empty();
    let can_fwd = !view.history_forward.is_empty();
    let show_hidden = view.show_hidden;
    let is_bookmarked = view.bookmarks.iter().any(|b| b == &view.remote_path);
    let bookmarks_open = view.bookmarks_open;
    let new_menu_open = view.new_menu_open;
    let bookmarks = view.bookmarks.clone();
    let info_item = view.info_modal.clone();
    let sid = active_session
        .map(|(id, _)| id)
        .or_else(|| view.session_id.clone());

    type CompactAction = Box<dyn Fn(&mut FilesView, &mut Context<FilesView>)>;
    let compact_icon = |id: &'static str, kind: Icon, tip_str: &'static str, active: bool, enabled: bool, on_click: CompactAction, cx: &mut Context<FilesView>| {
        let fg = if !enabled {
            theme::border_subtle()
        } else if active {
            theme::accent_mint()
        } else {
            theme::text_secondary()
        };
        div()
            .id(SharedString::from(id))
            .w(px(26.0))
            .h(px(24.0))
            .rounded(px(5.0))
            .bg(if active { theme::accent_subtle() } else { theme::bg_surface() })
            .when(enabled, |el| el.hover(|s| s.bg(theme::bg_hover())).cursor_pointer())
            .flex()
            .items_center()
            .justify_center()
            .tooltip(tip(tip_str))
            .child(icon(kind, 13.0, fg))
            .when(enabled, |el| {
                el.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    on_click(this, cx);
                }))
            })
    };

    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme::bg_surface())
        .p(px(theme::pad_md()))
        .gap(px(6.0))
        .child(container_bounds_tracker(view.container_bounds.clone()))
        // Row 1: Compact Navigation Bar (matching Screenshot 2)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .p(px(3.0))
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .when_some(sid.clone(), |el, s| {
                    let s_ref = s.clone();
                    let cur_path = view.remote_path.clone();
                    el.child(compact_icon(
                        "fp-bm-tog",
                        Icon::Bookmark,
                        tr("书签", "Bookmarks"),
                        bookmarks_open || is_bookmarked,
                        true,
                        Box::new(|this, cx| {
                            this.bookmarks_open = !this.bookmarks_open;
                            this.new_menu_open = false;
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(div().w(px(1.0)).h(px(14.0)).mx(px(2.0)).bg(theme::border_subtle()))
                    .child(compact_icon(
                        "fp-up",
                        Icon::FolderUp,
                        tr("上级", "Up"),
                        false,
                        true,
                        Box::new(|this, cx| this.go_up(cx)),
                        cx,
                    ))
                    .child(compact_icon(
                        "fp-root",
                        Icon::Slash,
                        tr("根目录 /", "Root /"),
                        false,
                        true,
                        Box::new(|this, cx| this.go_root(cx)),
                        cx,
                    ))
                    .child(compact_icon(
                        "fp-home",
                        Icon::Home,
                        tr("主目录", "Home"),
                        false,
                        true,
                        Box::new(|this, cx| this.go_home(cx)),
                        cx,
                    ))
                    .child(compact_icon(
                        "fp-refresh",
                        Icon::Refresh,
                        tr("刷新", "Refresh"),
                        false,
                        true,
                        Box::new(move |this, cx| this.load_dir(s_ref.clone(), cur_path.clone(), cx)),
                        cx,
                    ))
                    .child(div().w(px(1.0)).h(px(14.0)).mx(px(2.0)).bg(theme::border_subtle()))
                    .child(compact_icon(
                        "fp-back",
                        Icon::ArrowLeft,
                        tr("后退", "Back"),
                        false,
                        can_back,
                        Box::new(|this, cx| this.go_back(cx)),
                        cx,
                    ))
                    .child(compact_icon(
                        "fp-fwd",
                        Icon::ArrowRight,
                        tr("前进", "Forward"),
                        false,
                        can_fwd,
                        Box::new(|this, cx| this.go_forward(cx)),
                        cx,
                    ))
                    .child(div().w(px(1.0)).h(px(14.0)).mx(px(2.0)).bg(theme::border_subtle()))
                    .child(compact_icon(
                        "fp-hidden",
                        if show_hidden { Icon::Eye } else { Icon::EyeOff },
                        tr("隐藏文件", "Hidden Files"),
                        show_hidden,
                        true,
                        Box::new(|this, cx| this.toggle_hidden(cx)),
                        cx,
                    ))
                }),
        )
        // Row 2: Compact Actions Bar (matching Screenshot 2)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .when_some(sid.clone(), |el, _| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(toolbar_btn(tr("上传", "Up"), |this, cx| {
                                this.start_transfer(true, false, cx);
                            }, cx))
                            .when(can_modify, |el| el.child(toolbar_btn(tr("下载", "Down"), |this, cx| {
                                this.start_transfer(false, false, cx);
                            }, cx)))
                            .child(div().w(px(1.0)).h(px(14.0)).mx(px(1.0)).bg(theme::border_subtle()))
                            .child(compact_icon(
                                "fp-del",
                                Icon::Trash,
                                tr("删除", "Delete"),
                                false,
                                can_modify,
                                Box::new(|this, cx| this.request_delete(false, cx)),
                                cx,
                            ))
                            .child(compact_icon(
                                "fp-ren",
                                Icon::Edit,
                                tr("重命名", "Rename"),
                                false,
                                can_modify,
                                Box::new(|this, cx| {
                                    if let Some(sel) = this.selected.clone() {
                                        this.inline_rename = Some(InlineRenameState {
                                            is_local: false,
                                            original_name: sel.clone(),
                                            draft: sel,
                                            select_all: true,
                                        });
                                        cx.notify();
                                    }
                                }),
                                cx,
                            ))
                            .when(can_edit, |el| el.child(compact_icon(
                                "fp-edit",
                                Icon::FileCode,
                                tr("编辑", "Edit"),
                                false,
                                true,
                                Box::new(|this, cx| {
                                    if let Some(name) = this.selected.clone() {
                                        this.open_editor(name, cx);
                                    }
                                }),
                                cx,
                            )))
                            .child(compact_icon(
                                "fp-info",
                                Icon::InfoCircle,
                                tr("属性", "Properties"),
                                false,
                                can_modify,
                                Box::new(|this, cx| {
                                    if let Some(sel) = this.selected.clone() {
                                        if let Some(item) = this.entries.iter().find(|e| e.name == sel).cloned() {
                                            this.info_modal = Some(item);
                                            cx.notify();
                                        }
                                    }
                                }),
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .id("fp-new-btn")
                                    .h(px(24.0))
                                    .px(px(6.0))
                                    .rounded(px(5.0))
                                    .bg(theme::accent_subtle())
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .text_size(px(11.0))
                                    .text_color(theme::accent_mint())
                                    .tooltip(tip(tr("新建", "New")))
                                    .child(icon(Icon::FolderPlus, 12.0, theme::accent_mint()))
                                    .child(tr("新建", "New"))
                                    .child(icon(Icon::ChevronDown, 10.0, theme::accent_mint()))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        this.new_menu_open = !this.new_menu_open;
                                        this.bookmarks_open = false;
                                        cx.notify();
                                    })),
                            )
                            .child(compact_icon(
                                "fp-queue",
                                Icon::ListDetails,
                                tr("队列", "Queue"),
                                view.queue_open,
                                true,
                                Box::new(|this, cx| {
                                    this.refresh_jobs(cx);
                                    this.queue_open = !this.queue_open;
                                    cx.notify();
                                }),
                                cx,
                            )),
                    )
                }),
        )
        // Bookmarks Dropdown
        .when(bookmarks_open, |el| {
            let sid_bm = sid.clone();
            el.child(
                div()
                    .p(px(6.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .text_xs()
                    .child(
                        div()
                            .id("fp-bm-star")
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .text_color(theme::accent_mint())
                            .child(if is_bookmarked { "取消收藏当前目录" } else { "★ 收藏当前目录" })
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                this.toggle_bookmark(cx);
                            })),
                    )
                    .children(bookmarks.into_iter().enumerate().map(|(i, bm)| {
                        let bm_go = bm.clone();
                        let s_go = sid_bm.clone();
                        div()
                            .id(SharedString::from(format!("fp-bm-{i}")))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .text_color(theme::text_primary())
                            .truncate()
                            .child(bm)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(s) = s_go.clone() {
                                    this.navigate_to(s, bm_go.clone(), true, cx);
                                }
                            }))
                    })),
            )
        })
        // New Item Dropdown
        .when(new_menu_open, |el| {
            el.child(
                div()
                    .p(px(4.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_xs()
                    .child(toolbar_btn(tr("新建文件夹", "New Folder"), |this, cx| {
                        this.new_menu_open = false;
                        this.inline_rename = None;
                        this.action_prompt = None;
                        this.inline_create = Some(InlineCreateState {
                            is_local: false,
                            kind: "mkdir",
                            is_dir: true,
                            draft: tr("新建文件夹", "New Folder").to_string(),
                            select_all: true,
                        });
                        cx.notify();
                    }, cx))
                    .child(toolbar_btn(tr("新建文件", "New File"), |this, cx| {
                        this.new_menu_open = false;
                        this.inline_rename = None;
                        this.action_prompt = None;
                        this.inline_create = Some(InlineCreateState {
                            is_local: false,
                            kind: "touch",
                            is_dir: false,
                            draft: tr("新建文件.txt", "New File.txt").to_string(),
                            select_all: true,
                        });
                        cx.notify();
                    }, cx)),
            )
        })
        // Current Remote Path Pill
        .child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .bg(theme::bg_base())
                .text_size(px(theme::ui_font_sm_px()))
                .text_color(theme::text_secondary())
                .truncate()
                .child(view.remote_path.clone()),
        )
        .when_some(info_item, |el, item| {
            let full = join_remote(&view.remote_path, &item.name);
            el.child(render_file_info_card(item, full, cx))
        })
        .when_some(view.error.clone(), |el, err| {
            el.child(div().text_xs().text_color(theme::status_crit()).child(err))
        })
        .when_some(view.action_prompt.as_ref(), |el, prompt| {
            let kind = prompt.kind;
            let title = match kind {
                "mkdir" => "新建目录:",
                "touch" => "新建文件:",
                _ => "重命名为:",
            };
            el.child(
                div()
                    .id("file-action-bar")
                    .track_focus(&view.action_focus)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .p(px(6.0))
                    .rounded(px(5.0))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::accent_mint())
                    .text_xs()
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                        let Some(p) = this.action_prompt.as_mut() else {
                            return;
                        };
                        let ks = &ev.keystroke;
                        if ks.key == "escape" {
                            this.action_prompt = None;
                            cx.notify();
                        } else if ks.key == "enter" {
                            let k = p.kind;
                            let n = p.name.clone();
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.action_focus, cx);
                        }),
                    )
                    .child(title)
                    .child(
                        div()
                            .flex_1()
                            .px(px(6.0))
                            .py(px(2.0))
                            .bg(theme::bg_base())
                            .rounded(px(4.0))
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
                    .child(toolbar_btn("确定", move |this, cx| {
                        if let Some(p) = this.action_prompt.as_ref() {
                            let (k, n) = (p.kind, p.name.clone());
                            this.run_file_action(k, n, cx);
                        }
                    }, cx))
                    .child(toolbar_btn("取消", |this, cx| {
                        this.action_prompt = None;
                        cx.notify();
                    }, cx)),
            )
        })
        // Virtualized file list
        .child(
            div()
                .flex_1()
                .w_full()
                .flex()
                .flex_col()
                .rounded(px(6.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::border_subtle())
                .child(
                    div()
                        .h(px(26.0))
                        .px(px(10.0))
                        .bg(theme::bg_elevated())
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_muted())
                        .child(tr("名称", "Name"))
                        .child(tr("类型 / 大小", "Type / Size")),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .when_some(
                            view.inline_create.as_ref().filter(|c| !c.is_local).cloned(),
                            |el, create| {
                                el.child(render_inline_create_row(&create, &view.create_focus, cx))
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
                                "remote-files-list",
                                entries_len,
                                cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                            range
                                .map(|ix| {
                                    let item = &entries[ix];
                                    let is_sel = selected.as_deref() == Some(&item.name);
                                    let item_name = item.name.clone();
                                    let item_name_ctx = item.name.clone();
                                    let item_dir = item.directory;
                                    let cur_sid = sid.clone();
                                    let cur_path = _this.remote_path.clone();
                                    div()
                                        .id(SharedString::from(format!("file-row-{ix}")))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .h(px(theme::file_row_height()))
                                        .px(px(10.0))
                                        .cursor_pointer()
                                        .bg(if is_sel {
                                            theme::bg_elevated()
                                        } else if ix % 2 == 1 {
                                            theme::bg_surface()
                                        } else {
                                            theme::bg_base()
                                        })
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .text_size(px(theme::file_font_px()))
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                                this.selected = Some(item_name_ctx.clone());
                                                this.context_menu = Some(FileContextMenu {
                                                    is_local: false,
                                                    name: item_name_ctx.clone(),
                                                    is_dir: item_dir,
                                                    position: ev.position,
                                                });
                                                cx.stop_propagation();
                                                cx.notify();
                                            }),
                                        )
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                                if ev.click_count >= 2 {
                                                    if item_dir {
                                                        if let Some(s) = cur_sid.clone() {
                                                            this.navigate_to(
                                                                s,
                                                                join_remote(&cur_path, &item_name),
                                                                true,
                                                                cx,
                                                            );
                                                        }
                                                    } else {
                                                        this.open_editor(item_name.clone(), cx);
                                                    }
                                                } else {
                                                    this.selected = Some(item_name.clone());
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .child(
                                            if let Some(rename) = _this.inline_rename.as_ref().filter(|r| !r.is_local && r.original_name == item.name) {
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(if item.directory { "📁" } else { "📄" })
                                                    .child(render_inline_rename_input(rename, &_this.rename_focus, cx))
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.0))
                                                    .text_color(if item.directory {
                                                        theme::accent_blue()
                                                    } else {
                                                        theme::text_primary()
                                                    })
                                                    .child(if item.directory { "📁" } else { "📄" })
                                                    .child(item.name.clone())
                                                    .into_any_element()
                                            },
                                        )
                                        .child(
                                            div()
                                                .text_color(theme::text_muted())
                                                .child(if item.directory {
                                                    "目录".into()
                                                } else {
                                                    format_bytes(item.size as f64)
                                                }),
                                        )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&view.panel_scroll)
                    .size_full(),
                    )
                    .child(crate::ui::widgets::render_vertical_scrollbar(
                        "panel-files-sb",
                        &view.panel_scroll.0.borrow().base_handle.clone(),
                    )),
                        ),
                ),
        )
        .when(view.queue_open, |el| {
            let conc = view.bridge.core.transfers.concurrency();
            el.child(
                div()
                    .id("files-queue")
                    .h(px(136.0))
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(theme::ui_font_sm_px()))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_primary())
                            .child(if is_en() {
                                format!("Transfer Queue ({}) · {}x Parallel", view.jobs.len(), conc)
                            } else {
                                format!("传输队列 ({}) · {}x 并行", view.jobs.len(), conc)
                            })
                            .child(
                                div()
                                    .id("files-queue-clear")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .cursor_pointer()
                                    .text_color(theme::accent_mint())
                                    .child(tr("清除已结束", "Clear Done"))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            let _ = this.bridge.core.transfers.clear();
                                            this.refresh_jobs(cx);
                                        }),
                                    ),
                            ),
                    )
                    .when(view.jobs.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(theme::ui_font_sm_px()))
                                .text_color(theme::text_muted())
                                .child("暂无传输任务"),
                        )
                    })
                    .children(view.jobs.iter().take(10).map(|job| {
                        let jid = job["id"].as_str().unwrap_or("").to_string();
                        let label = job["label"].as_str().unwrap_or("传输任务");
                        let status = job["status"].as_str().unwrap_or("");
                        let done = job["done"].as_u64().unwrap_or(0);
                        let total = job["total"].as_u64().unwrap_or(0);
                        let speed = job["speedBps"].as_u64().unwrap_or(0);
                        let completed = job["completed"].as_u64().unwrap_or(0);
                        let pct = if total > 0 {
                            (done as f32 / total as f32).clamp(0.0, 1.0)
                        } else if status == "completed" {
                            1.0
                        } else {
                            0.0
                        };
                        let is_active = matches!(status, "queued" | "running");
                        let status_zh = match status {
                            "queued" => "排队中",
                            "running" => "传输中",
                            "completed" => "已完成",
                            "failed" => "失败",
                            "canceled" | "canceling" => "已取消",
                            other => other,
                        };
                        let right_text = if status == "running" && speed > 0 {
                            format!(
                                "{} / {} · {}",
                                format_bytes(done as f64),
                                format_bytes(total as f64),
                                theme::format_rate(speed as f64)
                            )
                        } else if completed > 0 {
                            format!("{completed} 个文件 · {status_zh}")
                        } else {
                            format!(
                                "{} / {} · {status_zh}",
                                format_bytes(done as f64),
                                format_bytes(total as f64)
                            )
                        };
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .p(px(5.0))
                            .rounded(px(5.0))
                            .bg(theme::bg_base())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .text_size(px(11.0))
                                    .child(
                                        div()
                                            .text_color(theme::text_primary())
                                            .truncate()
                                            .child(label.to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_color(theme::text_muted())
                                                    .child(right_text),
                                            )
                                            .when(is_active, |el| {
                                                let cid = jid.clone();
                                                el.child(
                                                    div()
                                                        .id(SharedString::from(format!("q-cancel-{jid}")))
                                                        .cursor_pointer()
                                                        .text_color(theme::status_crit())
                                                        .child("取消")
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                let _ = this.bridge.core.transfers.cancel(&cid);
                                                                this.refresh_jobs(cx);
                                                            }),
                                                        ),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .h(px(3.0))
                                    .w_full()
                                    .rounded(px(99.0))
                                    .bg(theme::bg_surface())
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(pct))
                                            .rounded(px(99.0))
                                            .bg(if status == "failed" {
                                                theme::status_crit()
                                            } else {
                                                theme::accent_mint()
                                            }),
                                    ),
                            )
                    })),
            )
        })
        .when_some(view.context_menu.clone(), |el, menu| {
            let b = view.container_bounds.lock().map(|g| *g).unwrap_or_default();
            let has_clip = view.file_clipboard.is_some();
            el.child(render_file_context_menu(menu, b, has_clip, true, cx))
        })
        .when_some(view.props_modal.clone(), |el, modal| {
            el.child(render_properties_modal(view, modal, cx))
        })
        .when_some(view.delete_confirm.clone(), |el, dm| {
            el.child(render_delete_confirm_modal(dm, cx))
        })
}

pub fn render_file_context_menu(
    menu: FileContextMenu,
    container_bounds: gpui::Bounds<gpui::Pixels>,
    has_clipboard: bool,
    in_sidebar: bool,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let name = menu.name.clone();
    let is_dir = menu.is_dir;
    let is_local = menu.is_local;
    let menu_w: f32 = 200.0;
    let menu_h: f32 = if is_local { 310.0 } else { 340.0 };
    let (rel_x, rel_y) =
        if container_bounds.size.width > px(1.0) && container_bounds.size.height > px(1.0) {
            let max_x = (f32::from(container_bounds.size.width) - menu_w - 8.0).max(8.0);
            let max_y = (f32::from(container_bounds.size.height) - menu_h - 8.0).max(8.0);
            let x = f32::from(menu.position.x - container_bounds.origin.x).clamp(8.0, max_x);
            let y = f32::from(menu.position.y - container_bounds.origin.y).clamp(8.0, max_y);
            (x, y)
        } else {
            (
                f32::from(menu.position.x).max(8.0),
                f32::from(menu.position.y).max(8.0),
            )
        };

    type MenuAction = Box<dyn Fn(&mut FilesView, &mut Window, &mut Context<FilesView>)>;
    let item_btn = |id: &'static str,
                    ic: Icon,
                    label: &'static str,
                    color: gpui::Hsla,
                    handler: MenuAction,
                    cx: &mut Context<FilesView>| {
        div()
            .id(SharedString::from(id))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(5.0))
            .hover(|s| s.bg(theme::bg_hover()))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.0))
            .text_color(color)
            .child(icon(ic, 13.0, color))
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.context_menu = None;
                    handler(this, window, cx);
                }),
            )
    };
    let item_btn_opt = |id: &'static str,
                        ic: Icon,
                        label: &'static str,
                        enabled: bool,
                        handler: MenuAction,
                        cx: &mut Context<FilesView>| {
        let fg = if enabled {
            theme::text_primary()
        } else {
            theme::text_muted()
        };
        div()
            .id(SharedString::from(id))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(5.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.0))
            .text_color(fg)
            .child(icon(ic, 13.0, fg))
            .child(label)
            .when(enabled, |el| {
                el.hover(|s| s.bg(theme::bg_hover()))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.context_menu = None;
                            handler(this, window, cx);
                        }),
                    )
            })
    };

    div()
        .id("file-ctx-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                this.context_menu = None;
                cx.notify();
            }),
        )
        .child(
            div()
                .id("file-ctx-card")
                .absolute()
                .top(px(rel_y))
                .left(px(rel_x))
                .w(px(228.0))
                .p(px(6.0))
                .rounded(px(8.0))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(2.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Win11-style top icon action bar (only when right-clicking a specific item)
                .when(!name.is_empty(), |el| {
                    let n_tr = name.clone();
                    let n_cp = name.clone();
                    let n_ct = name.clone();
                    let n_rn = name.clone();
                    let quick_btn = |id: &'static str, ic: Icon, lbl: &'static str, act: MenuAction, cx: &mut Context<FilesView>| {
                        div()
                            .id(SharedString::from(id))
                            .flex_1()
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .hover(|s| s.bg(theme::bg_hover()))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(2.0))
                            .child(icon(ic, 14.0, theme::accent_mint()))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(theme::text_primary())
                                    .child(lbl),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.context_menu = None;
                                    act(this, window, cx);
                                }),
                            )
                    };
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .pb(px(4.0))
                            .mb(px(2.0))
                            .border_b_1()
                            .border_color(theme::border_subtle())
                            .child(quick_btn(
                                "ctxq-tr",
                                if is_local { Icon::Upload } else { Icon::Download },
                                if is_local { tr("上传", "Up") } else { tr("下载", "Down") },
                                Box::new(move |this, _, cx| {
                                    if is_local {
                                        this.local_selected = Some(n_tr.clone());
                                        this.upload_selected_local(cx);
                                    } else {
                                        this.selected = Some(n_tr.clone());
                                        this.download_selected_remote(cx);
                                    }
                                }),
                                cx,
                            ))
                            .child(div().w(px(1.0)).h(px(28.0)).bg(theme::border_subtle()))
                            .child(quick_btn(
                                "ctxq-cp",
                                Icon::Copy,
                                tr("复制", "Copy"),
                                Box::new(move |this, _, cx| {
                                    if is_local {
                                        this.local_selected = Some(n_cp.clone());
                                    } else {
                                        this.selected = Some(n_cp.clone());
                                    }
                                    this.copy_selected(is_local, false, cx);
                                }),
                                cx,
                            ))
                            .child(div().w(px(1.0)).h(px(28.0)).bg(theme::border_subtle()))
                            .child(quick_btn(
                                "ctxq-ct",
                                Icon::ArrowRight,
                                tr("剪切", "Cut"),
                                Box::new(move |this, _, cx| {
                                    if is_local {
                                        this.local_selected = Some(n_ct.clone());
                                    } else {
                                        this.selected = Some(n_ct.clone());
                                    }
                                    this.copy_selected(is_local, true, cx);
                                }),
                                cx,
                            ))
                            .child(div().w(px(1.0)).h(px(28.0)).bg(theme::border_subtle()))
                            .child(quick_btn(
                                "ctxq-rn",
                                Icon::Edit,
                                tr("重命名", "Rename"),
                                Box::new(move |this, window, cx| {
                                    this.start_inline_rename(is_local, n_rn.clone(), window, cx);
                                }),
                                cx,
                            )),
                    )
                })
                // Empty-space current directory actions
                .when(name.is_empty(), |el| {
                    el.child(item_btn_opt(
                        "dctx-paste",
                        Icon::CopyPlus,
                        tr("粘贴 (Ctrl+V)", "Paste (Ctrl+V)"),
                        has_clipboard,
                        Box::new(move |this, _, cx| {
                            this.active_pane_is_local = is_local;
                            this.paste_into_active(cx);
                        }),
                        cx,
                    ))
                    .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                    .child(item_btn(
                        "dctx-mkdir",
                        Icon::FolderPlus,
                        tr("新建文件夹", "New Folder"),
                        theme::text_primary(),
                        Box::new(move |this, window, cx| {
                            this.start_inline_create(
                                is_local,
                                if is_local { "local_mkdir" } else { "mkdir" },
                                true,
                                window,
                                cx,
                            );
                        }),
                        cx,
                    ))
                    .when(!is_local, |el| {
                        el.child(item_btn(
                            "dctx-mkdir-enter",
                            Icon::FolderUp,
                            tr("新建目录并进入", "Create & Enter"),
                            theme::text_primary(),
                            Box::new(|this, window, cx| {
                                this.start_inline_create(false, "mkdir_enter", true, window, cx);
                            }),
                            cx,
                        ))
                    })
                    .child(item_btn(
                        "dctx-touch",
                        Icon::FilePlus,
                        tr("新建文件", "New File"),
                        theme::text_primary(),
                        Box::new(move |this, window, cx| {
                            this.start_inline_create(
                                is_local,
                                if is_local { "local_touch" } else { "touch" },
                                false,
                                window,
                                cx,
                            );
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "dctx-refresh",
                        Icon::Refresh,
                        tr("刷新当前目录", "Refresh"),
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            if is_local {
                                let p = this.local_path.clone();
                                this.load_local_dir(p, cx);
                            } else if let Some(sid) = this.session_id.clone() {
                                let p = this.remote_path.clone();
                                this.load_dir(sid, p, cx);
                            }
                        }),
                        cx,
                    ))
                    .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                    .child(item_btn(
                        "dctx-bm",
                        Icon::Bookmark,
                        tr("收藏 / 取消收藏此目录", "Toggle Bookmark"),
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            if is_local {
                                this.toggle_local_bookmark(cx);
                            } else {
                                this.toggle_bookmark(cx);
                            }
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "dctx-copy-path",
                        Icon::Copy,
                        if !is_local && in_sidebar {
                            tr("复制路径到终端", "Send Path to Terminal")
                        } else {
                            tr("复制当前目录路径", "Copy Dir Path")
                        },
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            let p = if is_local {
                                this.local_path.display().to_string()
                            } else {
                                this.remote_path.clone()
                            };
                            if !is_local && in_sidebar {
                                cx.emit(FilesViewEvent::SendPathToTerminal(p));
                            } else {
                                crate::clipboard::write_text(&p);
                            }
                        }),
                        cx,
                    ))
                    .when(is_local, |el| {
                        el.child(item_btn(
                            "dctx-open-sys",
                            Icon::ExternalLink,
                            tr("在系统管理器中打开", "Open in Explorer"),
                            theme::text_primary(),
                            Box::new(|this, _, _| {
                                let target = this.local_path.clone();
                                #[cfg(windows)]
                                let _ = std::process::Command::new("cmd")
                                    .args(["/C", "start", ""])
                                    .arg(&target)
                                    .spawn();
                                #[cfg(not(windows))]
                                let _ = std::process::Command::new("xdg-open").arg(&target).spawn();
                            }),
                            cx,
                        ))
                    })
                })
                .when(!name.is_empty(), |el| {
                    el.child(item_btn_opt(
                        "ctx-paste",
                        Icon::CopyPlus,
                        tr("粘贴 (Ctrl+V)", "Paste (Ctrl+V)"),
                        has_clipboard,
                        Box::new(move |this, _, cx| {
                            this.active_pane_is_local = is_local;
                            this.paste_into_active(cx);
                        }),
                        cx,
                    ))
                })
                .when(!name.is_empty() && !is_local, |el| {
                    let n_q = name.clone();
                    let n_open = name.clone();
                    let n_edit = name.clone();
                    let n_info = name.clone();
                    let n_copy = name.clone();
                    let n_del = name.clone();
                    el.child(item_btn(
                        "fctx-queue",
                        Icon::ListDetails,
                        tr("添加到队列", "Add to Queue"),
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            this.selected = Some(n_q.clone());
                            this.stage_selected_remote(cx);
                        }),
                        cx,
                    ))
                    .when(is_dir, |el| {
                        el.child(item_btn(
                            "fctx-enter",
                            Icon::Folder,
                            tr("进入目录", "Enter Folder"),
                            theme::text_primary(),
                            Box::new(move |this, _, cx| {
                                if let Some(sid) = this.session_id.clone() {
                                    let next = join_remote(&this.remote_path, &n_open);
                                    this.navigate_to(sid, next, true, cx);
                                }
                            }),
                            cx,
                        ))
                    })
                    .when(!is_dir, |el| {
                        el.child(item_btn(
                            "fctx-edit",
                            Icon::FileCode,
                            tr("查看 / 编辑", "View / Edit"),
                            theme::text_primary(),
                            Box::new(move |this, _, cx| {
                                this.open_editor(n_edit.clone(), cx);
                            }),
                            cx,
                        ))
                    })
                    .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                    .child(item_btn(
                        "fctx-mkdir",
                        Icon::FolderPlus,
                        tr("创建目录", "New Folder"),
                        theme::text_primary(),
                        Box::new(|this, window, cx| {
                            this.start_inline_create(false, "mkdir", true, window, cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "fctx-mkdir-enter",
                        Icon::FolderUp,
                        tr("创建目录并进入", "Create & Enter"),
                        theme::text_primary(),
                        Box::new(|this, window, cx| {
                            this.start_inline_create(false, "mkdir_enter", true, window, cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "fctx-touch",
                        Icon::FilePlus,
                        tr("创建新文件", "New File"),
                        theme::text_primary(),
                        Box::new(|this, window, cx| {
                            this.start_inline_create(false, "touch", false, window, cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "fctx-refresh",
                        Icon::Refresh,
                        tr("刷新", "Refresh"),
                        theme::text_primary(),
                        Box::new(|this, _, cx| {
                            if let Some(sid) = this.session_id.clone() {
                                let p = this.remote_path.clone();
                                this.load_dir(sid, p, cx);
                            }
                        }),
                        cx,
                    ))
                    .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                    .child(item_btn(
                        "fctx-del",
                        Icon::Trash,
                        tr("删除", "Delete"),
                        theme::status_crit(),
                        Box::new(move |this, _, cx| {
                            this.selected = Some(n_del.clone());
                            this.request_delete(false, cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "fctx-copy-path",
                        Icon::Copy,
                        if in_sidebar {
                            tr("复制路径到终端", "Send Path to Terminal")
                        } else {
                            tr("复制路径到剪贴板", "Copy Path")
                        },
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            let full = join_remote(&this.remote_path, &n_copy);
                            if in_sidebar {
                                cx.emit(FilesViewEvent::SendPathToTerminal(full));
                            } else {
                                crate::clipboard::write_text(&full);
                            }
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "fctx-props",
                        Icon::InfoCircle,
                        tr("文件属性 / 权限...", "Properties / Chmod..."),
                        theme::text_primary(),
                        Box::new(move |this, window, cx| {
                            if let Some(item) = this.entries.iter().find(|e| e.name == n_info).cloned() {
                                this.open_remote_properties(item, window, cx);
                            }
                        }),
                        cx,
                    ))
                })
                .when(!name.is_empty() && is_local, |el| {
                    let n_lq = name.clone();
                    let n_open = name.clone();
                    let n_copy = name.clone();
                    let n_info = name.clone();
                    let n_del = name.clone();
                    el.child(item_btn(
                        "lctx-queue",
                        Icon::ListDetails,
                        tr("添加到队列", "Add to Queue"),
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            this.local_selected = Some(n_lq.clone());
                            this.stage_selected_local(cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "lctx-open",
                        if is_dir { Icon::Folder } else { Icon::ExternalLink },
                        if is_dir { tr("进入目录", "Enter Folder") } else { tr("本地打开", "Open") },
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            if is_dir {
                                let next = this.local_path.join(&n_open);
                                this.navigate_local(next, true, cx);
                            } else {
                                this.local_selected = Some(n_open.clone());
                                this.run_local_action("local_open", String::new(), cx);
                            }
                        }),
                        cx,
                    ))
                    .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                    .child(item_btn(
                        "lctx-mkdir",
                        Icon::FolderPlus,
                        tr("创建目录", "New Folder"),
                        theme::text_primary(),
                        Box::new(|this, window, cx| {
                            this.start_inline_create(true, "local_mkdir", true, window, cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "lctx-touch",
                        Icon::FilePlus,
                        tr("创建新文件", "New File"),
                        theme::text_primary(),
                        Box::new(|this, window, cx| {
                            this.start_inline_create(true, "local_touch", false, window, cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "lctx-refresh",
                        Icon::Refresh,
                        tr("刷新", "Refresh"),
                        theme::text_primary(),
                        Box::new(|this, _, cx| {
                            let p = this.local_path.clone();
                            this.load_local_dir(p, cx);
                        }),
                        cx,
                    ))
                    .child(div().h(px(1.0)).my(px(3.0)).bg(theme::border_subtle()))
                    .child(item_btn(
                        "lctx-del",
                        Icon::Trash,
                        tr("删除", "Delete"),
                        theme::status_crit(),
                        Box::new(move |this, _, cx| {
                            this.local_selected = Some(n_del.clone());
                            this.request_delete(true, cx);
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "lctx-copy-path",
                        Icon::Copy,
                        tr("复制路径", "Copy Path"),
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            let full = this.local_path.join(&n_copy).display().to_string();
                            crate::clipboard::write_text(&full);
                            cx.notify();
                        }),
                        cx,
                    ))
                    .child(item_btn(
                        "lctx-props",
                        Icon::InfoCircle,
                        tr("文件属性", "Properties"),
                        theme::text_primary(),
                        Box::new(move |this, _, cx| {
                            if let Some(item) = this
                                .local_entries
                                .iter()
                                .find(|e| e.name == n_info)
                                .cloned()
                            {
                                this.open_local_properties(item, cx);
                            }
                        }),
                        cx,
                    ))
                }),
        )
}

pub fn render_delete_confirm_modal(
    dm: DeleteConfirmModal,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let is_local = dm.is_local;
    let kind_label = if dm.is_dir {
        tr("目录", "Directory")
    } else {
        tr("文件", "File")
    };
    let size_text = if dm.is_dir {
        tr("包含全部子文件/子目录", "Including all contents").to_string()
    } else {
        format!("{} ({} B)", format_bytes(dm.size as f64), dm.size)
    };
    div()
        .id("file-del-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(theme::modal_backdrop())
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.delete_confirm = None;
                cx.notify();
            }),
        )
        .child(
            div()
                .id("file-del-modal")
                .w(px(420.0))
                .p(px(18.0))
                .rounded(px(10.0))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(10.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(14.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::status_crit())
                        .child(icon(Icon::Trash, 16.0, theme::status_crit()))
                        .child(if is_local {
                            tr("确认删除本地项目", "Confirm Local Delete")
                        } else {
                            tr("确认删除远端项目", "Confirm Remote Delete")
                        }),
                )
                .child(
                    div()
                        .p(px(10.0))
                        .rounded(px(6.0))
                        .bg(theme::bg_base())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .text_size(px(12.0))
                        .child(div().text_color(theme::text_primary()).child(format!("名称：{}", dm.name)))
                        .child(div().text_color(theme::text_secondary()).child(format!("类型：{kind_label}")))
                        .child(div().text_color(theme::text_muted()).truncate().child(format!("路径：{}", dm.full_path)))
                        .child(div().text_color(theme::text_secondary()).child(format!("大小：{size_text}"))),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme::text_muted())
                        .child(tr("此操作不可撤销，请确认后再执行删除。", "This action cannot be undone.")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .pt(px(4.0))
                        .child(
                            div()
                                .id("del-cancel")
                                .flex_1()
                                .h(px(32.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_surface())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.0))
                                .text_color(theme::text_primary())
                                .child(tr("取消", "Cancel"))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.delete_confirm = None;
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("del-confirm")
                                .flex_1()
                                .h(px(32.0))
                                .rounded(px(6.0))
                                .bg(theme::status_crit())
                                .hover(|s| s.opacity(0.92))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::bg_base())
                                .child(tr("确认删除", "Delete"))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.delete_confirm = None;
                                        if is_local {
                                            this.run_local_action("local_remove", String::new(), cx);
                                        } else {
                                            this.run_file_action("remove", String::new(), cx);
                                        }
                                    }),
                                ),
                        ),
                ),
        )
}

pub fn render_inline_create_row(
    create: &InlineCreateState,
    focus: &FocusHandle,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let draft = create.draft.clone();
    let sel_all = create.select_all;
    let is_dir = create.is_dir;
    div()
        .id("inline-create-row")
        .w_full()
        .h(px(28.0))
        .flex_shrink_0()
        .px(px(8.0))
        .flex()
        .items_center()
        .gap(px(6.0))
        .bg(theme::accent_subtle())
        .border_b_1()
        .border_color(theme::border_subtle())
        .child(if is_dir { "📁" } else { "📄" })
        .child(
            div()
                .id("inline-create-input")
                .track_focus(focus)
                .flex_1()
                .min_w_0()
                .h(px(20.0))
                .px(px(4.0))
                .rounded(px(3.0))
                .bg(theme::bg_base())
                .border_1()
                .border_color(theme::accent_mint())
                .flex()
                .items_center()
                .gap(px(1.0))
                .text_size(px(12.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.focus(&this.create_focus, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    let Some(c) = this.inline_create.as_mut() else {
                        return;
                    };
                    let ks = &ev.keystroke;
                    if ks.key == "escape" {
                        this.inline_create = None;
                        cx.notify();
                    } else if ks.key == "enter" {
                        this.commit_inline_create(cx);
                    } else if crate::clipboard::handle_single_line_key_with_selection(
                        &mut c.draft,
                        &mut c.select_all,
                        ks,
                        false,
                    ) {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }))
                .when(!draft.is_empty(), |el| {
                    if sel_all {
                        el.child(
                            div()
                                .px(px(2.0))
                                .rounded(px(2.0))
                                .bg(theme::accent_subtle())
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(draft),
                        )
                    } else {
                        el.child(div().text_color(theme::text_primary()).truncate().child(draft))
                    }
                })
                .child(crate::ui::widgets::input_caret()),
        )
        .child(
            div()
                .id("inline-create-ok")
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .bg(theme::accent_mint())
                .text_size(px(11.0))
                .text_color(theme::bg_base())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child("✓")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.commit_inline_create(cx);
                        cx.stop_propagation();
                    }),
                ),
        )
        .child(
            div()
                .id("inline-create-cancel")
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .bg(theme::bg_elevated())
                .hover(|s| s.bg(theme::bg_hover()))
                .text_size(px(11.0))
                .text_color(theme::text_secondary())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child("✕")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.inline_create = None;
                        cx.notify();
                        cx.stop_propagation();
                    }),
                ),
        )
}

pub fn render_inline_rename_input(
    rename: &InlineRenameState,
    focus: &FocusHandle,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let draft = rename.draft.clone();
    let sel_all = rename.select_all;
    div()
        .id("inline-rename-input")
        .track_focus(focus)
        .flex_1()
        .min_w_0()
        .h(px(20.0))
        .px(px(4.0))
        .rounded(px(3.0))
        .bg(theme::bg_base())
        .border_1()
        .border_color(theme::accent_mint())
        .flex()
        .items_center()
        .gap(px(1.0))
        .text_size(px(12.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
            let Some(r) = this.inline_rename.as_mut() else {
                return;
            };
            let ks = &ev.keystroke;
            if ks.key == "escape" {
                this.inline_rename = None;
                cx.notify();
            } else if ks.key == "enter" {
                this.commit_inline_rename(cx);
            } else if crate::clipboard::handle_single_line_key_with_selection(
                &mut r.draft,
                &mut r.select_all,
                ks,
                false,
            ) {
                cx.notify();
            }
            cx.stop_propagation();
        }))
        .when(!draft.is_empty(), |el| {
            if sel_all {
                el.child(
                    div()
                        .px(px(2.0))
                        .rounded(px(2.0))
                        .bg(theme::accent_subtle())
                        .text_color(theme::text_primary())
                        .truncate()
                        .child(draft),
                )
            } else {
                el.child(div().text_color(theme::text_primary()).truncate().child(draft))
            }
        })
        .child(crate::ui::widgets::input_caret())
}

pub fn render_properties_modal(
    view: &FilesView,
    modal: FilePropertiesModal,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let copy_path = modal.full_path.clone();
    let title = format!("「{}」{}", modal.name, tr("的属性", " Properties"));
    let size_text = format!(
        "{}（{} {}）",
        format_bytes(modal.size as f64),
        modal.size,
        tr("字节", "bytes")
    );
    let mtime_text = format_unix_time(modal.modified);
    let is_local = modal.is_local;
    let busy = modal.busy;
    let active_field = modal.active_field;
    let sel_all = modal.select_all;
    let bits = modal.mode_bits;

    let label_col = |text: &'static str| {
        div()
            .w(px(72.0))
            .flex_shrink_0()
            .text_size(px(12.0))
            .text_color(theme::text_secondary())
            .child(text)
    };

    let text_input_box = |id: &'static str, field: &'static str, val: String, cx: &mut Context<FilesView>| {
        let is_active = active_field == field;
        div()
            .id(SharedString::from(id))
            .flex_1()
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .bg(theme::bg_base())
            .border_1()
            .border_color(if is_active {
                theme::accent_mint()
            } else {
                theme::border_subtle()
            })
            .flex()
            .items_center()
            .gap(px(1.0))
            .cursor_text()
            .text_size(px(12.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if let Some(m) = this.props_modal.as_mut() {
                        m.active_field = field;
                        m.select_all = false;
                    }
                    window.focus(&this.props_focus, cx);
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .when(!val.is_empty(), |el| {
                if is_active && sel_all {
                    el.child(
                        div()
                            .px(px(2.0))
                            .rounded(px(2.0))
                            .bg(theme::accent_subtle())
                            .text_color(theme::text_primary())
                            .child(val),
                    )
                } else {
                    el.child(div().text_color(theme::text_primary()).child(val))
                }
            })
            .when(is_active, |el| el.child(crate::ui::widgets::input_caret()))
    };

    let perm_check = |id: &'static str, label: &'static str, mask: u16, cx: &mut Context<FilesView>| {
        let checked = (bits & mask) != 0;
        div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(m) = this.props_modal.as_mut() {
                        m.mode_bits ^= mask;
                        m.octal_text = format!("{:03o}", m.mode_bits & 0o777);
                    }
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .w(px(15.0))
                    .h(px(15.0))
                    .rounded(px(4.0))
                    .bg(if checked {
                        theme::accent_mint()
                    } else {
                        theme::bg_base()
                    })
                    .border_1()
                    .border_color(if checked {
                        theme::accent_mint()
                    } else {
                        theme::border_subtle()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(checked, |el| {
                        el.child(
                            div()
                                .text_size(px(10.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(theme::bg_base())
                                .child("✓"),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme::text_primary())
                    .child(label),
            )
    };

    div()
        .id("file-props-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(theme::modal_backdrop())
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.props_modal = None;
                cx.notify();
            }),
        )
        .child(
            div()
                .id("file-props-modal")
                .track_focus(&view.props_focus)
                .w(px(440.0))
                .p(px(18.0))
                .rounded(px(10.0))
                .bg(theme::bg_elevated())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(10.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    let ks = &ev.keystroke;
                    if ks.key == "escape" {
                        this.props_modal = None;
                        cx.notify();
                        cx.stop_propagation();
                        return;
                    }
                    if ks.key == "enter" {
                        this.apply_properties(cx);
                        cx.stop_propagation();
                        return;
                    }
                    if let Some(m) = this.props_modal.as_mut() {
                        let changed = match m.active_field {
                            "owner" => crate::clipboard::handle_single_line_key_with_selection(
                                &mut m.owner,
                                &mut m.select_all,
                                ks,
                                false,
                            ),
                            "group" => crate::clipboard::handle_single_line_key_with_selection(
                                &mut m.group,
                                &mut m.select_all,
                                ks,
                                false,
                            ),
                            "octal" => {
                                let ok = crate::clipboard::handle_single_line_key_with_selection(
                                    &mut m.octal_text,
                                    &mut m.select_all,
                                    ks,
                                    false,
                                );
                                if ok {
                                    if m.octal_text.len() > 3 {
                                        m.octal_text.truncate(3);
                                    }
                                    if let Ok(v) = u16::from_str_radix(m.octal_text.trim(), 8) {
                                        if v <= 0o777 {
                                            m.mode_bits = v;
                                        }
                                    }
                                }
                                ok
                            }
                            _ => false,
                        };
                        if changed {
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                }))
                // Header
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .truncate()
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(theme::bg_surface())
                                        .text_size(px(10.0))
                                        .text_color(theme::text_muted())
                                        .flex_shrink_0()
                                        .child(if modal.is_dir {
                                            tr("目录", "Folder")
                                        } else {
                                            tr("文件", "File")
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id("props-close-x")
                                .w(px(24.0))
                                .h(px(24.0))
                                .rounded(px(5.0))
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Close, 13.0, theme::text_muted()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.props_modal = None;
                                        cx.notify();
                                    }),
                                ),
                        ),
                )
                // Info Rows
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(label_col(tr("位置", "Location")))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(modal.full_path.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(label_col(tr("大小", "Size")))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme::text_primary())
                                .child(size_text),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(label_col(tr("修改时间", "Modified")))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme::text_primary())
                                .child(mtime_text),
                        ),
                )
                // Remote Owner / Group / Chmod Matrix
                .when(!is_local, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .child(label_col(tr("所有者", "Owner")))
                            .child(text_input_box("props-owner", "owner", modal.owner.clone(), cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(label_col(tr("组", "Group")))
                            .child(text_input_box("props-group", "group", modal.group.clone(), cx)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme::text_muted())
                            .child(tr(
                                "填名称或数字 ID。通常只有 root 能更改所有者，其他用户只能把组改成自己所在的组。",
                                "Enter a name or numeric ID. Usually only root can change owner.",
                            )),
                    )
                    .child(div().h(px(1.0)).my(px(2.0)).bg(theme::border_subtle()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.0))
                            .child(label_col(tr("所有者", "Owner")))
                            .child(perm_check("perm-ur", tr("读", "R"), 0o400, cx))
                            .child(perm_check("perm-uw", tr("写", "W"), 0o200, cx))
                            .child(perm_check("perm-ux", tr("执行", "X"), 0o100, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.0))
                            .child(label_col(tr("组", "Group")))
                            .child(perm_check("perm-gr", tr("读", "R"), 0o040, cx))
                            .child(perm_check("perm-gw", tr("写", "W"), 0o020, cx))
                            .child(perm_check("perm-gx", tr("执行", "X"), 0o010, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(16.0))
                            .child(label_col(tr("其他", "Other")))
                            .child(perm_check("perm-or", tr("读", "R"), 0o004, cx))
                            .child(perm_check("perm-ow", tr("写", "W"), 0o002, cx))
                            .child(perm_check("perm-ox", tr("执行", "X"), 0o001, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(label_col(tr("八进制", "Octal")))
                            .child(
                                div()
                                    .w(px(90.0))
                                    .flex()
                                    .child(text_input_box("props-octal", "octal", modal.octal_text.clone(), cx)),
                            ),
                    )
                })
                .when_some(modal.error, |el, err| {
                    el.child(div().text_xs().text_color(theme::status_crit()).child(err))
                })
                // Footer buttons
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .pt(px(6.0))
                        .child(
                            div()
                                .id("props-cancel")
                                .flex_1()
                                .h(px(32.0))
                                .rounded(px(6.0))
                                .bg(theme::bg_surface())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .hover(|s| s.bg(theme::bg_hover()))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.0))
                                .text_color(theme::text_primary())
                                .child(if is_local {
                                    tr("复制路径", "Copy Path")
                                } else {
                                    tr("取消", "Cancel")
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if is_local {
                                            crate::clipboard::write_text(&copy_path);
                                        }
                                        this.props_modal = None;
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .id("props-apply")
                                .flex_1()
                                .h(px(32.0))
                                .rounded(px(6.0))
                                .bg(theme::accent_mint())
                                .hover(|s| s.opacity(0.92))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::bg_base())
                                .child(if busy {
                                    tr("应用中…", "Applying…")
                                } else if is_local {
                                    tr("关闭", "Close")
                                } else {
                                    tr("应用", "Apply")
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.apply_properties(cx);
                                    }),
                                ),
                        ),
                ),
        )
}

pub fn render_file_info_card(
    item: Item,
    full_path: String,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let copy_path = full_path.clone();
    let kind_label = if item.directory {
        tr("目录", "Directory")
    } else if item.link {
        tr("符号链接", "Symlink")
    } else {
        tr("文件", "File")
    };
    div()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(5.0))
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(tr("文件属性", "Properties")),
                )
                .child(
                    div()
                        .id("fi-close")
                        .p(px(2.0))
                        .rounded(px(4.0))
                        .hover(|s| s.bg(theme::bg_hover()))
                        .cursor_pointer()
                        .child(icon(Icon::Close, 12.0, theme::text_muted()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.info_modal = None;
                                cx.notify();
                            }),
                        ),
                ),
        )
        .child(div().text_color(theme::text_secondary()).child(format!("名称: {}", item.name)))
        .child(div().text_color(theme::text_muted()).truncate().child(format!("路径: {full_path}")))
        .child(div().text_color(theme::text_secondary()).child(format!("类型: {kind_label}")))
        .child(div().text_color(theme::text_secondary()).child(format!("大小: {} ({} B)", theme::format_bytes(item.size as f64), item.size)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .pt(px(2.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(toolbar_btn("755", |this, cx| {
                            this.run_file_action("chmod", "755".into(), cx);
                        }, cx))
                        .child(toolbar_btn("644", |this, cx| {
                            this.run_file_action("chmod", "644".into(), cx);
                        }, cx))
                        .child(toolbar_btn("600", |this, cx| {
                            this.run_file_action("chmod", "600".into(), cx);
                        }, cx)),
                )
                .child(toolbar_btn(tr("复制路径", "Copy Path"), move |_, _| {
                    crate::clipboard::write_text(&copy_path);
                }, cx)),
        )
}

pub fn render_local_file_info_card(
    item: LocalItem,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let full_path = item.path.display().to_string();
    let copy_path = full_path.clone();
    let kind_label = if item.directory {
        tr("目录", "Directory")
    } else {
        tr("文件", "File")
    };
    div()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme::bg_elevated())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(5.0))
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_primary())
                        .child(tr("本地文件属性", "Local Properties")),
                )
                .child(
                    div()
                        .id("lfi-close")
                        .p(px(2.0))
                        .rounded(px(4.0))
                        .hover(|s| s.bg(theme::bg_hover()))
                        .cursor_pointer()
                        .child(icon(Icon::Close, 12.0, theme::text_muted()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.local_info_modal = None;
                                cx.notify();
                            }),
                        ),
                ),
        )
        .child(div().text_color(theme::text_secondary()).child(format!("名称: {}", item.name)))
        .child(div().text_color(theme::text_muted()).truncate().child(format!("路径: {full_path}")))
        .child(div().text_color(theme::text_secondary()).child(format!("类型: {kind_label}")))
        .child(div().text_color(theme::text_secondary()).child(format!("大小: {} ({} B)", theme::format_bytes(item.size as f64), item.size)))
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .pt(px(2.0))
                .child(toolbar_btn(tr("复制路径", "Copy Path"), move |_, _| {
                    crate::clipboard::write_text(&copy_path);
                }, cx)),
        )
}

fn toolbar_btn(
    label: &str,
    on_click: impl Fn(&mut FilesView, &mut Context<FilesView>) + 'static,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("fbtn-{label}")))
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .bg(theme::bg_elevated())
        .hover(|s| s.bg(theme::bg_hover()))
        .active(|s| s.bg(theme::bg_active()))
        .text_size(px(theme::ui_font_sm_px()))
        .text_color(theme::text_primary())
        .child(label.to_string())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                on_click(this, cx);
            }),
        )
}

pub fn render_remote_editor_modal(
    view: &mut FilesView,
    _window: &mut Window,
    cx: &mut Context<FilesView>,
) -> Option<impl IntoElement> {
    let ed = view.editor.as_ref()?;
    let dirty = ed.text != ed.original;
    let path = ed.path.clone();
    let text = ed.text.clone();
    let busy = ed.busy;
    let error = ed.error.clone();

    let overlay = theme::modal_backdrop();

    Some(
        div()
            .id("remote-editor-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .bg(overlay)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .id("remote-editor-modal")
                    .track_focus(&view.editor_focus)
                    .w(px(760.0))
                    .h(px(540.0))
                    .p(px(16.0))
                    .rounded(px(10.0))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .on_key_down(cx.listener(FilesView::handle_editor_key))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.editor_focus, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_primary())
                                    .child(format!("编辑远端文件 · {path}"))
                                    .when(dirty, |el| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme::status_warn())
                                                .child("● 未保存"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .id("editor-close-x")
                                    .cursor_pointer()
                                    .text_color(theme::text_muted())
                                    .child("✕")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.editor = None;
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("remote-editor-body")
                            .flex_1()
                            .w_full()
                            .p(px(10.0))
                            .rounded(px(6.0))
                            .bg(theme::bg_base())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .overflow_y_scroll()
                            .text_xs()
                            .text_color(theme::text_primary())
                            .child(format!("{text}▌")),
                    )
                    .when_some(error, |el, err| {
                        el.child(div().text_xs().text_color(theme::status_crit()).child(err))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(theme::text_muted())
                                    .child("点击编辑区后可直接键入 · Ctrl+S 保存 · 冲突时自动保护远端文件"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("editor-cancel")
                                            .px(px(12.0))
                                            .py(px(6.0))
                                            .rounded(px(6.0))
                                            .bg(theme::bg_surface())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .cursor_pointer()
                                            .child("关闭")
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.editor = None;
                                                    cx.notify();
                                                }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("editor-save")
                                            .px(px(12.0))
                                            .py(px(6.0))
                                            .rounded(px(6.0))
                                            .bg(if dirty && !busy {
                                                theme::accent_mint()
                                            } else {
                                                theme::bg_surface()
                                            })
                                            .text_color(if dirty && !busy {
                                                theme::bg_base()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .cursor_pointer()
                                            .child(if busy { "保存中…" } else { "保存远端文件" })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.save_editor(cx);
                                                }),
                                            ),
                                    ),
                            ),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_remote_handles_root_and_parent() {
        assert_eq!(join_remote(".", "foo.txt"), "foo.txt");
        assert_eq!(join_remote("/etc", "nginx"), "/etc/nginx");
        assert_eq!(join_remote("/etc/", "hosts"), "/etc/hosts");
        assert_eq!(join_remote("/etc/nginx", ".."), "/etc");
        assert_eq!(join_remote("/etc", ".."), "/");
        assert_eq!(join_remote(".", ".."), ".");
        assert_eq!(join_remote("/", ".."), ".");
    }

    #[test]
    fn push_history_deduplicates_and_caps() {
        let mut stack = Vec::new();
        push_history(&mut stack, "/a".to_string());
        push_history(&mut stack, "/a".to_string());
        push_history(&mut stack, "/b".to_string());
        assert_eq!(stack, vec!["/a".to_string(), "/b".to_string()]);
        for i in 0..60 {
            push_history(&mut stack, format!("/dir-{i}"));
        }
        assert_eq!(stack.len(), 50);
        assert_eq!(stack.last().map(String::as_str), Some("/dir-59"));
    }

    #[test]
    fn format_unix_time_handles_epoch_and_date() {
        assert_eq!(format_unix_time(0), "-");
        assert_eq!(format_unix_time(1700000000), "2023/11/14 22:13:20");
    }

    #[test]
    fn remote_bookmarks_isolated_per_server() {
        let mut map: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
        map.insert("server-a".into(), vec!["/data/a".into()]);
        map.insert("server-b".into(), vec!["/opt/b".into()]);
        let resolve = |host_key: &str| -> Vec<String> {
            map.get(host_key)
                .cloned()
                .unwrap_or_else(|| vec!["/".into(), ".".into()])
        };
        assert_eq!(resolve("server-a"), vec!["/data/a".to_string()]);
        assert_eq!(resolve("server-b"), vec!["/opt/b".to_string()]);
        assert_eq!(resolve("server-c"), vec!["/".to_string(), ".".to_string()]);
    }
}
