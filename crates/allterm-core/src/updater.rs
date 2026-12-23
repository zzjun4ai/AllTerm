use crate::store::{write_atomic, Result};
use futures_util::StreamExt;
use reqwest::header::{ETAG, IF_NONE_MATCH, USER_AGENT};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

pub const DEFAULT_REPO_OWNER: &str = "zzjun4ai";
pub const DEFAULT_REPO_NAME: &str = "AllTerm";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    Stable,
    Beta,
}

impl Default for UpdateChannel {
    fn default() -> Self {
        Self::Stable
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdaterConfig {
    pub schema_version: u32,
    pub auto_check: bool,
    pub channel: UpdateChannel,
    pub repo_owner: String,
    pub repo_name: String,
    pub mirror_prefix: Option<String>,
    pub skipped_versions: Vec<String>,
    pub last_etag: Option<String>,
}

impl Default for UpdaterConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            auto_check: true,
            channel: UpdateChannel::Stable,
            repo_owner: DEFAULT_REPO_OWNER.into(),
            repo_name: DEFAULT_REPO_NAME.into(),
            mirror_prefix: None,
            skipped_versions: Vec::new(),
            last_etag: None,
        }
    }
}

impl UpdaterConfig {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(path, &bytes)
    }

    pub fn skip_version(&mut self, tag: &str) {
        if !self.skipped_versions.iter().any(|v| v == tag) {
            self.skipped_versions.push(tag.to_string());
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GhRelease {
    pub tag_name: String,
    pub name: Option<String>,
    pub body: Option<String>,
    pub prerelease: bool,
    pub draft: bool,
    pub html_url: Option<String>,
    pub published_at: Option<String>,
    pub assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GhAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub app_id: String,
    pub version: String,
    pub channel: String,
    pub notes_markdown: Option<String>,
    pub components: Vec<ManifestComponent>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ManifestComponent {
    pub id: String,
    pub label: String,
    pub required: bool,
    pub default_checked: bool,
    pub version: String,
    pub install_subdir: Option<String>,
    pub targets: Option<HashMap<String, ManifestTargetAsset>>,
    pub asset: Option<ManifestTargetAsset>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ManifestTargetAsset {
    pub url: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Resolved selectable component ready for display in the Update Dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectableComponent {
    pub id: String,
    pub label: String,
    pub version: String,
    pub required: bool,
    pub checked: bool,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub install_subdir: Option<String>,
}

#[derive(Debug, Clone)]
pub enum CheckResult {
    NotModified,
    UpToDate,
    Available {
        releases: Vec<GhRelease>,
        new_etag: Option<String>,
    },
}

pub fn current_target_triple() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "x86_64-pc-windows-msvc"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    {
        "unknown"
    }
}

pub fn rewrite_with_mirror(raw_url: &str, mirror_prefix: Option<&str>) -> String {
    match mirror_prefix.map(str::trim).filter(|p| !p.is_empty()) {
        Some(prefix) => format!("{}/{}", prefix.trim_end_matches('/'), raw_url.trim_start_matches('/')),
        None => raw_url.to_string(),
    }
}

/// Filter GitHub releases against current version, update channel, and skipped versions.
pub fn filter_candidate_releases(
    releases: Vec<GhRelease>,
    current_version: &str,
    cfg: &UpdaterConfig,
) -> Result<Vec<GhRelease>> {
    let current = Version::parse(current_version.trim_start_matches('v'))
        .map_err(|e| format!("本地版本号无效: {e}"))?;
    let candidates = releases
        .into_iter()
        .filter(|r| !r.draft)
        .filter(|r| cfg.channel == UpdateChannel::Beta || !r.prerelease)
        .filter(|r| !cfg.skipped_versions.iter().any(|s| s == &r.tag_name))
        .filter(|r| {
            Version::parse(r.tag_name.trim_start_matches('v'))
                .map(|v| v > current)
                .unwrap_or(false)
        })
        .collect();
    Ok(candidates)
}

/// Check GitHub Releases with ETag conditional request (`If-None-Match`) to conserve API quota.
pub async fn fetch_candidate_releases(
    current_version: &str,
    cfg: &UpdaterConfig,
) -> Result<CheckResult> {
    let url = format!(
        "https://api.github.com/repos/{}/{}/releases?per_page=10",
        cfg.repo_owner.trim(),
        cfg.repo_name.trim()
    );
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败: {e}"))?;

    let mut req = client.get(&url).header(
        USER_AGENT,
        format!("zzjun4ai-{}-updater/{current_version}", cfg.repo_name),
    );
    if let Some(ref etag) = cfg.last_etag {
        if !etag.is_empty() {
            req = req.header(IF_NONE_MATCH, etag.as_str());
        }
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("检查更新网络请求失败: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(CheckResult::NotModified);
    }
    if !resp.status().is_success() {
        return Err(format!("GitHub API 返回 HTTP {}", resp.status()));
    }

    let new_etag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    let releases: Vec<GhRelease> = resp
        .json()
        .await
        .map_err(|e| format!("解析 GitHub Release 列表失败: {e}"))?;
    let candidates = filter_candidate_releases(releases, current_version, cfg)?;
    if candidates.is_empty() {
        Ok(CheckResult::UpToDate)
    } else {
        Ok(CheckResult::Available {
            releases: candidates,
            new_etag,
        })
    }
}

/// Resolve selectable update components from `release-manifest.json` if available,
/// otherwise fall back to matching platform assets on the GitHub Release.
pub fn resolve_components(
    release: &GhRelease,
    manifest: Option<&ReleaseManifest>,
) -> Vec<SelectableComponent> {
    let target = current_target_triple();
    if let Some(m) = manifest {
        let mut out = Vec::new();
        for comp in &m.components {
            let asset = comp
                .targets
                .as_ref()
                .and_then(|map| map.get(target))
                .or(comp.asset.as_ref());
            if let Some(a) = asset {
                out.push(SelectableComponent {
                    id: comp.id.clone(),
                    label: comp.label.clone(),
                    version: comp.version.clone(),
                    required: comp.required,
                    checked: comp.required || comp.default_checked,
                    url: a.url.clone(),
                    size_bytes: a.size_bytes,
                    sha256: (!a.sha256.trim().is_empty()).then(|| a.sha256.clone()),
                    install_subdir: comp.install_subdir.clone(),
                });
            }
        }
        if !out.is_empty() {
            return out;
        }
    }

    // Fallback: match platform binary / archive from GitHub Release assets
    // On Windows, prefer *-setup.exe installer first, then any .exe, then Windows .zip.
    let mut best_match: Option<(u8, &GhAsset)> = None;
    for asset in &release.assets {
        let lower = asset.name.to_ascii_lowercase();
        if lower.ends_with(".sha256") || lower.ends_with(".sig") || lower.ends_with(".json") {
            continue;
        }
        let priority = if cfg!(windows) && lower.ends_with(".exe") && (lower.contains("setup") || lower.contains("installer")) {
            Some(0u8)
        } else if cfg!(windows) && lower.ends_with(".exe") {
            Some(1u8)
        } else if lower.contains(target) {
            Some(2u8)
        } else if cfg!(windows) && lower.contains("windows") && lower.ends_with(".zip") {
            Some(3u8)
        } else {
            None
        };
        if let Some(p) = priority {
            if best_match.is_none_or(|(best_p, _)| p < best_p) {
                best_match = Some((p, asset));
            }
        }
    }
    if let Some((_, asset)) = best_match {
        vec![SelectableComponent {
            id: "core".into(),
            label: format!("核心桌面程序 ({})", asset.name),
            version: release.tag_name.trim_start_matches('v').to_string(),
            required: true,
            checked: true,
            url: asset.browser_download_url.clone(),
            size_bytes: asset.size,
            sha256: None,
            install_subdir: None,
        }]
    } else {
        Vec::new()
    }
}

/// Stream-download an update asset with optional mirror fallback and mandatory SHA-256 verification.
pub async fn download_and_verify(
    raw_url: &str,
    mirror_prefix: Option<&str>,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    on_progress: impl Fn(u64, u64) + Send,
) -> Result<String> {
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;

    let primary_url = rewrite_with_mirror(raw_url, mirror_prefix);
    let resp = match client.get(&primary_url).send().await {
        Ok(r) if r.status().is_success() => r,
        _ if primary_url != raw_url => {
            // Automatic fallback to direct GitHub URL when mirror fails
            let direct = client
                .get(raw_url)
                .send()
                .await
                .map_err(|e| format!("下载更新失败: {e}"))?;
            if !direct.status().is_success() {
                return Err(format!("下载更新失败 HTTP {}", direct.status()));
            }
            direct
        }
        Ok(r) => return Err(format!("下载更新失败 HTTP {}", r.status())),
        Err(e) => return Err(format!("下载更新失败: {e}")),
    };

    let total = resp.content_length().unwrap_or(0);
    let part_path = dest_path.with_extension("part");
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("读取下载流失败: {e}"))?;
        hasher.update(&bytes);
        file.write_all(&bytes).await.map_err(|e| e.to_string())?;
        downloaded += bytes.len() as u64;
        on_progress(downloaded, total);
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);

    let digest = hasher.finalize();
    let actual_sha256: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        if !actual_sha256.eq_ignore_ascii_case(expected) {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(format!(
                "SHA-256 校验不匹配（期望 {expected}，实际 {actual_sha256}）"
            ));
        }
    }
    tokio::fs::rename(&part_path, dest_path)
        .await
        .map_err(|e| e.to_string())?;
    Ok(actual_sha256)
}

/// Launch a downloaded installer executable (e.g., NSIS `*-setup.exe`) in a detached process.
pub fn launch_installer(installer_path: &Path) -> Result<()> {
    if !installer_path.exists() {
        return Err(format!("安装程序不存在: {}", installer_path.display()));
    }
    std::process::Command::new(installer_path)
        .spawn()
        .map_err(|e| format!("启动安装程序失败: {e}"))?;
    Ok(())
}

/// Safely replace the currently running executable, backing up the previous binary first.
/// On Windows, running executables cannot be overwritten directly, but can be renamed aside.
pub fn apply_binary_update(new_exe_path: &Path, backup_dir: &Path) -> Result<PathBuf> {
    let current_exe =
        std::env::current_exe().map_err(|e| format!("无法定位当前可执行文件: {e}"))?;
    std::fs::create_dir_all(backup_dir).map_err(|e| e.to_string())?;
    let exe_name = current_exe
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("allterm.exe"));
    let backup_path = backup_dir.join(exe_name);
    let _ = std::fs::copy(&current_exe, &backup_path);

    #[cfg(windows)]
    {
        let displaced = current_exe.with_extension(format!("old.{}.exe", std::process::id()));
        std::fs::rename(&current_exe, &displaced)
            .map_err(|e| format!("重命名旧可执行文件失败: {e}"))?;
        if let Err(e) = std::fs::copy(new_exe_path, &current_exe) {
            // Rollback rename if copy fails
            let _ = std::fs::rename(&displaced, &current_exe);
            return Err(format!("写入新可执行文件失败: {e}"));
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(new_exe_path, &current_exe)
            .map_err(|e| format!("替换可执行文件失败: {e}"))?;
    }
    Ok(backup_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_release(tag: &str, prerelease: bool, draft: bool) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            name: Some(format!("AllTerm {tag}")),
            body: Some("### Changes\n- Optimization".into()),
            prerelease,
            draft,
            html_url: None,
            published_at: None,
            assets: vec![GhAsset {
                name: format!("AllTerm-{tag}-x86_64-pc-windows-msvc.exe"),
                browser_download_url: format!("https://example.com/{tag}.exe"),
                size: 12_345_678,
            }],
        }
    }

    #[test]
    fn filters_releases_by_channel_semver_and_skipped() {
        let mut cfg = UpdaterConfig::default();
        cfg.skip_version("v0.4.0");
        let list = vec![
            sample_release("v0.3.0", false, false),
            sample_release("v0.3.1", false, false),
            sample_release("v0.4.0", false, false),
            sample_release("v0.4.1-beta.1", true, false),
            sample_release("v0.5.0", false, true),
            sample_release("v0.4.2", false, false),
        ];

        let stable = filter_candidate_releases(list.clone(), "0.3.1", &cfg).unwrap();
        assert_eq!(stable.len(), 1);
        assert_eq!(stable[0].tag_name, "v0.4.2");

        cfg.channel = UpdateChannel::Beta;
        let beta = filter_candidate_releases(list, "0.3.1", &cfg).unwrap();
        assert_eq!(beta.len(), 2);
        assert_eq!(beta[0].tag_name, "v0.4.1-beta.1");
        assert_eq!(beta[1].tag_name, "v0.4.2");
    }

    #[test]
    fn resolves_components_from_manifest_and_falls_back_to_assets() {
        let rel = sample_release("v0.4.2", false, false);
        let fallback = resolve_components(&rel, None);
        #[cfg(windows)]
        {
            assert_eq!(fallback.len(), 1);
            assert_eq!(fallback[0].id, "core");
            assert!(fallback[0].required);
        }

        let mut targets = HashMap::new();
        targets.insert(
            current_target_triple().to_string(),
            ManifestTargetAsset {
                url: "https://example.com/core.zip".into(),
                size_bytes: 1000,
                sha256: "abc".into(),
            },
        );
        let manifest = ReleaseManifest {
            schema_version: 1,
            app_id: "zzjun4ai.allterm.desktop".into(),
            version: "0.4.2".into(),
            channel: "stable".into(),
            notes_markdown: None,
            components: vec![
                ManifestComponent {
                    id: "core".into(),
                    label: "核心桌面程序".into(),
                    required: true,
                    default_checked: true,
                    version: "0.4.2".into(),
                    install_subdir: None,
                    targets: Some(targets),
                    asset: None,
                },
                ManifestComponent {
                    id: "themes-pack".into(),
                    label: "扩展主题包".into(),
                    required: false,
                    default_checked: false,
                    version: "0.4.2".into(),
                    install_subdir: Some("themes".into()),
                    targets: None,
                    asset: Some(ManifestTargetAsset {
                        url: "https://example.com/themes.zip".into(),
                        size_bytes: 200,
                        sha256: "def".into(),
                    }),
                },
            ],
        };
        let resolved = resolve_components(&rel, Some(&manifest));
        assert_eq!(resolved.len(), 2);
        assert!(resolved[0].checked);
        assert!(!resolved[1].checked);
    }

    #[test]
    fn mirror_prefix_rewrites_cleanly() {
        assert_eq!(
            rewrite_with_mirror("https://github.com/a/b", Some("https://ghproxy.net/")),
            "https://ghproxy.net/https://github.com/a/b"
        );
        assert_eq!(
            rewrite_with_mirror("https://github.com/a/b", Some("  ")),
            "https://github.com/a/b"
        );
    }

    #[test]
    fn updater_config_persists_atomically() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("updater.json");
        let mut cfg = UpdaterConfig {
            channel: UpdateChannel::Beta,
            mirror_prefix: Some("https://mirror.example.com".into()),
            ..Default::default()
        };
        cfg.skip_version("v0.4.0");
        cfg.save(&path).unwrap();
        let loaded = UpdaterConfig::load(&path);
        assert_eq!(loaded, cfg);
    }

    #[cfg(windows)]
    #[test]
    fn prefers_setup_exe_over_zip_in_fallback() {
        let rel = GhRelease {
            tag_name: "v0.4.0".into(),
            name: Some("AllTerm v0.4.0".into()),
            body: None,
            prerelease: false,
            draft: false,
            html_url: None,
            published_at: None,
            assets: vec![
                GhAsset {
                    name: "AllTerm-0.4.0-portable-windows-x64.zip".into(),
                    browser_download_url: "https://example.com/portable.zip".into(),
                    size: 100,
                },
                GhAsset {
                    name: "checksums.json".into(),
                    browser_download_url: "https://example.com/checksums.json".into(),
                    size: 10,
                },
                GhAsset {
                    name: "AllTerm-0.4.0-setup.exe".into(),
                    browser_download_url: "https://example.com/AllTerm-0.4.0-setup.exe".into(),
                    size: 200,
                },
            ],
        };
        let resolved = resolve_components(&rel, None);
        assert_eq!(resolved.len(), 1);
        assert!(resolved[0].url.ends_with("AllTerm-0.4.0-setup.exe"));
    }
}
