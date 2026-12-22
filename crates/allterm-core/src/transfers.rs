use crate::{
    files,
    sessions::{Entry, Sessions},
    store::Result,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;
#[derive(Clone)]
pub struct Control {
    pub cancel: watch::Receiver<bool>,
    pub session: watch::Receiver<bool>,
}
impl Control {
    pub fn check(&self) -> Result<()> {
        if *self.cancel.borrow() || *self.session.borrow() {
            Err("传输已取消或会话已断开".into())
        } else {
            Ok(())
        }
    }
    pub async fn metadata<T>(
        &mut self,
        entry: &Entry,
        request: impl std::future::Future<Output = Result<T>>,
    ) -> Result<T> {
        self.check()?;
        // FTP replies are ordered; shared SFTP initialization must finish before canceling an attribute request.
        if entry.ftp.get().is_some() { return request.await; }
        entry.sftp().await?;
        self.check()?;
        tokio::select! {
            biased;
            _ = self.cancelled() => Err("传输已取消".into()),
            result = request => result,
        }
    }
    pub async fn cancelled(&mut self) {
        if self.check().is_err() {
            return;
        }
        tokio::select! {_=self.cancel.changed()=>{},_=self.session.changed()=>{}}
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub id: String,
    pub session_id: String,
    pub label: String,
    pub upload: bool,
    pub status: String,
    pub current: String,
    pub done: u64,
    pub total: u64,
    pub speed_bps: u64,
    pub concurrency: u8,
    pub completed: u64,
    pub directories: u64,
    pub skipped: u64,
    pub error: String,
    pub created: u64,
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub remote_path: String,
}
struct Job {
    info: Info,
    cancel: watch::Sender<bool>,
}
struct Task {
    id: String,
    entry: Arc<Entry>,
    roots: Vec<(PathBuf, String)>,
    local_root: Option<PathBuf>,
    upload: bool,
    cancel: watch::Receiver<bool>,
}
pub struct Transfers {
    jobs: Mutex<HashMap<String, Job>>,
    pending: Mutex<VecDeque<Task>>,
    working: AtomicBool,
    concurrency: AtomicUsize,
    conflict_policy: Mutex<String>,
}
impl Default for Transfers {
    fn default() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            pending: Mutex::new(VecDeque::new()),
            working: AtomicBool::new(false),
            concurrency: AtomicUsize::new(4),
            conflict_policy: Mutex::new("overwrite".into()),
        }
    }
}
impl Transfers {
    pub fn set_concurrency(&self, n: usize) {
        self.concurrency.store(n.clamp(1, 8), Ordering::Relaxed);
    }
    pub fn concurrency(&self) -> usize {
        self.concurrency.load(Ordering::Relaxed).clamp(1, 8)
    }
    pub fn set_conflict_policy(&self, policy: &str) {
        if ["overwrite", "skip", "ask"].contains(&policy) {
            *self.conflict_policy.lock().unwrap() = policy.to_string();
        }
    }
    pub fn conflict_policy(&self) -> String {
        self.conflict_policy.lock().unwrap().clone()
    }
}
fn active(status: &str) -> bool {
    ["queued", "running", "canceling"].contains(&status)
}
fn trim_finished(jobs: &mut HashMap<String, Job>) {
    let mut finished = jobs.values()
        .filter(|j| !active(&j.info.status))
        .map(|j| (j.info.created, j.info.id.clone()))
        .collect::<Vec<_>>();
    if finished.len() > 50 {
        finished.sort_unstable();
        for (_, id) in finished.iter().take(finished.len() - 50) {
            jobs.remove(id);
        }
    }
}
impl Transfers {
    pub fn list(&self) -> Value {
        let mut rows = self
            .jobs
            .lock()
            .unwrap()
            .values()
            .map(|j| j.info.clone())
            .collect::<Vec<_>>();
        rows.sort_by_key(|j| std::cmp::Reverse(j.created));
        json!(rows)
    }
    pub fn cancel(&self, id: &str) -> Result<Value> {
        let info = {
            let mut jobs = self.jobs.lock().unwrap();
            let job = jobs.get_mut(id).ok_or("传输任务不存在")?;
            if job.info.status == "queued" {
                job.info.status = "canceled".into();
                let _ = job.cancel.send(true);
            } else if job.info.status == "running" {
                job.info.status = "canceling".into();
                let _ = job.cancel.send(true);
            }
            let info = job.info.clone();
            trim_finished(&mut jobs);
            info
        };
        if info.status == "canceled" {
            self.pending.lock().unwrap().retain(|task| task.id != id);
        }
        Ok(json!({"job":info}))
    }
    pub(crate) fn close_entry(&self, entry: &Entry) {
        let canceled = {
            let mut jobs = self.jobs.lock().unwrap();
            let mut pending = self.pending.lock().unwrap();
            let mut canceled = Vec::new();
            pending.retain(|task| {
                if !std::ptr::eq(task.entry.as_ref(), entry) { return true; }
                if let Some(job) = jobs.get_mut(&task.id) {
                    if job.info.status == "queued" {
                        job.info.status = "canceled".into();
                        let _ = job.cancel.send(true);
                        canceled.push(job.info.clone());
                    }
                }
                false
            });
            trim_finished(&mut jobs);
            canceled
        };
        for info in canceled { (entry.sink)(json!({"id":info.session_id,"type":"transfer-job","job":info})); }
    }
    pub fn clear(&self) -> Value {
        self.jobs
            .lock()
            .unwrap()
            .retain(|_, j| active(&j.info.status));
        json!({"ok":true})
    }
    fn update(&self, id: &str, entry: &Entry, f: impl FnOnce(&mut Info)) {
        let info = {
            let mut jobs = self.jobs.lock().unwrap();
            let Some(job) = jobs.get_mut(id) else { return };
            f(&mut job.info);
            let info = job.info.clone();
            if !active(&info.status) {
                trim_finished(&mut jobs);
            }
            info
        };
        (entry.sink)(json!({"id":info.session_id,"type":"transfer-job","job":info}));
    }
    pub fn enqueue(
        self: &Arc<Self>,
        sessions: Arc<Sessions>,
        session_id: &str,
        upload: bool,
        roots: Vec<(PathBuf, String)>,
        local_root: Option<PathBuf>,
    ) -> Result<Value> {
        let entry = sessions.get(session_id)?;
        if entry.ssh.get().is_none() && entry.ftp.get().is_none() {
            return Err("请选择已连接的文件会话".into());
        }
        if roots.is_empty() {
            return Err("未选择传输项目".into());
        }
        let mut unique = HashSet::new();
        for (local, remote) in &roots {
            let name = if upload {
                remote.clone()
            } else {
                local.to_string_lossy().to_lowercase()
            };
            if !unique.insert(name) {
                return Err("所选项目存在同名目标，未开始传输".into());
            }
        }
        *entry.queued_transfers.lock().unwrap() = Arc::downgrade(self);
        let id = uuid::Uuid::new_v4().to_string();
        let label = format!(
            "{}{}",
            if upload { "上传 " } else { "下载 " },
            roots[0].0.file_name().unwrap_or_default().to_string_lossy()
        );
        let effective_concurrency = if entry.ftp.get().is_some() {
            1
        } else {
            self.concurrency() as u8
        };
        let first_local_path = roots[0].0.display().to_string();
        let first_remote_path = roots[0].1.clone();
        let info = Info {
            id: id.clone(),
            session_id: session_id.into(),
            label,
            upload,
            status: "queued".into(),
            current: String::new(),
            done: 0,
            total: 0,
            speed_bps: 0,
            concurrency: effective_concurrency,
            completed: 0,
            directories: 0,
            skipped: 0,
            error: String::new(),
            created: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64,
            local_path: first_local_path,
            remote_path: first_remote_path,
        };
        let (cancel, rx) = watch::channel(false);
        {
            let mut jobs = self.jobs.lock().unwrap();
            jobs.insert(id.clone(), Job { info, cancel });
            trim_finished(&mut jobs);
        }
        let response = json!({"id":id});
        self.update(&id, &entry, |_| {});
        {
            // Queued notifications may cancel the job before its task is published.
            let jobs = self.jobs.lock().unwrap();
            if !jobs.get(&id).is_some_and(|job| job.info.status == "queued") {
                return Ok(response);
            }
            let closed = *entry.cancel.borrow();
            if closed {
                drop(jobs);
                self.update(&id, &entry, |job| job.status = "canceled".into());
                return Ok(response);
            }
            self.pending.lock().unwrap().push_back(Task {
                id,
                entry,
                roots,
                local_root,
                upload,
                cancel: rx,
            });
        }
        if !self.working.swap(true, Ordering::SeqCst) {
            let service = self.clone();
            tokio::spawn(async move {
                service.run().await;
            });
        }
        Ok(response)
    }
    async fn run(self: Arc<Self>) {
        loop {
            let task = {
                let mut pending = self.pending.lock().unwrap();
                match pending.pop_front() {
                    Some(task) => task,
                    None => {
                        self.working.store(false, Ordering::SeqCst);
                        return;
                    }
                }
            };
            let Task {
                id,
                entry,
                roots,
                local_root,
                upload,
                cancel,
            } = task;
            let mut control = Control {
                cancel,
                session: entry.cancel.subscribe(),
            };
            if control.check().is_err() {
                self.update(&id, &entry, |j| j.status = "canceled".into());
                continue;
            }
            self.update(&id, &entry, |j| {
                if j.status == "queued" {
                    j.status = "running".into();
                }
            });
            let outcome = walk(
                self.clone(),
                &id,
                entry.clone(),
                roots,
                local_root,
                upload,
                &mut control,
            )
            .await;
            let canceled = control.check().is_err();
            self.update(&id, &entry, |j| match outcome {
                Ok(()) => j.status = "completed".into(),
                Err(e) => {
                    j.status = if canceled { "canceled" } else { "failed" }.into();
                    j.error = e;
                }
            });
        }
    }
    pub async fn start(
        self: &Arc<Self>,
        sessions: Arc<Sessions>,
        session_id: &str,
        path: &str,
        upload: bool,
        folder: bool,
        selected: Vec<String>,
    ) -> Result<Value> {
        let entry = sessions.get(session_id)?;
        let sftp = crate::remote::Remote(&entry);
        let mut roots = Vec::new();
        let local_root;
        if upload {
            let paths = if folder {
                rfd::AsyncFileDialog::new()
                    .set_title("选择上传目录")
                    .pick_folder()
                    .await
                    .map(|f| vec![f.path().to_path_buf()])
            } else {
                rfd::AsyncFileDialog::new()
                    .set_title("选择上传文件（可多选）")
                    .pick_files()
                    .await
                    .map(|files| files.into_iter().map(|f| f.path().to_path_buf()).collect())
            };
            let Some(paths) = paths else {
                return Ok(json!({"canceled":true}));
            };
            let mut overwrite = false;
            for local in paths {
                let name = local
                    .file_name()
                    .and_then(|v| v.to_str())
                    .ok_or("文件名不是有效 UTF-8")?;
                valid_component(name, false)?;
                let remote = format!("{}/{name}", path.trim_end_matches('/'));
                overwrite |= sftp
                    .try_exists(remote.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                roots.push((local, remote));
            }
            if overwrite&&!crate::confirm("合并与覆盖上传","目标中有同名项目。将合并目录并覆盖同名文件，是否继续？已完成文件不会因取消而回滚。").await{return Ok(json!({"canceled":true}))}
            local_root = None;
        } else {
            if selected.is_empty() {
                return Err("请选择文件或目录".into());
            }
            if selected.len() == 1
                && !sftp
                    .symlink_metadata(selected[0].as_str())
                    .await
                    .map_err(|e| e.to_string())?
                    .directory
            {
                let name = selected[0].rsplit('/').next().ok_or("无效的远端名称")?;
                valid_component(name, true)?;
                let Some(file) = rfd::AsyncFileDialog::new()
                    .set_file_name(name)
                    .save_file()
                    .await
                else {
                    return Ok(json!({"canceled":true}));
                };
                let local = file.path().to_path_buf();
                local_root = Some(
                    std::fs::canonicalize(local.parent().ok_or("目标目录无效")?)
                        .map_err(|e| e.to_string())?,
                );
                roots.push((local, selected[0].clone()));
            } else {
                let Some(folder) = rfd::AsyncFileDialog::new()
                    .set_title("选择下载目标目录")
                    .pick_folder()
                    .await
                else {
                    return Ok(json!({"canceled":true}));
                };
                let base = folder.path().to_path_buf();
                let mut overwrite = false;
                for remote in selected {
                    let name = remote.rsplit('/').next().ok_or("远端名称无效")?;
                    valid_component(name, true)?;
                    let local = base.join(name);
                    overwrite |= local.exists();
                    roots.push((local, remote));
                }
                if overwrite
                    && !crate::confirm(
                        "合并与覆盖下载",
                        "本地目标中有同名项目。将合并目录并覆盖同名文件，是否继续？",
                    )
                    .await
                {
                    return Ok(json!({"canceled":true}));
                }
                local_root = Some(std::fs::canonicalize(base).map_err(|e| e.to_string())?);
            }
        }
        self.enqueue(sessions, session_id, upload, roots, local_root)
    }
}
fn valid_component(name: &str, windows: bool) -> Result<()> {
    if name.is_empty() || [".", ".."].contains(&name) || name.contains(['/', '\\', '\0']) {
        return Err("远端包含无效名称，已停止传输".into());
    }
    if windows
        && (name.contains([':', '<', '>', '"', '|', '?', '*'])
            || name.ends_with(['.', ' '])
            || name.chars().any(|c| c < ' '))
    {
        return Err(format!("Windows 不支持远端名称：{name}"));
    }
    if windows {
        let stem = name.split('.').next().unwrap_or("").to_uppercase();
        if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
            || ["COM", "LPT"].iter().any(|prefix| {
                stem.strip_prefix(prefix).is_some_and(|suffix| {
                    suffix.len() == 1 && suffix.chars().all(|c| c.is_ascii_digit())
                })
            })
        {
            return Err(format!("Windows 保留名称不支持：{name}"));
        }
    }
    Ok(())
}
fn safe_parent(path: &Path, root: &Path) -> Result<PathBuf> {
    let parent = std::fs::canonicalize(path.parent().ok_or("下载目标无父目录")?)
        .map_err(|e| e.to_string())?;
    let root_canon = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    if !parent.starts_with(&root_canon) {
        return Err("下载路径通过链接指向所选目录之外，已停止".into());
    }
    Ok(parent)
}
enum Frame {
    Node(PathBuf, String, Option<(bool, bool)>),
    LocalDir(tokio::fs::ReadDir, String),
    RemoteDir(crate::remote::Directory, PathBuf, String),
}
async fn walk(
    service: Arc<Transfers>,
    id: &str,
    entry: Arc<Entry>,
    roots: Vec<(PathBuf, String)>,
    local_root: Option<PathBuf>,
    upload: bool,
    control: &mut Control,
) -> Result<()> {
    let sftp = crate::remote::Remote(&entry);
    let is_ftp = entry.ftp.get().is_some();
    let max_workers = if is_ftp { 1 } else { service.concurrency() };
    let mut stack = roots
        .into_iter()
        .rev()
        .map(|(l, r)| Frame::Node(l, r, None))
        .collect::<Vec<_>>();
    let mut destinations = HashSet::new();
    // An owned channel releases even an unconfirmed directory handle when enumeration is canceled.
    let mut directory_session: Option<russh_sftp::client::SftpSession> = None;
    let started_at = Instant::now();
    let aggregate_done = Arc::new(AtomicU64::new(0));
    let mut join_set: tokio::task::JoinSet<Result<()>> = tokio::task::JoinSet::new();
    while let Some(frame) = stack.pop() {
        control.check()?;
        match frame {
            Frame::LocalDir(mut reader, remote) => {
                if let Some(item) = reader.next_entry().await.map_err(|e| e.to_string())? {
                    let name = item
                        .file_name()
                        .into_string()
                        .map_err(|_| "非 UTF-8 文件名不支持上传")?;
                    valid_component(&name, false)?;
                    let child = format!("{}/{name}", remote.trim_end_matches('/'));
                    stack.push(Frame::LocalDir(reader, remote));
                    stack.push(Frame::Node(item.path(), child, None));
                }
            }
            Frame::RemoteDir(mut reader, local, remote) => {
                if let Some(item) = reader.next() {
                    let name = item.name.clone();
                    valid_component(&name, true)?;
                    let meta = item;
                    let child_local = local.join(&name);
                    let child_remote = format!("{}/{name}", remote.trim_end_matches('/'));
                    stack.push(Frame::RemoteDir(reader, local, remote));
                    stack.push(Frame::Node(
                        child_local,
                        child_remote,
                        Some((meta.directory, meta.link)),
                    ));
                }
            }
            Frame::Node(local, remote, kind) => {
                let (directory, link) = if let Some(kind) = kind {
                    kind
                } else if upload {
                    let meta = tokio::fs::symlink_metadata(&local)
                        .await
                        .map_err(|e| e.to_string())?;
                    (
                        meta.is_dir(),
                        meta.file_type().is_symlink() || (!meta.is_dir() && !meta.is_file()),
                    )
                } else {
                    let meta = control.metadata(&entry, sftp.symlink_metadata(remote.clone())).await?;
                    (meta.directory, meta.link)
                };
                if link {
                    service.update(id, &entry, |j| j.skipped += 1);
                    continue;
                }
                if !upload {
                    let root = local_root.as_deref().ok_or("缺少下载根目录")?;
                    let parent = safe_parent(&local, root)?;
                    let key = parent
                        .join(local.file_name().ok_or("下载文件名无效")?)
                        .to_string_lossy()
                        .to_lowercase();
                    if !destinations.insert(key) {
                        return Err("远端名称在 Windows 上发生大小写或路径冲突，已停止".into());
                    }
                }
                if directory {
                    if upload {
                        if control.metadata(&entry, sftp.try_exists(remote.clone())).await? {
                            if !control.metadata(&entry, sftp.metadata(remote.clone())).await?.directory
                            {
                                return Err(format!("目标不是目录：{remote}"));
                            }
                        } else {
                            sftp.create_dir(remote.clone())
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        stack.push(Frame::LocalDir(
                            tokio::fs::read_dir(&local)
                                .await
                                .map_err(|e| e.to_string())?,
                            remote,
                        ));
                    } else {
                        let root = local_root.as_deref().ok_or("缺少下载根目录")?;
                        safe_parent(&local, root)?;
                        if local.exists() {
                            let canonical =
                                std::fs::canonicalize(&local).map_err(|e| e.to_string())?;
                            if !canonical.starts_with(root) || !canonical.is_dir() {
                                return Err("下载目录无效或超出目标范围".into());
                            }
                        } else {
                            tokio::fs::create_dir(&local)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        let rows = if is_ftp {
                            sftp.read_dir(remote.clone()).await?
                        } else {
                            if directory_session.is_none() {
                                directory_session = Some(entry.directory_sftp().await.map_err(|e| format!("目录读取通道建立失败：{e}"))?);
                            }
                            let rows = tokio::select! {
                                biased;
                                _ = control.cancelled() => return Err("传输已取消".into()),
                                rows = directory_session.as_ref().unwrap().read_dir(remote.clone()) => rows.map_err(|e| e.to_string())?,
                            };
                            crate::remote::Directory::Sftp(rows)
                        };
                        stack.push(Frame::RemoteDir(rows, local, remote));
                    }
                    service.update(id, &entry, |j| j.directories += 1);
                } else {
                    let policy = service.conflict_policy();
                    if policy != "overwrite" {
                        let exists = if upload {
                            control
                                .metadata(&entry, sftp.try_exists(remote.clone()))
                                .await
                                .unwrap_or(false)
                        } else {
                            local.exists()
                        };
                        if exists {
                            if policy == "skip" {
                                service.update(id, &entry, |j| j.skipped += 1);
                                continue;
                            } else if policy == "ask" {
                                let target_desc = if upload {
                                    remote.clone()
                                } else {
                                    local.display().to_string()
                                };
                                let ok = crate::confirm(
                                    "目标文件已存在",
                                    &format!(
                                        "目标文件已存在：\n{target_desc}\n\n是否覆盖？（取消将跳过此文件）"
                                    ),
                                )
                                .await;
                                if !ok {
                                    service.update(id, &entry, |j| j.skipped += 1);
                                    continue;
                                }
                            }
                        }
                    }
                    if max_workers <= 1 {
                        service.update(id, &entry, |j| {
                            j.current = remote.clone();
                            j.done = 0;
                            j.total = 0;
                        });
                        let mut prev_done = 0_u64;
                        files::copy_file(
                            entry.clone(),
                            &local,
                            &remote,
                            upload,
                            control,
                            |done, total| {
                                let delta = done.saturating_sub(prev_done);
                                prev_done = done;
                                let cum = aggregate_done.fetch_add(delta, Ordering::Relaxed) + delta;
                                let elapsed = started_at.elapsed().as_secs_f64().max(0.05);
                                let speed = (cum as f64 / elapsed) as u64;
                                service.update(id, &entry, |j| {
                                    j.done = done;
                                    j.total = total;
                                    j.speed_bps = speed;
                                })
                            },
                        )
                        .await?;
                        service.update(id, &entry, |j| j.completed += 1);
                    } else {
                    while join_set.len() >= max_workers {
                        if let Some(res) = join_set.join_next().await {
                            match res {
                                Ok(Ok(())) => {}
                                Ok(Err(e)) => {
                                    join_set.abort_all();
                                    return Err(e);
                                }
                                Err(e) => {
                                    join_set.abort_all();
                                    return Err(format!("并行传输任务异常：{e}"));
                                }
                            }
                        }
                    }
                    let svc = service.clone();
                    let job_id = id.to_string();
                    let ent = entry.clone();
                    let mut w_ctrl = control.clone();
                    let agg = aggregate_done.clone();
                    let l_path = local;
                    let r_path = remote;
                    svc.update(&job_id, &ent, |j| {
                        j.current = r_path.clone();
                    });
                    let _ = r_path;
                    join_set.spawn(async move {
                        let mut prev_done = 0_u64;
                        files::copy_file(
                            ent.clone(),
                            &l_path,
                            &r_path,
                            upload,
                            &mut w_ctrl,
                            |done, total| {
                                let delta = done.saturating_sub(prev_done);
                                prev_done = done;
                                let cum = agg.fetch_add(delta, Ordering::Relaxed) + delta;
                                let elapsed = started_at.elapsed().as_secs_f64().max(0.05);
                                let speed = (cum as f64 / elapsed) as u64;
                                svc.update(&job_id, &ent, |j| {
                                    j.current = r_path.clone();
                                    j.done = done;
                                    j.total = total;
                                    j.speed_bps = speed;
                                });
                            },
                        )
                        .await?;
                        svc.update(&job_id, &ent, |j| j.completed += 1);
                        Ok(())
                    });
                    }
                }
            }
        }
    }
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                join_set.abort_all();
                return Err(e);
            }
            Err(e) => {
                join_set.abort_all();
                return Err(format!("并行传输任务异常：{e}"));
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_updates_cancel_and_clear_keep_history_bounded_without_dropping_active_jobs() {
        let service = Transfers::default();
        for id in 0..170 {
            let status = if id < 120 {
                ["queued", "running", "canceling"][id % 3]
            } else {
                ["completed", "failed", "canceled"][id % 3]
            };
            let info = Info {
                id: id.to_string(),
                session_id: "test".into(),
                label: format!("job {id}"),
                upload: true,
                status: status.into(),
                current: "file.txt".into(),
                done: 0,
                total: 1,
                speed_bps: 0,
                concurrency: 4,
                completed: 0,
                directories: 0,
                skipped: 0,
                error: String::new(),
                created: id as u64,
                local_path: String::new(),
                remote_path: String::new(),
            };
            service.jobs.lock().unwrap().insert(
                info.id.clone(),
                Job {
                    info,
                    cancel: watch::channel(false).0,
                },
            );
        }
        let (input, _rx) = tokio::sync::mpsc::channel(1);
        let entry = Entry {
            input,
            cancel: watch::channel(false).0,
            drained: watch::channel(false).0,
            permits: Arc::new(tokio::sync::Semaphore::new(1)),
            sink: Arc::new(|_| true),
            ssh: tokio::sync::OnceCell::new(),
            files: tokio::sync::OnceCell::new(),
            ftp: tokio::sync::OnceCell::new(),
            auth: Mutex::new(None),
            queued_transfers: Default::default(),
            tunnels: Default::default(),
            remote_targets: Default::default(),
            serial: Mutex::new(None),
            parents: Mutex::new(vec![]),
            killer: Mutex::new(None),
        };
        // Finishing an existing backlog must prune even when no new jobs are enqueued.
        for id in 0..100 {
            service.update(&id.to_string(), &entry, |job| {
                job.status = "completed".into()
            });
        }
        let rows = service.list();
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 70);
        assert_eq!(
            rows.iter()
                .filter(|j| active(j["status"].as_str().unwrap()))
                .count(),
            20
        );
        for id in 100..120 {
            assert!(rows.iter().any(|j| j["id"] == id.to_string()));
        }
        // Queued cancellation is another terminal transition; running tasks are retained as canceling.
        for id in 100..120 {
            service.cancel(&id.to_string()).unwrap();
        }
        assert!(
            service
                .jobs
                .lock()
                .unwrap()
                .values()
                .filter(|j| !active(&j.info.status))
                .count()
                <= 50
        );
        let active_ids = service
            .jobs
            .lock()
            .unwrap()
            .values()
            .filter(|j| active(&j.info.status))
            .map(|j| j.info.id.clone())
            .collect::<HashSet<_>>();
        assert!(!active_ids.is_empty());
        service.clear();
        assert_eq!(
            service
                .jobs
                .lock()
                .unwrap()
                .keys()
                .cloned()
                .collect::<HashSet<_>>(),
            active_ids
        );
    }
    #[test]
    fn remote_names_cannot_escape_windows_destination() {
        for name in [
            "../x",
            "a/b",
            "a\\b",
            "C:secret",
            "file:stream",
            "..",
            "file.",
            "NUL.txt",
            "COM1",
            "LPT2.log",
        ] {
            assert!(valid_component(name, true).is_err());
        }
        assert!(valid_component("中文.txt", true).is_ok());
    }
    #[test]
    fn safe_parent_accepts_non_canonical_root() {
        let dir = tempfile::tempdir().unwrap();
        let raw_root = dir.path().to_path_buf();
        let child = raw_root.join("test.bin");
        assert!(safe_parent(&child, &raw_root).is_ok());
    }
    #[test]
    fn conflict_policy_defaults_and_validates() {
        let svc = Transfers::default();
        assert_eq!(svc.conflict_policy(), "overwrite");
        svc.set_conflict_policy("ask");
        assert_eq!(svc.conflict_policy(), "ask");
        svc.set_conflict_policy("skip");
        assert_eq!(svc.conflict_policy(), "skip");
        svc.set_conflict_policy("invalid");
        assert_eq!(svc.conflict_policy(), "skip");
    }
}
