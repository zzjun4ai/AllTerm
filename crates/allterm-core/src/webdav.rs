use crate::store::{decrypt, encrypt, is_native_secret, DavSettings, Result, Snapshot, Store};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM},
    pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde_json::{json, Value};
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio::time::{sleep_until, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncTrigger {
    LocalChanged,
    ManualSync,
    Shutdown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncStatus {
    #[default]
    Idle,
    Syncing,
    Synced {
        timestamp_secs: u64,
        count: usize,
    },
    Pending(u32),
    Error(String),
}

/// Trailing-edge debounced auto-upload loop per `06-webdav-auto-sync.md`.
/// Multiple rapid local changes within `debounce_secs` coalesce into a single upload.
pub async fn run_auto_upload_loop<F, Fut>(
    mut rx: mpsc::Receiver<SyncTrigger>,
    debounce_secs: u64,
    interval_mins: u64,
    mut run_sync: F,
) where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let debounce = Duration::from_secs(debounce_secs.max(1));
    let mut pending_deadline: Option<Instant> = None;
    let mut interval = (interval_mins > 0).then(|| {
        let mut iv = tokio::time::interval(Duration::from_secs(interval_mins * 60));
        iv.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        iv
    });
    // Consume the immediate first tick of tokio::time::interval
    if let Some(iv) = interval.as_mut() {
        iv.tick().await;
    }

    loop {
        tokio::select! {
            trigger = rx.recv() => {
                match trigger {
                    Some(SyncTrigger::LocalChanged) => {
                        pending_deadline = Some(Instant::now() + debounce);
                    }
                    Some(SyncTrigger::ManualSync) => {
                        pending_deadline = None;
                        run_sync().await;
                    }
                    Some(SyncTrigger::Shutdown) | None => {
                        if pending_deadline.is_some() {
                            run_sync().await;
                        }
                        break;
                    }
                }
            }
            _ = async {
                if let Some(deadline) = pending_deadline {
                    sleep_until(deadline).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                pending_deadline = None;
                run_sync().await;
            }
            _ = async {
                if let Some(ticker) = interval.as_mut() {
                    ticker.tick().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                run_sync().await;
            }
        }
    }
}
const LIMIT: usize = 2 * 1024 * 1024;
const PBKDF2_ITERS: u32 = 100_000;

pub fn e2ee_encrypt(plaintext: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    if passphrase.is_empty() {
        return Err("端到端加密口令不能为空".into());
    }
    let rng = SystemRandom::new();
    let mut salt = [0_u8; 16];
    let mut nonce_bytes = [0_u8; 12];
    rng.fill(&mut salt).map_err(|_| "随机数生成失败")?;
    rng.fill(&mut nonce_bytes).map_err(|_| "随机数生成失败")?;

    let mut key_bytes = [0_u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERS).unwrap(),
        &salt,
        passphrase.as_bytes(),
        &mut key_bytes,
    );

    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes).map_err(|_| "密钥初始化失败")?;
    let key = LessSafeKey::new(unbound);
    let mut buf = plaintext.to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce_bytes), Aad::empty(), &mut buf)
        .map_err(|_| "WebDAV 端到端加密失败")?;

    let envelope = json!({
        "allterm_e2ee": 1,
        "salt": STANDARD.encode(salt),
        "nonce": STANDARD.encode(nonce_bytes),
        "ciphertext": STANDARD.encode(buf),
    });
    serde_json::to_vec_pretty(&envelope).map_err(|e| e.to_string())
}

pub fn e2ee_decrypt(data: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    let val: Value = serde_json::from_slice(data)
        .map_err(|_| "远端配置不是有效的 JSON 文件")?;
    if val["allterm_e2ee"].as_u64() != Some(1) {
        return Ok(data.to_vec());
    }
    if passphrase.is_empty() {
        return Err("远端配置已端到端加密，请输入解密口令".into());
    }
    let salt = STANDARD
        .decode(val["salt"].as_str().ok_or("缺少加密盐值")?)
        .map_err(|_| "加密盐值格式无效")?;
    let nonce_vec = STANDARD
        .decode(val["nonce"].as_str().ok_or("缺少加密 Nonce")?)
        .map_err(|_| "加密 Nonce 格式无效")?;
    let nonce_arr: [u8; 12] = nonce_vec
        .try_into()
        .map_err(|_| "加密 Nonce 长度无效")?;
    let mut ciphertext = STANDARD
        .decode(val["ciphertext"].as_str().ok_or("缺少密文数据")?)
        .map_err(|_| "密文格式无效")?;

    let mut key_bytes = [0_u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(PBKDF2_ITERS).unwrap(),
        &salt,
        passphrase.as_bytes(),
        &mut key_bytes,
    );
    let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes).map_err(|_| "密钥初始化失败")?;
    let key = LessSafeKey::new(unbound);
    let plain = key
        .open_in_place(Nonce::assume_unique_for_key(nonce_arr), Aad::empty(), &mut ciphertext)
        .map_err(|_| "WebDAV 端到端解密失败：口令错误或数据已损坏")?;
    Ok(plain.to_vec())
}
pub struct Dav {
    pub busy: AtomicBool,
    client: reqwest::Client,
    status: Mutex<SyncStatus>,
    last_etag: Mutex<Option<String>>,
    #[cfg(test)]
    approved: bool,
}
impl Default for Dav {
    fn default() -> Self {
        Self::new()
    }
}
impl Dav {
    pub fn new() -> Self {
        Self {
            busy: AtomicBool::new(false),
            status: Mutex::new(SyncStatus::Idle),
            last_etag: Mutex::new(None),
            #[cfg(test)]
            approved: false,
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .unwrap(),
        }
    }

    pub fn status(&self) -> SyncStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(SyncStatus::Idle)
    }

    pub fn set_status(&self, next: SyncStatus) {
        if let Ok(mut g) = self.status.lock() {
            *g = next;
        }
    }

    pub fn mark_pending(&self) {
        if let Ok(mut g) = self.status.lock() {
            let n = match &*g {
                SyncStatus::Pending(c) => c.saturating_add(1),
                _ => 1,
            };
            *g = SyncStatus::Pending(n);
        }
    }
    async fn confirm(&self, _title: &str, _text: &str) -> bool {
        #[cfg(test)]
        {
            self.approved
        }
        #[cfg(not(test))]
        {
            crate::confirm(_title, _text).await
        }
    }
    pub fn visible(store: &Store) -> Value {
        let config = store.read();
        match config.webdav {
            Some(c) => {
                json!({
                    "url": c.url,
                    "username": c.username,
                    "hasPassword": c.password.as_deref().is_some_and(is_native_secret),
                    "autoUpload": c.auto_upload,
                    "debounceSecs": c.debounce_secs,
                    "intervalMins": c.interval_mins,
                    "syncOnStartup": c.sync_on_startup,
                    "syncOnExit": c.sync_on_exit,
                    "conflictPolicy": c.conflict_policy,
                })
            }
            None => json!({
                "url": "",
                "username": "",
                "hasPassword": false,
                "autoUpload": false,
                "debounceSecs": 3,
                "intervalMins": 15,
                "syncOnStartup": false,
                "syncOnExit": true,
                "conflictPolicy": "keep_both",
            }),
        }
    }
    pub fn save(&self, store: &Store, value: Value) -> Result<Value> {
        if self.busy.load(Ordering::SeqCst) {
            return Err("请等待 WebDAV 同步结束".into());
        }
        let mut c: DavSettings =
            serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        let mut url = reqwest::Url::parse(&c.url).map_err(|_| "WebDAV 地址无效")?;
        if !["https", "http"].contains(&url.scheme())
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || c.username.contains(':')
        {
            return Err("请输入不含凭据和查询参数的 HTTP(S) 目录地址".into());
        }
        let path = format!("{}/", url.path().trim_end_matches('/'));
        url.set_path(&path);
        c.url = url.to_string();
        let password = c.password.take().unwrap_or_default();
        if password.len() > 16384 {
            return Err("密码过长".into());
        }
        let clear = value["clearPassword"].as_bool().unwrap_or(false);
        store.update(|state| {
            c.password = if !password.is_empty() {
                Some(encrypt(&password)?)
            } else {
                state
                    .webdav
                    .as_ref()
                    .filter(|old| old.url == c.url && old.username == c.username && !clear)
                    .and_then(|old| old.password.clone())
            };
            state.webdav = Some(c);
            Ok(())
        })?;
        Ok(Self::visible(store))
    }
    fn request(
        &self,
        c: &DavSettings,
        method: reqwest::Method,
        file: bool,
    ) -> Result<reqwest::RequestBuilder> {
        let base = reqwest::Url::parse(&c.url).map_err(|e| e.to_string())?;
        let url = if file {
            base.join("AllTerm/allterm-config.json")
                .map_err(|e| e.to_string())?
        } else {
            base.join("AllTerm/").map_err(|e| e.to_string())?
        };
        let mut req = self.client.request(method, url);
        if !c.username.is_empty() || c.password.is_some() {
            let password = c
                .password
                .as_deref()
                .map(decrypt)
                .transpose()?
                .unwrap_or_default();
            req = req.basic_auth(&c.username, Some(password));
        }
        Ok(req)
    }
    async fn send(
        &self,
        req: reqwest::RequestBuilder,
        statuses: &[u16],
    ) -> Result<reqwest::Response> {
        let r = req.send().await.map_err(|e| -> String {
            if e.is_timeout() {
                "WebDAV 请求超时".into()
            } else {
                "WebDAV 请求失败，请检查网络、地址及证书".into()
            }
        })?;
        let code = r.status().as_u16();
        if !statuses.contains(&code) {
            return Err(match code {
                401 | 403 => format!("WebDAV 认证或权限不足（HTTP {code}）"),
                404 => "WebDAV 目录或配置文件不存在".into(),
                412 => "远端配置已变化，请重新上传确认".into(),
                300..=399 => "WebDAV 不跟随重定向，请使用最终目录地址".into(),
                _ => format!("WebDAV 请求失败（HTTP {code}）"),
            });
        }
        Ok(r)
    }
    pub async fn sync(&self, store: Arc<Store>, action: &str) -> Result<Value> {
        self.sync_with_passphrase(store, action, None).await
    }

    pub async fn sync_with_passphrase(
        &self,
        store: Arc<Store>,
        action: &str,
        e2ee_passphrase: Option<&str>,
    ) -> Result<Value> {
        self.sync_with_options(store, action, e2ee_passphrase, false)
            .await
    }

    /// Perform WebDAV sync with optional encrypted credential transfer.
    /// Security invariant: `include_secrets == true` REQUIRES a non-empty `e2ee_passphrase`.
    pub async fn sync_with_options(
        &self,
        store: Arc<Store>,
        action: &str,
        e2ee_passphrase: Option<&str>,
        include_secrets: bool,
    ) -> Result<Value> {
        if action == "upload"
            && include_secrets
            && e2ee_passphrase.map(str::trim).unwrap_or("").is_empty()
        {
            return Err("上传连接密码必须设置端到端加密口令！".into());
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("已有 WebDAV 操作正在进行".into());
        }
        struct Busy<'a>(&'a AtomicBool);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst)
            }
        }
        let _busy = Busy(&self.busy);
        let c = store.read().webdav.ok_or("请先保存 WebDAV 设置")?;
        if matches!(action, "test" | "upload") {
            // MKCOL returns 405 when the collection already exists. Verify it
            // with PROPFIND before writing, so permission failures stay visible.
            self.send(
                self.request(&c, reqwest::Method::from_bytes(b"MKCOL").unwrap(), false)?,
                &[201, 405],
            ).await?;
            self.send(
                self.request(&c, reqwest::Method::from_bytes(b"PROPFIND").unwrap(), false)?
                    .header("Depth", "0"),
                &[207],
            ).await?;
        }
        match action {
            "test" => {
                Ok(json!({"message":"WebDAV 连接成功（AllTerm 文件夹可访问）"}))
            }
            "upload" => {
                let head = self
                    .send(
                        self.request(&c, reqwest::Method::HEAD, true)?,
                        &[200, 204, 404],
                    )
                    .await?;
                let exists = head.status().as_u16() != 404;
                let etag = head.headers().get("etag").cloned();
                if exists&&!self.confirm("覆盖远端配置","用本机连接配置覆盖 WebDAV 的 allterm-config.json？不会上传 SSH 密码、私钥内容或主机信任记录。").await{return Ok(json!({"message":"已取消上传"}))}
                let cfg = store.read();
                let profiles = cfg.profiles;
                let count = profiles.len();
                let mut snapshot = Snapshot::new(profiles);
                snapshot.groups = cfg.groups.clone();
                snapshot.preferences = Some(cfg.preferences.clone());
                snapshot.sftp_bookmarks = cfg.preferences.sftp_bookmarks.clone();
                snapshot.local_bookmarks = cfg.preferences.local_bookmarks.clone();
                snapshot.remote_bookmarks = cfg.preferences.remote_bookmarks.clone();
                let mut secrets_count = 0_usize;
                if include_secrets {
                    for (id, enc) in &cfg.secrets {
                        if let Ok(plain) = decrypt(enc) {
                            if !plain.is_empty() {
                                snapshot.secrets.insert(id.clone(), plain);
                                secrets_count += 1;
                            }
                        }
                    }
                }
                let mut body =
                    serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?;
                if let Some(pass) = e2ee_passphrase.filter(|p| !p.is_empty()) {
                    body = e2ee_encrypt(&body, pass)?;
                }
                if body.len() > LIMIT {
                    return Err("配置超过 2 MB 限制".into());
                }
                let mut req = self
                    .request(&c, reqwest::Method::PUT, true)?
                    .header("Content-Type", "application/json; charset=utf-8")
                    .body(body);
                if !exists {
                    req = req.header("If-None-Match", "*");
                } else if let Some(etag) = etag {
                    req = req.header("If-Match", etag);
                }
                self.send(req, &[200, 201, 204]).await?;
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: ts,
                    count,
                });
                let msg = if include_secrets {
                    format!("已加密上传 {count} 个连接配置（含 {secrets_count} 条加密密码）")
                } else {
                    format!("已上传 {count} 个连接配置")
                };
                Ok(json!({"message": msg}))
            }
            "download" => {
                let r = self
                    .send(self.request(&c, reqwest::Method::GET, true)?, &[200])
                    .await?;
                let etag = r
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(ToOwned::to_owned);
                let mut bytes = Vec::new();
                let mut stream = r.bytes_stream();
                while let Some(chunk) = stream.next().await {
                    let chunk = chunk.map_err(|e| e.to_string())?;
                    if bytes.len() + chunk.len() > LIMIT {
                        return Err("远端配置超过 2 MB 限制".into());
                    }
                    bytes.extend_from_slice(&chunk);
                }
                let plain = e2ee_decrypt(&bytes, e2ee_passphrase.unwrap_or_default())?;
                let mut snapshot: Snapshot = serde_json::from_slice(&plain)
                    .map_err(|_| "远端配置不是有效的 AllTerm JSON 文件")?;
                let restored_secrets = std::mem::take(&mut snapshot.secrets);
                let restored_groups = std::mem::take(&mut snapshot.groups);
                let restored_prefs = snapshot.preferences.take();
                let restored_bookmarks = std::mem::take(&mut snapshot.sftp_bookmarks);
                let restored_local_bookmarks = std::mem::take(&mut snapshot.local_bookmarks);
                let restored_remote_bookmarks = std::mem::take(&mut snapshot.remote_bookmarks);
                let restored_secrets_count = restored_secrets.len();
                let profiles = snapshot.validate()?;
                let count = profiles.len();
                let prompt_text = if restored_secrets_count > 0 {
                    format!("用远端 {count} 个连接（含 {restored_secrets_count} 条加密密码）及全部应用配置替换本机配置？\n原配置备份到 connections.before-webdav.json。")
                } else {
                    format!("用远端 {count} 个连接及全部应用配置替换本机配置？\n原配置备份到 connections.before-webdav.json。保存的 SSH 密码将清除；主机信任记录保留，现有会话不关闭。")
                };
                if !self.confirm("恢复 WebDAV 配置", &prompt_text).await {
                    return Ok(json!({"message":"已取消恢复"}));
                }
                if !restored_secrets.is_empty() {
                    store.restore_with_secrets(profiles, restored_secrets)?;
                } else {
                    store.restore(profiles)?;
                }
                let has_extra = !restored_groups.is_empty()
                    || restored_prefs.is_some()
                    || !restored_bookmarks.is_empty()
                    || !restored_local_bookmarks.is_empty()
                    || !restored_remote_bookmarks.is_empty();
                if has_extra {
                    let _ = store.update(|c| {
                        if !restored_groups.is_empty() {
                            c.groups = restored_groups;
                        }
                        if let Some(prefs) = restored_prefs {
                            if let Ok(valid) = prefs.validate() {
                                c.preferences = valid;
                            }
                        }
                        if !restored_bookmarks.is_empty() {
                            c.preferences.sftp_bookmarks = restored_bookmarks;
                        }
                        if !restored_local_bookmarks.is_empty() {
                            c.preferences.local_bookmarks = restored_local_bookmarks;
                        }
                        if !restored_remote_bookmarks.is_empty() {
                            c.preferences.remote_bookmarks = restored_remote_bookmarks;
                        }
                        Ok(())
                    });
                }
                if let Ok(mut g) = self.last_etag.lock() {
                    *g = etag;
                }
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: ts,
                    count,
                });
                let msg = if restored_secrets_count > 0 {
                    format!("已恢复 {count} 个连接及 {restored_secrets_count} 条加密密码，原配置已备份")
                } else {
                    format!("已恢复 {count} 个连接，原配置已在本机备份")
                };
                Ok(json!({"message": msg}))
            }
            _ => Err("无效的同步操作".into()),
        }
    }

    /// Background non-interactive auto-upload used by the debounced sync scheduler.
    /// Respects `conflict_policy` (`keep_both` backs up local snapshot to `sync/conflicts/`).
    pub async fn auto_upload(
        &self,
        store: Arc<Store>,
        conflicts_dir: Option<&Path>,
        e2ee_passphrase: Option<&str>,
    ) -> Result<Value> {
        let Some(c) = store.read().webdav else {
            return Ok(json!({"message": "未配置 WebDAV"}));
        };
        if !c.auto_upload || c.url.is_empty() {
            return Ok(json!({"message": "自动上传未启用"}));
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return Ok(json!({"message": "同步进行中，已跳过"}));
        }
        struct Busy<'a>(&'a AtomicBool);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _busy = Busy(&self.busy);
        self.set_status(SyncStatus::Syncing);

        let res: Result<Value> = async {
            self.send(
                self.request(&c, reqwest::Method::from_bytes(b"MKCOL").unwrap(), false)?,
                &[201, 405],
            )
            .await?;

            let head = self
                .send(
                    self.request(&c, reqwest::Method::HEAD, true)?,
                    &[200, 204, 404],
                )
                .await?;
            let exists = head.status().as_u16() != 404;
            let remote_etag = head
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);

            let cfg = store.read();
            let profiles = cfg.profiles;
            let count = profiles.len();
            let mut snapshot = Snapshot::new(profiles);
            snapshot.groups = cfg.groups;
            snapshot.preferences = Some(cfg.preferences.clone());
            snapshot.sftp_bookmarks = cfg.preferences.sftp_bookmarks;
            snapshot.local_bookmarks = cfg.preferences.local_bookmarks;
            snapshot.remote_bookmarks = cfg.preferences.remote_bookmarks;
            let mut body =
                serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?;
            if let Some(pass) = e2ee_passphrase.filter(|p| !p.is_empty()) {
                body = e2ee_encrypt(&body, pass)?;
            }
            if body.len() > LIMIT {
                return Err("配置超过 2 MB 限制".into());
            }

            let known_etag = self.last_etag.lock().ok().and_then(|g| g.clone());
            let conflict_detected = exists
                && known_etag.is_some()
                && remote_etag.is_some()
                && known_etag != remote_etag;
            if conflict_detected && c.conflict_policy == "keep_both" {
                if let Some(dir) = conflicts_dir {
                    let _ = crate::paths::write_conflict_backup(dir, "allterm-config", "json", &body);
                }
                return Err("检测到远端配置冲突，本地副本已保存到 sync/conflicts/".into());
            }

            let mut req = self
                .request(&c, reqwest::Method::PUT, true)?
                .header("Content-Type", "application/json; charset=utf-8")
                .body(body);
            if !exists {
                req = req.header("If-None-Match", "*");
            } else if c.conflict_policy != "local_wins" {
                if let Some(ref etag) = remote_etag {
                    req = req.header("If-Match", etag.as_str());
                }
            }
            let put_resp = self.send(req, &[200, 201, 204]).await?;
            let new_etag = put_resp
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned)
                .or(remote_etag);
            if let Ok(mut g) = self.last_etag.lock() {
                *g = new_etag;
            }
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            self.set_status(SyncStatus::Synced {
                timestamp_secs: ts,
                count,
            });
            Ok(json!({"message": format!("已自动上传 {count} 个连接配置")}))
        }
        .await;

        if let Err(ref err) = res {
            self.set_status(SyncStatus::Error(err.clone()));
        }
        res
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Write};
    struct Server {
        child: std::process::Child,
        reader: std::io::BufReader<std::process::ChildStdout>,
        url: String,
    }
    impl Server {
        fn new() -> Self {
            let mut child = std::process::Command::new("node")
                .arg(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../tests/dav-fixture-server.cjs"),
                )
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let info: Value = serde_json::from_str(&line).unwrap();
            Self {
                child,
                reader,
                url: info["url"].as_str().unwrap().into(),
            }
        }
        fn set(&mut self, value: Value) {
            writeln!(self.child.stdin.as_mut().unwrap(), "{value}").unwrap();
            let mut line = String::new();
            self.reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "ok");
        }
    }
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = writeln!(self.child.stdin.as_mut().unwrap(), "exit");
            let _ = self.child.wait();
        }
    }
    #[tokio::test]
    async fn dedicated_folder_is_created_reused_and_permission_errors_are_reported() {
        let mut server = Server::new();
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::load(dir.path().join("connections.json")).unwrap());
        let dav = Dav::new();
        dav.save(&store, json!({"url":server.url,"username":"dav-user","password":"dav-password"})).unwrap();
        assert!(dav.sync(store.clone(), "download").await.unwrap_err().contains("不存在"));
        dav.sync(store.clone(), "test").await.unwrap();
        dav.sync(store.clone(), "test").await.unwrap();
        dav.sync(store.clone(), "upload").await.unwrap();
        writeln!(server.child.stdin.as_mut().unwrap(), "{}", json!({"requests":true})).unwrap();
        let mut line = String::new();
        server.reader.read_line(&mut line).unwrap();
        let requests: Vec<Value> = serde_json::from_str(&line).unwrap();
        assert!(requests.iter().all(|r| r["url"].as_str().unwrap().starts_with("/dav/AllTerm/")));
        assert!(requests.iter().any(|r| r["method"] == "PUT" && r["url"] == "/dav/AllTerm/allterm-config.json"));
        server.set(json!({"mkcolStatus":403}));
        assert!(dav.sync(store, "upload").await.unwrap_err().contains("权限"));
    }

    #[tokio::test]
    async fn real_webdav_sync_backup_validation_and_credentials() {
        let mut server = Server::new();
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::load(dir.path().join("connections.json")).unwrap());
        let mut dav = Dav::new();
        dav.save(
            &store,
            json!({"url":server.url,"username":"dav-user","password":"dav-password"}),
        )
        .unwrap();
        assert!(!std::fs::read_to_string(&store.path)
            .unwrap()
            .contains("dav-password"));
        dav.sync(store.clone(), "test").await.unwrap();
        dav.sync(store.clone(), "upload").await.unwrap();
        assert!(dav.sync(store.clone(), "upload").await.unwrap()["message"]
            .as_str()
            .unwrap()
            .contains("取消"));
        let remote = json!({"format":"allterm-connections","version":1,"profiles":[{"id":"remote","name":"远端主机","host":"192.0.2.3","port":22,"username":"deploy","group":"Tests"}]});
        server.set(json!({"body":remote.to_string()}));
        assert!(
            dav.sync(store.clone(), "download").await.unwrap()["message"]
                .as_str()
                .unwrap()
                .contains("取消")
        );
        assert!(store.read().profiles.is_empty());
        dav.approved = true;
        dav.sync(store.clone(), "download").await.unwrap();
        assert_eq!(store.read().profiles[0].name, "远端主机");
        assert!(dir.path().join("connections.before-webdav.json").exists());
        let telnet = json!({"format":"allterm-connections","version":2,"profiles":[{"id":"network-device","name":"Telnet device","protocol":"telnet","host":"192.0.2.4","port":23}]});
        server.set(json!({"body":telnet.to_string()}));
        dav.sync(store.clone(), "download").await.unwrap();
        assert_eq!(
            store.read().profiles[0].protocol,
            crate::store::Protocol::Telnet
        );
        let backup: crate::store::Config = serde_json::from_slice(
            &std::fs::read(dir.path().join("connections.before-webdav.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(backup.profiles[0].name, "远端主机");
        let mut mislabeled = telnet;
        mislabeled["version"] = json!(1);
        server.set(json!({"body":mislabeled.to_string()}));
        assert!(dav
            .sync(store.clone(), "download")
            .await
            .unwrap_err()
            .contains("版本 2"));
        assert_eq!(
            store.read().profiles[0].protocol,
            crate::store::Protocol::Telnet
        );
        let serial = json!({"format":"allterm-connections","version":2,"profiles":[{"id":"console","name":"Serial console","protocol":"serial","serial":{"device":"COM3","baudRate":9600,"dataBits":7,"parity":"even","stopBits":2,"flowControl":"hardware"}}]});
        server.set(json!({"body":serial.to_string()}));
        dav.sync(store.clone(), "download").await.unwrap();
        assert_eq!(
            store.read().profiles[0].protocol,
            crate::store::Protocol::Serial
        );
        let settings = store.read().profiles[0].serial.clone().unwrap();
        assert_eq!(settings.device, "COM3");
        assert_eq!(settings.baud_rate, 9600);
        assert_eq!(settings.data_bits, 7);
        assert_eq!(settings.stop_bits, 2);
        assert_eq!(settings.parity, "even");
        assert_eq!(settings.flow_control, "hardware");
        let files = json!({"format":"allterm-connections","version":2,"profiles":[{"id":"files","name":"FTP files","protocol":"ftp","host":"192.0.2.7","port":21,"username":"user"},{"id":"secure","name":"FTPS files","protocol":"ftps","host":"192.0.2.8","port":21,"username":"user","caPath":"my-ca.pem"}]});
        server.set(json!({"body":files.to_string()}));
        dav.sync(store.clone(), "download").await.unwrap();
        assert_eq!(
            store.read().profiles[0].protocol,
            crate::store::Protocol::Ftp
        );
        assert_eq!(
            store.read().profiles[1].protocol,
            crate::store::Protocol::Ftps
        );
        assert_eq!(store.read().profiles[1].ca_path, "my-ca.pem");
        let desktop = json!({"format":"allterm-connections","version":2,"profiles":[{"id":"desktop","name":"Remote desktop","protocol":"rdp","host":"192.0.2.20","port":3390}]});
        server.set(json!({"body":desktop.to_string()}));
        dav.sync(store.clone(), "download").await.unwrap();
        assert_eq!(store.read().profiles[0].protocol, crate::store::Protocol::Rdp);
        assert_eq!(store.read().profiles[0].port,3390);
        let viewer=json!({"format":"allterm-connections","version":2,"profiles":[{"id":"viewer","name":"VNC desktop","protocol":"vnc","host":"192.0.2.21","port":5901}]});
        server.set(json!({"body":viewer.to_string()}));
        dav.sync(store.clone(),"download").await.unwrap();
        assert_eq!(store.read().profiles[0].protocol,crate::store::Protocol::Vnc);
        assert_eq!(store.read().profiles[0].port,5901);
        let mut mfa=json!({"format":"allterm-connections","version":2,"profiles":[{"id":"mfa","name":"MFA","host":"192.0.2.22","port":22,"username":"tester","keyboardInteractive":true}]});
        server.set(json!({"body":mfa.to_string()}));assert!(dav.sync(store.clone(),"download").await.unwrap_err().contains("版本 3"));
        assert_eq!(store.read().profiles[0].protocol,crate::store::Protocol::Vnc);
        mfa["version"]=json!(3);server.set(json!({"body":mfa.to_string()}));dav.sync(store.clone(),"download").await.unwrap();assert!(store.read().profiles[0].keyboard_interactive);
        server.set(json!({"body":"invalid"}));
        assert!(dav
            .sync(store.clone(), "download")
            .await
            .unwrap_err()
            .contains("JSON"));
        assert_eq!(store.read().profiles.len(), 1);
        assert!(store.read().profiles[0].keyboard_interactive);
        server.set(json!({"oversized":true}));
        assert!(dav
            .sync(store.clone(), "download")
            .await
            .unwrap_err()
            .contains("2 MB"));
        let mut agent=json!({"format":"allterm-connections","version":3,"profiles":[{"id":"agent","name":"Agent","host":"192.0.2.23","port":22,"username":"tester","sshAgent":true}]});
        server.set(json!({"oversized":false,"body":agent.to_string()}));assert!(dav.sync(store.clone(),"download").await.unwrap_err().contains("版本 4"));
        assert!(store.read().profiles[0].keyboard_interactive);
        agent["version"]=json!(4);server.set(json!({"body":agent.to_string()}));dav.sync(store.clone(),"download").await.unwrap();assert!(store.read().profiles[0].ssh_agent);
        let c = store.read().webdav.unwrap();
        assert!(dav
            .send(
                dav.request(&c, reqwest::Method::PUT, true)
                    .unwrap()
                    .header("If-Match", "bad")
                    .body("{}"),
                &[201]
            )
            .await
            .unwrap_err()
            .contains("变化"));
        dav.save(
            &store,
            json!({"url":server.url,"username":"dav-user","password":"wrong"}),
        )
        .unwrap();
        assert!(dav
            .sync(store.clone(), "test")
            .await
            .unwrap_err()
            .contains("认证"));
        dav.save(&store,json!({"url":server.url.replace("/dav/","/redirect/"),"username":"dav-user","password":"dav-password"})).unwrap();
        assert!(dav
            .sync(store.clone(), "download")
            .await
            .unwrap_err()
            .contains("重定向"));
    }

    #[tokio::test]
    async fn upload_with_secrets_requires_non_empty_passphrase() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::load(dir.path().join("connections.json")).unwrap());
        let dav = Dav::new();
        let err = dav
            .sync_with_options(store.clone(), "upload", None, true)
            .await
            .unwrap_err();
        assert!(err.contains("必须设置端到端加密口令"));
        let err2 = dav
            .sync_with_options(store, "upload", Some("   "), true)
            .await
            .unwrap_err();
        assert!(err2.contains("必须设置端到端加密口令"));
    }

    #[test]
    fn webdav_e2ee_roundtrip_and_wrong_passphrase_rejected() {
        let payload = br#"{"version":4,"profiles":[]}"#;
        let encrypted = e2ee_encrypt(payload, "correct-horse-battery").unwrap();
        let decrypted = e2ee_decrypt(&encrypted, "correct-horse-battery").unwrap();
        assert_eq!(decrypted, payload);
        assert!(e2ee_decrypt(&encrypted, "wrong-pass").is_err());
        assert!(e2ee_decrypt(&encrypted, "").is_err());
    }

    #[tokio::test]
    async fn debounced_auto_upload_coalesces_rapid_changes() {
        let (tx, rx) = mpsc::channel(16);
        let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let runs_c = runs.clone();
        let handle = tokio::spawn(run_auto_upload_loop(rx, 1, 0, move || {
            let runs_c = runs_c.clone();
            async move {
                runs_c.fetch_add(1, Ordering::SeqCst);
            }
        }));
        for _ in 0..5 {
            tx.send(SyncTrigger::LocalChanged).await.unwrap();
        }
        tx.send(SyncTrigger::Shutdown).await.unwrap();
        handle.await.unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }
}
