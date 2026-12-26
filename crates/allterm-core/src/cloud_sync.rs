use crate::store::{
    decrypt, encrypt, is_native_secret, GithubSyncSettings, Result, S3Settings, Snapshot, Store,
    SyncProvider,
};
use crate::webdav::{e2ee_decrypt, e2ee_encrypt, Dav, SyncStatus};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::hmac;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{SystemTime, UNIX_EPOCH};

const LIMIT: usize = 2 * 1024 * 1024;

pub struct CloudSync {
    busy: AtomicBool,
    client: reqwest::Client,
    status: Mutex<SyncStatus>,
    last_etag: Mutex<Option<String>>,
}

impl Default for CloudSync {
    fn default() -> Self {
        Self::new()
    }
}

impl CloudSync {
    pub fn new() -> Self {
        Self {
            busy: AtomicBool::new(false),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(25))
                .user_agent("AllTerm/0.3.5")
                .build()
                .unwrap(),
            status: Mutex::new(SyncStatus::Idle),
            last_etag: Mutex::new(None),
        }
    }

    pub fn active_provider(store: &Store) -> SyncProvider {
        store.inspect(|c| c.sync.provider)
    }

    pub fn is_configured(store: &Store) -> bool {
        store.inspect(|c| match c.sync.provider {
            SyncProvider::Webdav => c
                .webdav
                .as_ref()
                .is_some_and(|d| !d.url.trim().is_empty()),
            SyncProvider::S3 => {
                !c.sync.s3.endpoint.trim().is_empty()
                    && !c.sync.s3.bucket.trim().is_empty()
                    && !c.sync.s3.access_key_id.trim().is_empty()
                    && c.sync
                        .s3
                        .secret_access_key
                        .as_deref()
                        .is_some_and(is_native_secret)
            }
            SyncProvider::GithubGist => c
                .sync
                .github
                .token
                .as_deref()
                .is_some_and(is_native_secret),
            SyncProvider::GithubRepo => {
                c.sync
                    .github
                    .token
                    .as_deref()
                    .is_some_and(is_native_secret)
                    && !c.sync.github.repo.trim().is_empty()
            }
        })
    }

    pub fn status(&self, dav: &Dav, store: &Store) -> SyncStatus {
        match Self::active_provider(store) {
            SyncProvider::Webdav => dav.status(),
            _ => self
                .status
                .lock()
                .map(|g| g.clone())
                .unwrap_or(SyncStatus::Idle),
        }
    }

    pub fn set_status(&self, next: SyncStatus) {
        if let Ok(mut g) = self.status.lock() {
            *g = next;
        }
    }

    pub fn mark_pending(&self, dav: &Dav, store: &Store) {
        match Self::active_provider(store) {
            SyncProvider::Webdav => dav.mark_pending(),
            _ => {
                if let Ok(mut g) = self.status.lock() {
                    let n = match &*g {
                        SyncStatus::Pending(c) => c.saturating_add(1),
                        _ => 1,
                    };
                    *g = SyncStatus::Pending(n);
                }
            }
        }
    }

    pub fn set_provider(&self, store: &Store, provider: SyncProvider) -> Result<()> {
        store.update(|c| {
            c.sync.provider = provider;
            Ok(())
        })
    }

    pub fn save_s3(&self, store: &Store, input: Value) -> Result<Value> {
        let endpoint = input["endpoint"].as_str().unwrap_or("").trim().trim_end_matches('/').to_string();
        let region = {
            let r = input["region"].as_str().unwrap_or("").trim();
            if r.is_empty() { "auto".to_string() } else { r.to_string() }
        };
        let bucket = input["bucket"].as_str().unwrap_or("").trim().to_string();
        let object_key = {
            let k = input["objectKey"].as_str().unwrap_or("").trim().trim_start_matches('/');
            if k.is_empty() {
                "AllTerm/allterm-config.json".to_string()
            } else {
                k.to_string()
            }
        };
        let access_key_id = input["accessKeyId"].as_str().unwrap_or("").trim().to_string();
        let raw_secret = input["secretAccessKey"].as_str().unwrap_or("").trim().to_string();
        let path_style = input["pathStyle"].as_bool().unwrap_or(true);
        let auto_upload = input["autoUpload"].as_bool().unwrap_or(false);
        let conflict_policy = input["conflictPolicy"]
            .as_str()
            .filter(|p| matches!(*p, "keep_both" | "local_wins" | "remote_wins"))
            .unwrap_or("keep_both")
            .to_string();

        if endpoint.is_empty() || bucket.is_empty() || access_key_id.is_empty() {
            return Err("请填写完整的 S3 Endpoint、Bucket 和 Access Key ID".into());
        }
        if !endpoint.starts_with("https://") && !endpoint.starts_with("http://") {
            return Err("S3 Endpoint 必须以 http:// 或 https:// 开头".into());
        }
        if object_key.contains("..") {
            return Err("S3 对象路径不能包含 ..".into());
        }

        let existing = store.inspect(|c| c.sync.s3.secret_access_key.clone());
        let secret_access_key = if !raw_secret.is_empty() {
            Some(encrypt(&raw_secret)?)
        } else if let Some(prev) = existing.filter(|s| is_native_secret(s)) {
            Some(prev)
        } else {
            return Err("首次配置 S3 请填写 Secret Access Key".into());
        };

        store.update(|c| {
            c.sync.provider = SyncProvider::S3;
            c.sync.auto_upload = auto_upload;
            c.sync.conflict_policy = conflict_policy;
            c.sync.s3 = S3Settings {
                endpoint,
                region,
                bucket,
                object_key,
                access_key_id,
                secret_access_key,
                path_style,
            };
            Ok(())
        })?;
        Ok(json!({"message": "S3 同步设置已保存"}))
    }

    pub fn save_github(&self, store: &Store, provider: SyncProvider, input: Value) -> Result<Value> {
        let raw_token = input["token"].as_str().unwrap_or("").trim().to_string();
        let gist_id = input["gistId"].as_str().unwrap_or("").trim().to_string();
        let repo = input["repo"].as_str().unwrap_or("").trim().trim_matches('/').to_string();
        let branch = {
            let b = input["branch"].as_str().unwrap_or("").trim();
            if b.is_empty() { "main".to_string() } else { b.to_string() }
        };
        let file_path = {
            let f = input["filePath"].as_str().unwrap_or("").trim().trim_start_matches('/');
            if f.is_empty() { "allterm-config.json".to_string() } else { f.to_string() }
        };
        let api_base = {
            let a = input["apiBase"].as_str().unwrap_or("").trim().trim_end_matches('/');
            if a.is_empty() { "https://api.github.com".to_string() } else { a.to_string() }
        };
        let auto_upload = input["autoUpload"].as_bool().unwrap_or(false);
        let conflict_policy = input["conflictPolicy"]
            .as_str()
            .filter(|p| matches!(*p, "keep_both" | "local_wins" | "remote_wins"))
            .unwrap_or("keep_both")
            .to_string();

        if !api_base.starts_with("https://") && !api_base.starts_with("http://") {
            return Err("GitHub API 地址必须以 http:// 或 https:// 开头".into());
        }
        if provider == SyncProvider::GithubRepo && (!repo.contains('/') || repo.split('/').count() != 2) {
            return Err("私有仓库格式应为 owner/repo（例如 user/allterm-sync）".into());
        }
        if file_path.contains("..") {
            return Err("同步文件路径不能包含 ..".into());
        }

        let existing = store.inspect(|c| c.sync.github.token.clone());
        let token = if !raw_token.is_empty() {
            Some(encrypt(&raw_token)?)
        } else if let Some(prev) = existing.filter(|s| is_native_secret(s)) {
            Some(prev)
        } else {
            return Err("首次配置 GitHub 同步请填写 Personal Access Token (PAT)".into());
        };

        store.update(|c| {
            c.sync.provider = provider;
            c.sync.auto_upload = auto_upload;
            c.sync.conflict_policy = conflict_policy;
            c.sync.github = GithubSyncSettings {
                token,
                gist_id,
                repo,
                branch,
                file_path,
                api_base,
            };
            Ok(())
        })?;
        let label = match provider {
            SyncProvider::GithubGist => "GitHub Gist",
            _ => "GitHub 仓库",
        };
        Ok(json!({"message": format!("{label} 同步设置已保存")}))
    }

    pub async fn sync_with_options(
        &self,
        dav: &Dav,
        store: Arc<Store>,
        action: &str,
        e2ee_passphrase: Option<&str>,
        include_secrets: bool,
    ) -> Result<Value> {
        let provider = Self::active_provider(&store);
        if provider == SyncProvider::Webdav {
            return dav
                .sync_with_options(store, action, e2ee_passphrase, include_secrets)
                .await;
        }
        if action == "upload"
            && include_secrets
            && e2ee_passphrase.map(str::trim).unwrap_or("").is_empty()
        {
            return Err("上传连接密码必须设置端到端加密口令！".into());
        }
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("已有同步操作正在进行".into());
        }
        struct Busy<'a>(&'a AtomicBool);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::SeqCst);
            }
        }
        let _busy = Busy(&self.busy);
        self.set_status(SyncStatus::Syncing);

        let res = match provider {
            SyncProvider::S3 => {
                self.sync_s3(&store, action, e2ee_passphrase, include_secrets, false, None)
                    .await
            }
            SyncProvider::GithubGist => {
                self.sync_github_gist(&store, action, e2ee_passphrase, include_secrets)
                    .await
            }
            SyncProvider::GithubRepo => {
                self.sync_github_repo(&store, action, e2ee_passphrase, include_secrets)
                    .await
            }
            SyncProvider::Webdav => unreachable!(),
        };
        if let Err(e) = &res {
            self.set_status(SyncStatus::Error(e.clone()));
        }
        res
    }

    pub async fn auto_upload(
        &self,
        dav: &Dav,
        store: Arc<Store>,
        conflicts_dir: Option<&Path>,
        e2ee_passphrase: Option<&str>,
    ) -> Result<Value> {
        let provider = Self::active_provider(&store);
        if provider == SyncProvider::Webdav {
            return dav.auto_upload(store, conflicts_dir, e2ee_passphrase).await;
        }
        if !store.inspect(|c| c.sync.auto_upload) || !Self::is_configured(&store) {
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

        let res = match provider {
            SyncProvider::S3 => {
                self.sync_s3(&store, "upload", e2ee_passphrase, false, true, conflicts_dir)
                    .await
            }
            SyncProvider::GithubGist => {
                self.sync_github_gist(&store, "upload", e2ee_passphrase, false)
                    .await
            }
            SyncProvider::GithubRepo => {
                self.sync_github_repo(&store, "upload", e2ee_passphrase, false)
                    .await
            }
            SyncProvider::Webdav => unreachable!(),
        };
        if let Err(e) = &res {
            self.set_status(SyncStatus::Error(e.clone()));
        }
        res
    }

    async fn sync_s3(
        &self,
        store: &Store,
        action: &str,
        e2ee_passphrase: Option<&str>,
        include_secrets: bool,
        is_auto: bool,
        conflicts_dir: Option<&Path>,
    ) -> Result<Value> {
        let (s3, conflict_policy) = store.inspect(|c| (c.sync.s3.clone(), c.sync.conflict_policy.clone()));
        let secret_enc = s3
            .secret_access_key
            .as_deref()
            .filter(|s| is_native_secret(s))
            .ok_or("请先保存 S3 Secret Access Key")?;
        let secret_key = decrypt(secret_enc).map_err(|_| "S3 密钥解密失败，请重新保存")?;
        let (url, host, canonical_uri) = build_s3_url(&s3)?;
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        match action {
            "test" => {
                let auth = sign_s3_request(
                    "HEAD",
                    &canonical_uri,
                    "",
                    &host,
                    &s3.region,
                    &s3.access_key_id,
                    &secret_key,
                    b"",
                    now_secs,
                );
                let resp = self
                    .client
                    .head(&url)
                    .header("x-amz-date", &auth.amz_date)
                    .header("x-amz-content-sha256", &auth.payload_hash)
                    .header("Authorization", &auth.authorization)
                    .send()
                    .await
                    .map_err(|e| format!("S3 连接失败: {e}"))?;
                let code = resp.status().as_u16();
                if matches!(code, 200 | 204 | 404) {
                    self.set_status(SyncStatus::Idle);
                    Ok(json!({"message": format!("S3 连接成功（Bucket {} 可访问）", s3.bucket)}))
                } else {
                    Err(format!("S3 认证或访问失败（HTTP {code}）"))
                }
            }
            "upload" => {
                let head_auth = sign_s3_request(
                    "HEAD",
                    &canonical_uri,
                    "",
                    &host,
                    &s3.region,
                    &s3.access_key_id,
                    &secret_key,
                    b"",
                    now_secs,
                );
                let head_resp = self
                    .client
                    .head(&url)
                    .header("x-amz-date", &head_auth.amz_date)
                    .header("x-amz-content-sha256", &head_auth.payload_hash)
                    .header("Authorization", &head_auth.authorization)
                    .send()
                    .await
                    .map_err(|e| format!("S3 请求失败: {e}"))?;
                let remote_etag = head_resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(ToOwned::to_owned);
                let exists = head_resp.status().as_u16() != 404;

                let (body, count, secrets_count) =
                    build_snapshot_payload(store, e2ee_passphrase, include_secrets)?;

                if is_auto {
                    let known = self.last_etag.lock().ok().and_then(|g| g.clone());
                    if exists
                        && known.is_some()
                        && remote_etag.is_some()
                        && known != remote_etag
                        && conflict_policy == "keep_both"
                    {
                        if let Some(dir) = conflicts_dir {
                            let _ = crate::paths::write_conflict_backup(
                                dir,
                                "allterm-s3-config",
                                "json",
                                &body,
                            );
                        }
                        return Err("检测到远端 S3 配置冲突，本地副本已保存到 sync/conflicts/".into());
                    }
                }

                let put_auth = sign_s3_request(
                    "PUT",
                    &canonical_uri,
                    "",
                    &host,
                    &s3.region,
                    &s3.access_key_id,
                    &secret_key,
                    &body,
                    now_secs,
                );
                let resp = self
                    .client
                    .put(&url)
                    .header("Content-Type", "application/json; charset=utf-8")
                    .header("x-amz-date", &put_auth.amz_date)
                    .header("x-amz-content-sha256", &put_auth.payload_hash)
                    .header("Authorization", &put_auth.authorization)
                    .body(body)
                    .send()
                    .await
                    .map_err(|e| format!("S3 上传失败: {e}"))?;
                if !resp.status().is_success() {
                    let code = resp.status().as_u16();
                    let detail = resp.text().await.unwrap_or_default();
                    return Err(format!("S3 上传失败（HTTP {code}）: {}", truncate(&detail, 140)));
                }
                if let Some(etag) = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(ToOwned::to_owned)
                {
                    if let Ok(mut g) = self.last_etag.lock() {
                        *g = Some(etag);
                    }
                }
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: now_secs,
                    count,
                });
                let msg = if include_secrets {
                    format!("已通过 S3 加密上传 {count} 个连接（含 {secrets_count} 条密码）")
                } else {
                    format!("已通过 S3 上传 {count} 个连接及全部配置")
                };
                Ok(json!({"message": msg}))
            }
            "download" => {
                let auth = sign_s3_request(
                    "GET",
                    &canonical_uri,
                    "",
                    &host,
                    &s3.region,
                    &s3.access_key_id,
                    &secret_key,
                    b"",
                    now_secs,
                );
                let resp = self
                    .client
                    .get(&url)
                    .header("x-amz-date", &auth.amz_date)
                    .header("x-amz-content-sha256", &auth.payload_hash)
                    .header("Authorization", &auth.authorization)
                    .send()
                    .await
                    .map_err(|e| format!("S3 下载失败: {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("S3 下载失败（HTTP {}）", resp.status().as_u16()));
                }
                let etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(ToOwned::to_owned);
                let bytes = resp.bytes().await.map_err(|e| format!("读取 S3 响应失败: {e}"))?;
                if bytes.len() > LIMIT {
                    return Err("远端配置超过 2 MB 限制".into());
                }
                let msg = restore_snapshot_payload(store, &bytes, e2ee_passphrase, "S3")?;
                if let Ok(mut g) = self.last_etag.lock() {
                    *g = etag;
                }
                let count = store.inspect(|c| c.profiles.len());
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: now_secs,
                    count,
                });
                Ok(json!({"message": msg}))
            }
            _ => Err("无效的同步操作".into()),
        }
    }

    async fn sync_github_gist(
        &self,
        store: &Store,
        action: &str,
        e2ee_passphrase: Option<&str>,
        include_secrets: bool,
    ) -> Result<Value> {
        let gh = store.inspect(|c| c.sync.github.clone());
        let token = decrypt(
            gh.token
                .as_deref()
                .filter(|s| is_native_secret(s))
                .ok_or("请先保存 GitHub Token")?,
        )
        .map_err(|_| "GitHub Token 解密失败，请重新保存")?;
        let base = gh.api_base.trim_end_matches('/');
        let file_name = if gh.file_path.trim().is_empty() {
            "allterm-config.json".to_string()
        } else {
            gh.file_path
                .trim()
                .rsplit('/')
                .next()
                .unwrap_or("allterm-config.json")
                .to_string()
        };
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        match action {
            "test" => {
                let url = if gh.gist_id.trim().is_empty() {
                    format!("{base}/user")
                } else {
                    format!("{base}/gists/{}", gh.gist_id.trim())
                };
                let resp = self
                    .client
                    .get(&url)
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .send()
                    .await
                    .map_err(|e| format!("GitHub 连接失败: {e}"))?;
                if resp.status().is_success() {
                    self.set_status(SyncStatus::Idle);
                    Ok(json!({"message": "GitHub Gist 连接成功"}))
                } else {
                    Err(format!("GitHub Gist 验证失败（HTTP {}）", resp.status().as_u16()))
                }
            }
            "upload" => {
                let (body, count, secrets_count) =
                    build_snapshot_payload(store, e2ee_passphrase, include_secrets)?;
                let content = String::from_utf8(body).map_err(|_| "配置编码异常")?;
                let mut files_obj = serde_json::Map::new();
                files_obj.insert(file_name.clone(), json!({ "content": content }));

                let resp = if gh.gist_id.trim().is_empty() {
                    self.client
                        .post(format!("{base}/gists"))
                        .header("Authorization", format!("Bearer {token}"))
                        .header("Accept", "application/vnd.github+json")
                        .header("X-GitHub-Api-Version", "2022-11-28")
                        .json(&json!({
                            "description": "AllTerm encrypted configuration sync",
                            "public": false,
                            "files": files_obj,
                        }))
                        .send()
                        .await
                        .map_err(|e| format!("创建 Gist 失败: {e}"))?
                } else {
                    self.client
                        .patch(format!("{base}/gists/{}", gh.gist_id.trim()))
                        .header("Authorization", format!("Bearer {token}"))
                        .header("Accept", "application/vnd.github+json")
                        .header("X-GitHub-Api-Version", "2022-11-28")
                        .json(&json!({ "files": files_obj }))
                        .send()
                        .await
                        .map_err(|e| format!("更新 Gist 失败: {e}"))?
                };
                if !resp.status().is_success() {
                    let code = resp.status().as_u16();
                    return Err(format!("GitHub Gist 上传失败（HTTP {code}）"));
                }
                let val: Value = resp.json().await.map_err(|e| format!("解析响应失败: {e}"))?;
                let saved_id = val["id"].as_str().unwrap_or("").to_string();
                if gh.gist_id.trim().is_empty() && !saved_id.is_empty() {
                    let _ = store.update(|c| {
                        c.sync.github.gist_id = saved_id.clone();
                        Ok(())
                    });
                }
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: now_secs,
                    count,
                });
                let msg = if include_secrets {
                    format!("已加密上传 {count} 个连接至私有 Gist（含 {secrets_count} 条密码）")
                } else {
                    format!("已上传 {count} 个连接至私有 Gist")
                };
                Ok(json!({ "message": msg, "gistId": saved_id }))
            }
            "download" => {
                if gh.gist_id.trim().is_empty() {
                    return Err("请先填写 Gist ID".into());
                }
                let resp = self
                    .client
                    .get(format!("{base}/gists/{}", gh.gist_id.trim()))
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .send()
                    .await
                    .map_err(|e| format!("拉取 Gist 失败: {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("拉取 Gist 失败（HTTP {}）", resp.status().as_u16()));
                }
                let val: Value = resp.json().await.map_err(|e| format!("解析 Gist 失败: {e}"))?;
                let file_entry = &val["files"][&file_name];
                if file_entry.is_null() {
                    return Err(format!("Gist 中未找到文件 {file_name}"));
                }
                let raw_bytes: Vec<u8> = if file_entry["truncated"].as_bool() == Some(true) {
                    let raw_url = file_entry["raw_url"]
                        .as_str()
                        .ok_or_else(|| format!("Gist 文件 {file_name} 已截断且缺少 raw_url"))?;
                    let raw_resp = self
                        .client
                        .get(raw_url)
                        .header("Authorization", format!("Bearer {token}"))
                        .header("X-GitHub-Api-Version", "2022-11-28")
                        .send()
                        .await
                        .map_err(|e| format!("拉取 Gist 原始内容失败: {e}"))?;
                    if !raw_resp.status().is_success() {
                        return Err(format!(
                            "拉取 Gist 原始内容失败（HTTP {}）",
                            raw_resp.status().as_u16()
                        ));
                    }
                    let bytes = raw_resp
                        .bytes()
                        .await
                        .map_err(|e| format!("读取 Gist 原始内容失败: {e}"))?;
                    if bytes.len() > LIMIT {
                        return Err("远端配置超过 2 MB 限制".into());
                    }
                    bytes.to_vec()
                } else {
                    let content = file_entry["content"]
                        .as_str()
                        .ok_or_else(|| format!("Gist 中未找到文件 {file_name}"))?;
                    content.as_bytes().to_vec()
                };
                let msg = restore_snapshot_payload(
                    store,
                    &raw_bytes,
                    e2ee_passphrase,
                    "GitHub Gist",
                )?;
                let count = store.inspect(|c| c.profiles.len());
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: now_secs,
                    count,
                });
                Ok(json!({ "message": msg }))
            }
            _ => Err("无效的同步操作".into()),
        }
    }

    async fn sync_github_repo(
        &self,
        store: &Store,
        action: &str,
        e2ee_passphrase: Option<&str>,
        include_secrets: bool,
    ) -> Result<Value> {
        let gh = store.inspect(|c| c.sync.github.clone());
        let token = decrypt(
            gh.token
                .as_deref()
                .filter(|s| is_native_secret(s))
                .ok_or("请先保存 GitHub Token")?,
        )
        .map_err(|_| "GitHub Token 解密失败，请重新保存")?;
        let base = gh.api_base.trim_end_matches('/');
        let repo = gh.repo.trim().trim_matches('/');
        let branch = if gh.branch.trim().is_empty() {
            "main"
        } else {
            gh.branch.trim()
        };
        let path = if gh.file_path.trim().is_empty() {
            "allterm-config.json"
        } else {
            gh.file_path.trim().trim_start_matches('/')
        };
        let contents_url = format!("{base}/repos/{repo}/contents/{path}");
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        match action {
            "test" => {
                let resp = self
                    .client
                    .get(format!("{base}/repos/{repo}"))
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .send()
                    .await
                    .map_err(|e| format!("GitHub 仓库连接失败: {e}"))?;
                if resp.status().is_success() {
                    self.set_status(SyncStatus::Idle);
                    Ok(json!({"message": format!("GitHub 仓库 {repo} 连接成功")}))
                } else {
                    Err(format!("GitHub 仓库访问失败（HTTP {}）", resp.status().as_u16()))
                }
            }
            "upload" => {
                let existing_resp = self
                    .client
                    .get(format!("{contents_url}?ref={branch}"))
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .send()
                    .await
                    .map_err(|e| format!("查询远端文件失败: {e}"))?;
                let existing_sha = if existing_resp.status().is_success() {
                    existing_resp
                        .json::<Value>()
                        .await
                        .ok()
                        .and_then(|v| v["sha"].as_str().map(ToOwned::to_owned))
                } else {
                    None
                };

                let (body, count, secrets_count) =
                    build_snapshot_payload(store, e2ee_passphrase, include_secrets)?;
                let mut payload = json!({
                    "message": format!("sync: update AllTerm config ({count} profiles)"),
                    "content": STANDARD.encode(&body),
                    "branch": branch,
                });
                if let Some(sha) = existing_sha {
                    payload["sha"] = json!(sha);
                }

                let resp = self
                    .client
                    .put(&contents_url)
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .json(&payload)
                    .send()
                    .await
                    .map_err(|e| format!("GitHub 仓库上传失败: {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("GitHub 仓库上传失败（HTTP {}）", resp.status().as_u16()));
                }
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: now_secs,
                    count,
                });
                let msg = if include_secrets {
                    format!("已加密上传 {count} 个连接至 {repo}（含 {secrets_count} 条密码）")
                } else {
                    format!("已上传 {count} 个连接至 {repo}")
                };
                Ok(json!({ "message": msg }))
            }
            "download" => {
                let resp = self
                    .client
                    .get(format!("{contents_url}?ref={branch}"))
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .send()
                    .await
                    .map_err(|e| format!("GitHub 仓库下载失败: {e}"))?;
                if !resp.status().is_success() {
                    return Err(format!("GitHub 仓库下载失败（HTTP {}）", resp.status().as_u16()));
                }
                let val: Value = resp.json().await.map_err(|e| format!("解析响应失败: {e}"))?;
                let encoded = val["content"]
                    .as_str()
                    .ok_or("远端文件缺少 content 字段")?
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>();
                let raw = STANDARD
                    .decode(encoded)
                    .map_err(|_| "远端文件 Base64 解码失败")?;
                let msg = restore_snapshot_payload(store, &raw, e2ee_passphrase, "GitHub 仓库")?;
                let count = store.inspect(|c| c.profiles.len());
                self.set_status(SyncStatus::Synced {
                    timestamp_secs: now_secs,
                    count,
                });
                Ok(json!({ "message": msg }))
            }
            _ => Err("无效的同步操作".into()),
        }
    }
}

fn build_snapshot_payload(
    store: &Store,
    e2ee_passphrase: Option<&str>,
    include_secrets: bool,
) -> Result<(Vec<u8>, usize, usize)> {
    let cfg = store.read();
    let count = cfg.profiles.len();
    let mut snapshot = Snapshot::new(cfg.profiles);
    snapshot.groups = cfg.groups;
    snapshot.preferences = Some(cfg.preferences.clone());
    snapshot.sftp_bookmarks = cfg.preferences.sftp_bookmarks;
    snapshot.local_bookmarks = cfg.preferences.local_bookmarks;
    snapshot.remote_bookmarks = cfg.preferences.remote_bookmarks;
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
    let mut body = serde_json::to_vec_pretty(&snapshot).map_err(|e| e.to_string())?;
    if let Some(pass) = e2ee_passphrase.filter(|p| !p.trim().is_empty()) {
        body = e2ee_encrypt(&body, pass)?;
    }
    if body.len() > LIMIT {
        return Err("配置超过 2 MB 限制".into());
    }
    Ok((body, count, secrets_count))
}

fn restore_snapshot_payload(
    store: &Store,
    bytes: &[u8],
    e2ee_passphrase: Option<&str>,
    label: &str,
) -> Result<String> {
    let plain = e2ee_decrypt(bytes, e2ee_passphrase.unwrap_or_default())?;
    let mut snapshot: Snapshot =
        serde_json::from_slice(&plain).map_err(|_| "远端配置不是有效的 AllTerm JSON 文件")?;
    let restored_secrets = std::mem::take(&mut snapshot.secrets);
    let restored_groups = std::mem::take(&mut snapshot.groups);
    let restored_prefs = snapshot.preferences.take();
    let restored_bookmarks = std::mem::take(&mut snapshot.sftp_bookmarks);
    let restored_local_bookmarks = std::mem::take(&mut snapshot.local_bookmarks);
    let restored_remote_bookmarks = std::mem::take(&mut snapshot.remote_bookmarks);
    let restored_secrets_count = restored_secrets.len();
    let profiles = snapshot.validate()?;
    let count = profiles.len();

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
    if restored_secrets_count > 0 {
        Ok(format!(
            "已从 {label} 恢复 {count} 个连接及 {restored_secrets_count} 条加密密码"
        ))
    } else {
        Ok(format!("已从 {label} 恢复 {count} 个连接及全部配置"))
    }
}

pub(crate) fn build_s3_url(s3: &S3Settings) -> Result<(String, String, String)> {
    let parsed = reqwest::Url::parse(s3.endpoint.trim()).map_err(|_| "S3 Endpoint URL 格式无效")?;
    let scheme = parsed.scheme();
    let base_host = parsed.host_str().ok_or("S3 Endpoint 缺少主机名")?;
    let port_suffix = parsed
        .port()
        .map(|p| format!(":{p}"))
        .unwrap_or_default();
    let bucket = s3.bucket.trim().trim_matches('/');
    let key = encode_s3_path(s3.object_key.trim().trim_start_matches('/'));
    let base_path = parsed.path().trim_end_matches('/');

    if s3.path_style {
        let host = format!("{base_host}{port_suffix}");
        let canonical_uri = format!("{base_path}/{bucket}/{key}");
        let url = format!("{scheme}://{host}{canonical_uri}");
        Ok((url, host, canonical_uri))
    } else {
        let host = format!("{bucket}.{base_host}{port_suffix}");
        let canonical_uri = format!("{base_path}/{key}");
        let url = format!("{scheme}://{host}{canonical_uri}");
        Ok((url, host, canonical_uri))
    }
}

fn encode_s3_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) struct SigV4Headers {
    pub amz_date: String,
    pub payload_hash: String,
    pub authorization: String,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sign_s3_request(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    region: &str,
    access_key_id: &str,
    secret_key: &str,
    payload: &[u8],
    unix_secs: u64,
) -> SigV4Headers {
    let (date_stamp, amz_date) = format_amz_datetime(unix_secs);
    let payload_hash = sha256_hex(payload);
    let canonical_headers = format!(
        "host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n"
    );
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let k_secret = format!("AWS4{secret_key}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    SigV4Headers {
        amz_date,
        payload_hash,
        authorization,
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_lower(&hasher.finalize())
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&k, data).as_ref().to_vec()
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn format_amz_datetime(unix_secs: u64) -> (String, String) {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let date_stamp = format!("{year:04}{m:02}{d:02}");
    let amz_date = format!("{date_stamp}T{hour:02}{minute:02}{second:02}Z");
    (date_stamp, amz_date)
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect::<String>() + "…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigv4_signing_produces_valid_authorization_header() {
        let h = sign_s3_request(
            "GET",
            "/my-bucket/AllTerm/allterm-config.json",
            "",
            "s3.amazonaws.com",
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            b"",
            1_700_000_000,
        );
        assert_eq!(h.amz_date, "20231114T221320Z");
        assert!(h.authorization.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20231114/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="
        ));
        assert_eq!(h.payload_hash.len(), 64);
    }

    #[test]
    fn s3_url_handles_path_style_and_virtual_host() {
        let mut s3 = S3Settings {
            endpoint: "https://example.r2.cloudflarestorage.com".into(),
            region: "auto".into(),
            bucket: "allterm".into(),
            object_key: "AllTerm/allterm-config.json".into(),
            access_key_id: "ak".into(),
            secret_access_key: None,
            path_style: true,
        };
        let (url, host, uri) = build_s3_url(&s3).unwrap();
        assert_eq!(url, "https://example.r2.cloudflarestorage.com/allterm/AllTerm/allterm-config.json");
        assert_eq!(host, "example.r2.cloudflarestorage.com");
        assert_eq!(uri, "/allterm/AllTerm/allterm-config.json");

        s3.path_style = false;
        let (url2, host2, uri2) = build_s3_url(&s3).unwrap();
        assert_eq!(url2, "https://allterm.example.r2.cloudflarestorage.com/AllTerm/allterm-config.json");
        assert_eq!(host2, "allterm.example.r2.cloudflarestorage.com");
        assert_eq!(uri2, "/AllTerm/allterm-config.json");
    }

    #[test]
    fn sync_settings_persist_with_encrypted_secrets_never_plaintext() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::load(tmp.path().join("connections.json")).unwrap();
        let sync = CloudSync::new();

        sync.save_s3(
            &store,
            json!({
                "endpoint": "https://s3.example.com",
                "region": "auto",
                "bucket": "my-bucket",
                "objectKey": "AllTerm/config.json",
                "accessKeyId": "AK123",
                "secretAccessKey": "SUPER_SECRET_VALUE",
                "pathStyle": true,
                "autoUpload": true,
                "conflictPolicy": "keep_both"
            }),
        )
        .unwrap();
        let raw = std::fs::read_to_string(&store.path).unwrap();
        assert!(!raw.contains("SUPER_SECRET_VALUE"));
        assert!(CloudSync::is_configured(&store));
        assert_eq!(CloudSync::active_provider(&store), SyncProvider::S3);

        sync.save_github(
            &store,
            SyncProvider::GithubGist,
            json!({
                "token": "ghp_SUPER_SECRET_TOKEN",
                "gistId": "abc123",
                "filePath": "allterm-config.json",
                "apiBase": "https://api.github.com",
                "autoUpload": false,
                "conflictPolicy": "local_wins"
            }),
        )
        .unwrap();
        let raw2 = std::fs::read_to_string(&store.path).unwrap();
        assert!(!raw2.contains("ghp_SUPER_SECRET_TOKEN"));
        assert!(CloudSync::is_configured(&store));
        assert_eq!(CloudSync::active_provider(&store), SyncProvider::GithubGist);
    }

    #[tokio::test]
    async fn upload_with_secrets_requires_passphrase_across_providers() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::load(tmp.path().join("connections.json")).unwrap());
        let dav = Dav::new();
        let sync = CloudSync::new();
        sync.set_provider(&store, SyncProvider::S3).unwrap();
        let err = sync
            .sync_with_options(&dav, store.clone(), "upload", None, true)
            .await
            .unwrap_err();
        assert!(err.contains("端到端加密口令"));

        sync.set_provider(&store, SyncProvider::GithubGist).unwrap();
        let err2 = sync
            .sync_with_options(&dav, store.clone(), "upload", Some("  "), true)
            .await
            .unwrap_err();
        assert!(err2.contains("端到端加密口令"));

        sync.set_provider(&store, SyncProvider::GithubRepo).unwrap();
        let err3 = sync
            .sync_with_options(&dav, store, "upload", None, true)
            .await
            .unwrap_err();
        assert!(err3.contains("端到端加密口令"));
    }

    async fn read_http_request(
        stream: &mut tokio::net::TcpStream,
    ) -> (String, String, std::collections::HashMap<String, String>, Vec<u8>) {
        use tokio::io::AsyncReadExt;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP headers");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        let header_text = String::from_utf8(buf[..header_end].to_vec()).unwrap();
        let mut lines = header_text.split("\r\n");
        let req_line = lines.next().unwrap();
        let mut parts = req_line.split_whitespace();
        let method = parts.next().unwrap().to_string();
        let path = parts.next().unwrap().to_string();
        let mut headers = std::collections::HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let content_len: usize = headers
            .get("content-length")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let body_start = header_end + 4;
        while buf.len() - body_start < content_len {
            let n = stream.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP body");
            buf.extend_from_slice(&tmp[..n]);
        }
        let body = buf[body_start..body_start + content_len].to_vec();
        (method, path, headers, body)
    }

    async fn write_http_response(
        stream: &mut tokio::net::TcpStream,
        status: u16,
        reason: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
    ) {
        use tokio::io::AsyncWriteExt;
        let mut head = format!(
            "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in extra_headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        if !body.is_empty() {
            stream.write_all(body).await.unwrap();
        }
        stream.flush().await.unwrap();
    }

    fn seed_test_store(store: &Store) {
        let enc_pw = encrypt("ssh-pass-987").unwrap();
        store
            .update(|c| {
                c.groups.push("GPU 集群".into());
                c.profiles.push(crate::store::Profile {
                    id: "srv-1".into(),
                    name: "Alpha".into(),
                    host: "10.0.0.1".into(),
                    port: 22,
                    username: "root".into(),
                    protocol: crate::store::Protocol::Ssh,
                    serial: None,
                    ca_path: String::new(),
                    keyboard_interactive: false,
                    ssh_agent: false,
                    group: "GPU 集群".into(),
                    key_path: String::new(),
                    jump_id: String::new(),
                    auto_connect: false,
                    os_icon: "ubuntu".into(),
                });
                c.secrets.insert("srv-1".into(), enc_pw);
                c.preferences.ui_theme = "light".into();
                c.preferences.local_bookmarks = vec!["C:\\Temp".into()];
                Ok(())
            })
            .unwrap();
    }

    #[tokio::test]
    async fn e2e_s3_test_upload_download_and_etag_conflict() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let obj: Arc<Mutex<Option<(Vec<u8>, String)>>> = Arc::new(Mutex::new(None));
        let obj_srv = obj.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let (method, path, headers, body) = read_http_request(&mut stream).await;
                assert_eq!(path, "/my-bucket/AllTerm/cfg.json");
                let auth = headers.get("authorization").cloned().unwrap_or_default();
                assert!(auth.starts_with("AWS4-HMAC-SHA256 "));
                assert!(headers.contains_key("x-amz-date"));
                assert_eq!(
                    headers.get("x-amz-content-sha256").map(String::as_str),
                    Some(sha256_hex(&body).as_str())
                );
                match method.as_str() {
                    "HEAD" => {
                        let cur = obj_srv.lock().unwrap().clone();
                        if let Some((_, etag)) = cur {
                            write_http_response(&mut stream, 200, "OK", &[("ETag", &etag)], b"").await;
                        } else {
                            write_http_response(&mut stream, 404, "Not Found", &[], b"").await;
                        }
                    }
                    "PUT" => {
                        let etag = "\"etag-v1\"".to_string();
                        *obj_srv.lock().unwrap() = Some((body, etag.clone()));
                        write_http_response(&mut stream, 200, "OK", &[("ETag", &etag)], b"").await;
                    }
                    "GET" => {
                        let cur = obj_srv.lock().unwrap().clone();
                        if let Some((data, etag)) = cur {
                            write_http_response(
                                &mut stream,
                                200,
                                "OK",
                                &[("ETag", &etag), ("Content-Type", "application/json")],
                                &data,
                            )
                            .await;
                        } else {
                            write_http_response(&mut stream, 404, "Not Found", &[], b"").await;
                        }
                    }
                    other => panic!("unexpected S3 method: {other}"),
                }
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let src_store = Arc::new(Store::load(tmp.path().join("src.json")).unwrap());
        seed_test_store(&src_store);
        let dav = Dav::new();
        let sync = CloudSync::new();
        let s3_cfg = json!({
            "endpoint": format!("http://{addr}"),
            "region": "auto",
            "bucket": "my-bucket",
            "objectKey": "AllTerm/cfg.json",
            "accessKeyId": "AKTEST",
            "secretAccessKey": "SKTEST",
            "pathStyle": true,
            "autoUpload": true,
            "conflictPolicy": "keep_both"
        });
        sync.save_s3(&src_store, s3_cfg.clone()).unwrap();
        sync.sync_with_options(&dav, src_store.clone(), "test", None, false)
            .await
            .unwrap();
        sync.sync_with_options(&dav, src_store.clone(), "upload", Some("e2ee-pw"), true)
            .await
            .unwrap();

        // Download into fresh store
        let dst_store = Arc::new(Store::load(tmp.path().join("dst.json")).unwrap());
        sync.save_s3(&dst_store, s3_cfg).unwrap();
        sync.sync_with_options(&dav, dst_store.clone(), "download", Some("e2ee-pw"), true)
            .await
            .unwrap();
        let cfg = dst_store.read();
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(cfg.profiles[0].name, "Alpha");
        assert_eq!(cfg.groups, vec!["GPU 集群"]);
        assert_eq!(cfg.preferences.ui_theme, "light");
        assert_eq!(cfg.preferences.local_bookmarks, vec!["C:\\Temp"]);
        assert_eq!(
            decrypt(cfg.secrets.get("srv-1").unwrap()).unwrap(),
            "ssh-pass-987"
        );

        // Mutate remote ETag and verify auto_upload detects conflict & writes backup
        if let Some((data, _)) = obj.lock().unwrap().as_mut() {
            let _ = data;
        }
        if let Some(entry) = obj.lock().unwrap().as_mut() {
            entry.1 = "\"etag-remote-v2\"".into();
        }
        let conflicts = tmp.path().join("conflicts");
        let conflict_err = sync
            .auto_upload(&dav, dst_store, Some(&conflicts), Some("e2ee-pw"))
            .await
            .unwrap_err();
        assert!(conflict_err.contains("冲突"));
        assert!(std::fs::read_dir(&conflicts).unwrap().next().is_some());
        server.abort();
    }

    #[tokio::test]
    async fn e2e_github_gist_create_patch_and_truncated_download() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let gist_content: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let gist_srv = gist_content.clone();
        let methods_seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let methods_srv = methods_seen.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let (method, path, headers, body) = read_http_request(&mut stream).await;
                assert_eq!(
                    headers.get("authorization").map(String::as_str),
                    Some("Bearer ghp_test_token")
                );
                assert_eq!(
                    headers.get("x-github-api-version").map(String::as_str),
                    Some("2022-11-28")
                );
                methods_srv.lock().unwrap().push(format!("{method} {path}"));
                match (method.as_str(), path.as_str()) {
                    ("GET", "/user") => {
                        write_http_response(&mut stream, 200, "OK", &[("Content-Type", "application/json")], br#"{"login":"tester"}"#).await;
                    }
                    ("POST", "/gists") => {
                        let val: Value = serde_json::from_slice(&body).unwrap();
                        let c = val["files"]["allterm-config.json"]["content"].as_str().unwrap().to_string();
                        *gist_srv.lock().unwrap() = c;
                        write_http_response(&mut stream, 201, "Created", &[("Content-Type", "application/json")], br#"{"id":"gist-42"}"#).await;
                    }
                    ("PATCH", "/gists/gist-42") => {
                        let val: Value = serde_json::from_slice(&body).unwrap();
                        let c = val["files"]["allterm-config.json"]["content"].as_str().unwrap().to_string();
                        *gist_srv.lock().unwrap() = c;
                        write_http_response(&mut stream, 200, "OK", &[("Content-Type", "application/json")], br#"{"id":"gist-42"}"#).await;
                    }
                    ("GET", "/gists/gist-42") => {
                        // Simulate GitHub truncated response requiring raw_url fetch
                        let payload = json!({
                            "id": "gist-42",
                            "files": {
                                "allterm-config.json": {
                                    "truncated": true,
                                    "content": "{\"truncated",
                                    "raw_url": format!("http://{addr}/raw/gist-42")
                                }
                            }
                        });
                        write_http_response(
                            &mut stream,
                            200,
                            "OK",
                            &[("Content-Type", "application/json")],
                            payload.to_string().as_bytes(),
                        )
                        .await;
                    }
                    ("GET", "/raw/gist-42") => {
                        let data = gist_srv.lock().unwrap().clone();
                        write_http_response(&mut stream, 200, "OK", &[("Content-Type", "text/plain")], data.as_bytes()).await;
                    }
                    other => panic!("unexpected Gist call: {other:?}"),
                }
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let src_store = Arc::new(Store::load(tmp.path().join("src.json")).unwrap());
        seed_test_store(&src_store);
        let dav = Dav::new();
        let sync = CloudSync::new();
        let api_base = format!("http://{addr}");
        sync.save_github(
            &src_store,
            SyncProvider::GithubGist,
            json!({
                "token": "ghp_test_token",
                "gistId": "",
                "filePath": "allterm-config.json",
                "apiBase": api_base,
                "autoUpload": false,
                "conflictPolicy": "keep_both"
            }),
        )
        .unwrap();
        sync.sync_with_options(&dav, src_store.clone(), "test", None, false)
            .await
            .unwrap();
        let created = sync
            .sync_with_options(&dav, src_store.clone(), "upload", Some("gist-pw"), true)
            .await
            .unwrap();
        assert_eq!(created["gistId"].as_str(), Some("gist-42"));
        assert_eq!(src_store.read().sync.github.gist_id, "gist-42");

        // Second upload must PATCH existing gist
        sync.sync_with_options(&dav, src_store.clone(), "upload", Some("gist-pw"), true)
            .await
            .unwrap();

        // Download into fresh store via truncated -> raw_url path
        let dst_store = Arc::new(Store::load(tmp.path().join("dst.json")).unwrap());
        sync.save_github(
            &dst_store,
            SyncProvider::GithubGist,
            json!({
                "token": "ghp_test_token",
                "gistId": "gist-42",
                "filePath": "allterm-config.json",
                "apiBase": api_base,
                "autoUpload": false,
                "conflictPolicy": "keep_both"
            }),
        )
        .unwrap();
        sync.sync_with_options(&dav, dst_store.clone(), "download", Some("gist-pw"), true)
            .await
            .unwrap();
        let cfg = dst_store.read();
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(
            decrypt(cfg.secrets.get("srv-1").unwrap()).unwrap(),
            "ssh-pass-987"
        );
        let seen = methods_seen.lock().unwrap().clone();
        assert!(seen.contains(&"POST /gists".to_string()));
        assert!(seen.contains(&"PATCH /gists/gist-42".to_string()));
        assert!(seen.contains(&"GET /raw/gist-42".to_string()));
        server.abort();
    }

    #[tokio::test]
    async fn e2e_github_repo_create_update_and_download() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let file_state: Arc<Mutex<Option<(String, String)>>> = Arc::new(Mutex::new(None));
        let state_srv = file_state.clone();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let (method, path, headers, body) = read_http_request(&mut stream).await;
                assert_eq!(
                    headers.get("authorization").map(String::as_str),
                    Some("Bearer ghp_repo_token")
                );
                assert_eq!(
                    headers.get("x-github-api-version").map(String::as_str),
                    Some("2022-11-28")
                );
                match (method.as_str(), path.as_str()) {
                    ("GET", "/repos/me/sync") => {
                        write_http_response(&mut stream, 200, "OK", &[("Content-Type", "application/json")], br#"{"full_name":"me/sync"}"#).await;
                    }
                    ("GET", p) if p.starts_with("/repos/me/sync/contents/allterm-config.json") => {
                        let cur = state_srv.lock().unwrap().clone();
                        if let Some((b64, sha)) = cur {
                            // Insert newlines like GitHub API does
                            let wrapped: String = b64
                                .as_bytes()
                                .chunks(60)
                                .map(|c| std::str::from_utf8(c).unwrap())
                                .collect::<Vec<_>>()
                                .join("\n");
                            let payload = json!({ "sha": sha, "content": wrapped });
                            write_http_response(&mut stream, 200, "OK", &[("Content-Type", "application/json")], payload.to_string().as_bytes()).await;
                        } else {
                            write_http_response(&mut stream, 404, "Not Found", &[], br#"{"message":"Not Found"}"#).await;
                        }
                    }
                    ("PUT", "/repos/me/sync/contents/allterm-config.json") => {
                        let val: Value = serde_json::from_slice(&body).unwrap();
                        let b64 = val["content"].as_str().unwrap().to_string();
                        {
                            let mut guard = state_srv.lock().unwrap();
                            if let Some((_, existing_sha)) = guard.as_ref() {
                                assert_eq!(val["sha"].as_str(), Some(existing_sha.as_str()));
                                *guard = Some((b64, "sha-2".into()));
                            } else {
                                assert!(val.get("sha").is_none());
                                *guard = Some((b64, "sha-1".into()));
                            }
                        }
                        write_http_response(&mut stream, 200, "OK", &[("Content-Type", "application/json")], br#"{"content":{"sha":"ok"}}"#).await;
                    }
                    other => panic!("unexpected Repo call: {other:?}"),
                }
            }
        });

        let tmp = tempfile::tempdir().unwrap();
        let src_store = Arc::new(Store::load(tmp.path().join("src.json")).unwrap());
        seed_test_store(&src_store);
        let dav = Dav::new();
        let sync = CloudSync::new();
        let api_base = format!("http://{addr}");
        let gh_cfg = json!({
            "token": "ghp_repo_token",
            "repo": "me/sync",
            "branch": "main",
            "filePath": "allterm-config.json",
            "apiBase": api_base,
            "autoUpload": false,
            "conflictPolicy": "keep_both"
        });
        sync.save_github(&src_store, SyncProvider::GithubRepo, gh_cfg.clone())
            .unwrap();
        sync.sync_with_options(&dav, src_store.clone(), "test", None, false)
            .await
            .unwrap();
        // Create
        sync.sync_with_options(&dav, src_store.clone(), "upload", Some("repo-pw"), true)
            .await
            .unwrap();
        // Update (server asserts sha == "sha-1")
        sync.sync_with_options(&dav, src_store.clone(), "upload", Some("repo-pw"), true)
            .await
            .unwrap();

        // Download into fresh store
        let dst_store = Arc::new(Store::load(tmp.path().join("dst.json")).unwrap());
        sync.save_github(&dst_store, SyncProvider::GithubRepo, gh_cfg)
            .unwrap();
        sync.sync_with_options(&dav, dst_store.clone(), "download", Some("repo-pw"), true)
            .await
            .unwrap();
        let cfg = dst_store.read();
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(cfg.groups, vec!["GPU 集群"]);
        assert_eq!(
            decrypt(cfg.secrets.get("srv-1").unwrap()).unwrap(),
            "ssh-pass-987"
        );
        server.abort();
    }
}
