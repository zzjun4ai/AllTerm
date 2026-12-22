use crate::store::{write_atomic, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub const APP_SLUG: &str = "allterm";
pub const APP_ID: &str = "zzjun4ai.allterm.desktop";

/// Cross-platform standardized directory manager following `05-storage-specification.md`.
///
/// Resolution priority:
/// 1. `ZZJUN4AI_APP_HOME` -> `<ZZJUN4AI_APP_HOME>/zzjun4ai.<app>.desktop/`
///    (Legacy `ALLTERM_DATA_DIR` -> `<ALLTERM_DATA_DIR>` directly for backward compatibility)
/// 2. Portable mode -> `<exe_dir>/zzjun4ai.<app>.desktop/` if `portable.flag` or that dir exists
/// 3. OS standard dirs -> `%APPDATA%\zzjun4ai.<app>.desktop` + `%LOCALAPPDATA%\zzjun4ai.<app>.desktop`
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub app_id: String,
    pub root_dir: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub themes_dir: PathBuf,
    pub state_dir: PathBuf,
    pub sync_dir: PathBuf,
    pub conflicts_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub updates_dir: PathBuf,
    pub is_portable: bool,
}

impl AppPaths {
    /// Resolve standard paths for `zzjun4ai.<app_slug>.desktop`.
    pub fn resolve(app_slug: &str) -> Result<Self> {
        let slug = app_slug.trim().to_ascii_lowercase();
        if slug.is_empty() || !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(format!("非法的应用短名: {app_slug}"));
        }
        let app_id = format!("zzjun4ai.{slug}.desktop");

        // 1a. Standard env override: ZZJUN4AI_APP_HOME
        if let Ok(custom_home) = std::env::var("ZZJUN4AI_APP_HOME") {
            let trimmed = custom_home.trim();
            if !trimmed.is_empty() {
                let root = PathBuf::from(trimmed).join(&app_id);
                return Self::from_unified_root(app_id, root, true);
            }
        }

        // 1b. Legacy AllTerm env override: ALLTERM_DATA_DIR
        if let Ok(legacy_dir) = std::env::var("ALLTERM_DATA_DIR") {
            let trimmed = legacy_dir.trim();
            if !trimmed.is_empty() {
                return Self::from_unified_root(app_id, PathBuf::from(trimmed), true);
            }
        }

        // 2. Portable mode detection
        if let Ok(exe_path) = std::env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                let portable_flag = exe_dir.join("portable.flag");
                let portable_root = exe_dir.join(&app_id);
                if portable_flag.exists() || portable_root.exists() {
                    return Self::from_unified_root(app_id, portable_root, true);
                }
            }
        }

        // 3. System native roots + literal directory name `zzjun4ai.<app>.desktop`
        let (config_root, data_root, local_root) = system_roots(&app_id)?;
        let paths = Self {
            app_id,
            root_dir: data_root.clone(),
            config_dir: config_root.join("config"),
            data_dir: data_root.join("data"),
            themes_dir: data_root.join("themes"),
            state_dir: data_root.join("state"),
            sync_dir: data_root.join("sync"),
            conflicts_dir: data_root.join("sync").join("conflicts"),
            cache_dir: local_root.join("cache"),
            logs_dir: local_root.join("logs"),
            updates_dir: local_root.join("updates"),
            is_portable: false,
        };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    /// Resolve using an explicit unified root directory (useful for tests & portable mode).
    pub fn from_unified_root(app_id: String, root: PathBuf, is_portable: bool) -> Result<Self> {
        let paths = Self {
            app_id,
            root_dir: root.clone(),
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            themes_dir: root.join("themes"),
            state_dir: root.join("state"),
            sync_dir: root.join("sync"),
            conflicts_dir: root.join("sync").join("conflicts"),
            cache_dir: root.join("cache"),
            logs_dir: root.join("logs"),
            updates_dir: root.join("updates"),
            is_portable,
        };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            &self.root_dir,
            &self.config_dir,
            &self.data_dir,
            &self.data_dir.join("blobs"),
            &self.themes_dir,
            &self.state_dir,
            &self.sync_dir,
            &self.conflicts_dir,
            &self.cache_dir,
            &self.logs_dir,
            &self.updates_dir.join("staging"),
            &self.updates_dir.join("backup"),
        ] {
            fs::create_dir_all(dir).map_err(|e| format!("创建目录失败 {}: {e}", dir.display()))?;
        }
        Ok(())
    }

    /// Primary connections store file. Kept at `<root_dir>/connections.json` for seamless
    /// compatibility with AllTerm 0.3.x installations.
    pub fn connections_file(&self) -> PathBuf {
        self.root_dir.join("connections.json")
    }

    pub fn updater_file(&self) -> PathBuf {
        self.config_dir.join("updater.json")
    }

    pub fn window_state_file(&self) -> PathBuf {
        self.state_dir.join("window.json")
    }

    pub fn app_lock_file(&self) -> PathBuf {
        self.state_dir.join("app.lock")
    }

    pub fn sync_manifest_file(&self) -> PathBuf {
        self.sync_dir.join("manifest.json")
    }

    pub fn updates_staging_dir(&self) -> PathBuf {
        self.updates_dir.join("staging")
    }

    pub fn updates_backup_dir(&self) -> PathBuf {
        self.updates_dir.join("backup")
    }

    /// Ensure the built-in `zzjun4ai-theme.json` is materialized into `themes/` if absent.
    pub fn ensure_default_theme(&self, default_theme_json: &[u8]) -> Result<PathBuf> {
        let target = self.themes_dir.join("zzjun4ai-theme.json");
        if !target.exists() {
            write_atomic(&target, default_theme_json)?;
        }
        Ok(target)
    }

    /// Clean up leftover `.old.*` binary backups in `updates/backup/` or next to exe.
    pub fn cleanup_stale_update_artifacts(&self) {
        if let Ok(entries) = fs::read_dir(self.updates_staging_dir()) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if name.ends_with(".part") || name.ends_with(".tmp") {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }
}

fn system_roots(app_id: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
    #[cfg(target_os = "windows")]
    {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .ok_or_else(|| "无法获取 APPDATA 用户目录".to_string())?;
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| roaming.clone());
        Ok((roaming.join(app_id), roaming.join(app_id), local.join(app_id)))
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "无法获取 HOME 用户目录".to_string())?;
        let app_support = home.join("Library").join("Application Support").join(app_id);
        let caches = home.join("Library").join("Caches").join(app_id);
        Ok((app_support.clone(), app_support, caches))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "无法获取 HOME 用户目录".to_string())?;
        let config_base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let data_base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share"));
        let cache_base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"));
        Ok((
            config_base.join(app_id),
            data_base.join(app_id),
            cache_base.join(app_id),
        ))
    }
}

/// Write a conflict copy into `sync/conflicts/<stem>.conflict-<timestamp>.<ext>`.
pub fn write_conflict_backup(conflicts_dir: &Path, stem: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    fs::create_dir_all(conflicts_dir).map_err(|e| e.to_string())?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = conflicts_dir.join(format!("{stem}.conflict-{ts}.{ext}"));
    write_atomic(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_root_creates_standard_subdirectories() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(APP_ID);
        let paths = AppPaths::from_unified_root(APP_ID.into(), root.clone(), true).unwrap();
        assert_eq!(paths.app_id, "zzjun4ai.allterm.desktop");
        assert!(paths.is_portable);
        assert!(paths.config_dir.is_dir());
        assert!(paths.data_dir.is_dir());
        assert!(paths.data_dir.join("blobs").is_dir());
        assert!(paths.themes_dir.is_dir());
        assert!(paths.state_dir.is_dir());
        assert!(paths.sync_dir.is_dir());
        assert!(paths.conflicts_dir.is_dir());
        assert!(paths.cache_dir.is_dir());
        assert!(paths.logs_dir.is_dir());
        assert!(paths.updates_staging_dir().is_dir());
        assert!(paths.updates_backup_dir().is_dir());
        assert_eq!(paths.connections_file(), root.join("connections.json"));
    }

    #[test]
    fn rejects_invalid_app_slug() {
        assert!(AppPaths::resolve("").is_err());
        assert!(AppPaths::resolve("bad/slug").is_err());
        assert!(AppPaths::resolve("bad slug").is_err());
    }

    #[test]
    fn writes_conflict_backup_and_default_theme() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_unified_root(APP_ID.into(), tmp.path().join(APP_ID), true).unwrap();
        let conflict = write_conflict_backup(&paths.conflicts_dir, "connections", "json", b"{}").unwrap();
        assert!(conflict.is_file());
        assert!(conflict.starts_with(&paths.conflicts_dir));

        let theme_path = paths.ensure_default_theme(br#"{"themes":[]}"#).unwrap();
        assert!(theme_path.is_file());
        // Should not overwrite user-edited theme
        fs::write(&theme_path, b"custom").unwrap();
        paths.ensure_default_theme(br#"{"themes":[]}"#).unwrap();
        assert_eq!(fs::read(&theme_path).unwrap(), b"custom");
    }
}
