use crate::bridge::AppBridge;
use crate::i18n::{is_en, tr};
use crate::theme::{self, format_bytes};
use allterm_core::{files, remote::Item};
use gpui::{
    div, prelude::*, px, uniform_list, Context, FocusHandle, KeyDownEvent, MouseButton,
    SharedString, Window,
};
use serde_json::Value;
use std::sync::Arc;

pub struct FileActionPrompt {
    pub kind: &'static str,
    pub name: String,
}

pub struct FilesView {
    pub bridge: Arc<AppBridge>,
    pub session_id: Option<String>,
    pub remote_path: String,
    pub entries: Vec<Item>,
    pub selected: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    pub jobs: Vec<Value>,
    pub queue_open: bool,
    pub editor: Option<RemoteEditorState>,
    pub editor_focus: FocusHandle,
    pub action_prompt: Option<FileActionPrompt>,
    pub action_focus: FocusHandle,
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
        Self {
            bridge,
            session_id: None,
            remote_path: ".".into(),
            entries: Vec::new(),
            selected: None,
            loading: false,
            error: None,
            jobs: Vec::new(),
            queue_open: false,
            editor: None,
            editor_focus: cx.focus_handle(),
            action_prompt: None,
            action_focus: cx.focus_handle(),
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
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                match res {
                    Ok(Ok(val)) => {
                        if let Ok(mut items) = serde_json::from_value::<Vec<Item>>(val) {
                            items.sort_by(|a, b| {
                                b.directory.cmp(&a.directory).then_with(|| a.name.cmp(&b.name))
                            });
                            view.entries = items;
                            view.remote_path = target;
                            view.selected = None;
                        }
                    }
                    Ok(Err(e)) => {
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
            return;
        }
        if crate::clipboard::is_paste_keystroke(ks) {
            if let Some(txt) = crate::clipboard::read_text() {
                ed.text.push_str(&txt);
                cx.notify();
            }
            return;
        }
        if crate::clipboard::is_copy_keystroke(ks) {
            crate::clipboard::write_text(&ed.text);
            return;
        }
        if crate::clipboard::is_cut_keystroke(ks) {
            if crate::clipboard::write_text(&ed.text) {
                ed.text.clear();
                cx.notify();
            }
            return;
        }
        if ks.key == "escape" {
            if ed.text == ed.original {
                self.editor = None;
                cx.notify();
            }
            return;
        }
        if ks.key == "enter" {
            ed.text.push('\n');
            cx.notify();
        } else if ks.key == "backspace" {
            ed.text.pop();
            cx.notify();
        } else if ks.key == "tab" {
            ed.text.push_str("  ");
            cx.notify();
        } else if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
            if let Some(ch) = &ks.key_char {
                let clean: String = ch
                    .chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                    .collect();
                if !clean.is_empty() {
                    ed.text.push_str(&clean);
                    cx.notify();
                }
            }
        }
    }

    pub fn run_file_action(&mut self, kind: &'static str, name: String, cx: &mut Context<Self>) {
        let Some(sid) = self.session_id.clone() else {
            return;
        };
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

pub fn render_files_panel(
    view: &mut FilesView,
    active_session: Option<(String, String)>,
    pinned: bool,
    on_toggle_pin: impl Fn(&mut Window, &mut gpui::App) + 'static,
    _window: &mut Window,
    cx: &mut Context<FilesView>,
) -> impl IntoElement {
    let entries_len = view.entries.len();
    let entries = view.entries.clone();
    let selected = view.selected.clone();
    let conn_label = active_session
        .as_ref()
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| tr("未选择会话", "No Active Session").into());
    let can_pin = pinned || active_session.is_some();
    let selected_entry = entries.iter().find(|e| selected.as_ref() == Some(&e.name));
    let can_modify = selected_entry.is_some();
    let can_edit = selected_entry.is_some_and(|e| !e.directory);
    let sid = active_session
        .map(|(id, _)| id)
        .or_else(|| view.session_id.clone());

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme::bg_surface())
        .p(px(theme::pad_md()))
        .gap(px(8.0))
        // Connection Context Header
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
                        .min_w_0()
                        .child(crate::icons::icon(
                            crate::icons::Icon::Folder,
                            15.0,
                            theme::accent_mint(),
                        ))
                        .child(
                            div()
                                .text_size(px(theme::ui_font_px()))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_primary())
                                .truncate()
                                .child(format!("{} · {conn_label}", tr("文件", "Files"))),
                        )
                        .when(view.loading, |el| {
                            el.child(
                                div()
                                    .text_size(px(theme::ui_font_sm_px()))
                                    .text_color(theme::accent_mint())
                                    .child(tr("加载中…", "Loading…")),
                            )
                        }),
                )
                .when(can_pin, |el| el.child(
                    div()
                        .id("files-pin-toggle")
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .bg(if pinned {
                            theme::accent_subtle()
                        } else {
                            theme::bg_elevated()
                        })
                        .hover(|s| s.bg(theme::bg_hover()))
                        .active(|s| s.bg(theme::bg_active()))
                        .text_size(px(theme::ui_font_sm_px()))
                        .text_color(if pinned {
                            theme::accent_mint()
                        } else {
                            theme::text_muted()
                        })
                        .child(crate::icons::icon(
                            crate::icons::Icon::Pin,
                            12.0,
                            if pinned {
                                theme::accent_mint()
                            } else {
                                theme::text_muted()
                            },
                        ))
                        .child(if pinned {
                            tr("已固定", "Pinned")
                        } else {
                            tr("跟随会话", "Follow")
                        })
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            on_toggle_pin(window, cx);
                        }),
                )),
        )
        // Path & Toolbar
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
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
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .when_some(sid.clone(), |el, s| {
                            let s1 = s.clone();
                            let s2 = s.clone();
                            let up_target = join_remote(&view.remote_path, "..");
                            let cur_target = view.remote_path.clone();
                            el.child(toolbar_btn(tr("上级", "Up"), move |this, cx| {
                                this.load_dir(s1.clone(), up_target.clone(), cx);
                            }, cx))
                            .child(toolbar_btn(tr("刷新", "Refresh"), move |this, cx| {
                                this.load_dir(s2.clone(), cur_target.clone(), cx);
                            }, cx))
                            .child(toolbar_btn(tr("上传", "Upload"), |this, cx| {
                                this.start_transfer(true, false, cx);
                            }, cx))
                            .when(can_modify, |el| el.child(toolbar_btn(tr("下载", "Download"), |this, cx| {
                                this.start_transfer(false, false, cx);
                            }, cx)))
                            .when(can_edit, |el| el.child(toolbar_btn(tr("编辑", "Edit"), |this, cx| {
                                if let Some(name) = this.selected.clone() {
                                    let is_dir = this
                                        .entries
                                        .iter()
                                        .find(|e| e.name == name)
                                        .is_some_and(|e| e.directory);
                                    if !is_dir {
                                        this.open_editor(name, cx);
                                    }
                                }
                            }, cx)))
                            .child(toolbar_btn(tr("新建目录", "New Dir"), |this, cx| {
                                this.action_prompt = Some(FileActionPrompt {
                                    kind: "mkdir",
                                    name: String::new(),
                                });
                                cx.notify();
                            }, cx))
                            .when(can_modify, |el| el.child(toolbar_btn(tr("重命名", "Rename"), |this, cx| {
                                if let Some(sel) = this.selected.clone() {
                                    this.action_prompt = Some(FileActionPrompt {
                                        kind: "rename",
                                        name: sel,
                                    });
                                    cx.notify();
                                }
                            }, cx)))
                            .when(can_modify, |el| el.child(toolbar_btn(tr("删除", "Delete"), |this, cx| {
                                if this.selected.is_some() {
                                    this.run_file_action("remove", String::new(), cx);
                                }
                            }, cx)))
                            .child(toolbar_btn(tr("传输队列", "Queue"), |this, cx| {
                                this.refresh_jobs(cx);
                                this.queue_open = !this.queue_open;
                                cx.notify();
                            }, cx))
                        }),
                ),
        )
        .when_some(view.error.clone(), |el, err| {
            el.child(div().text_xs().text_color(theme::status_crit()).child(err))
        })
        .when_some(view.action_prompt.as_ref(), |el, prompt| {
            let kind = prompt.kind;
            let title = if kind == "mkdir" { "新建目录:" } else { "重命名为:" };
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
                        } else if crate::clipboard::handle_single_line_key(&mut p.name, ks, false) {
                            cx.notify();
                        }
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
                            .child(format!("{}▌", prompt.name)),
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
                    div().flex_1().w_full().child(
                        uniform_list(
                        "remote-files-list",
                        entries_len,
                        cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                            range
                                .map(|ix| {
                                    let item = &entries[ix];
                                    let is_sel = selected.as_deref() == Some(&item.name);
                                    let item_name = item.name.clone();
                                    let item_dir = item.directory;
                                    let cur_sid = sid.clone();
                                    let cur_path = _this.remote_path.clone();
                                    div()
                                        .id(SharedString::from(format!("file-row-{ix}")))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .h(px(26.0))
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
                                        .text_xs()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                                if ev.click_count >= 2 {
                                                    if item_dir {
                                                        if let Some(s) = cur_sid.clone() {
                                                            this.load_dir(
                                                                s,
                                                                join_remote(&cur_path, &item_name),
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
                                                .child(item.name.clone()),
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
                    .size_full(),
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
            .bg(overlay)
            .flex()
            .items_center()
            .justify_center()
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
}
