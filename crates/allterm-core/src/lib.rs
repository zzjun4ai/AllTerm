pub mod agent;
pub mod authentication;
pub mod cloud_sync;
pub mod desktop;
pub mod files;
pub mod ftp;
pub mod local_shells;
pub mod monitor;
pub mod paths;
pub mod remote;
pub mod serial;
pub mod sessions;
pub mod store;
pub mod telemetry;
pub mod telnet;
pub mod transfers;
pub mod tunnels;
pub mod updater;
pub mod vnc;
pub mod webdav;
pub mod window_state;

use std::sync::Arc;

pub struct CoreApp {
    pub paths: paths::AppPaths,
    pub vnc: vnc::Relays,
    pub store: Arc<store::Store>,
    pub sessions: Arc<sessions::Sessions>,
    pub dav: webdav::Dav,
    pub sync: cloud_sync::CloudSync,
    pub transfers: Arc<transfers::Transfers>,
    pub monitor: Arc<monitor::MonitorService>,
}

impl CoreApp {
    pub fn load_default() -> store::Result<Self> {
        let app_paths = paths::AppPaths::resolve(paths::APP_SLUG)?;
        let folder = &app_paths.root_dir;
        if std::env::var_os("ALLTERM_DATA_DIR").is_none()
            && std::env::var_os("ZZJUN4AI_APP_HOME").is_none()
            && !app_paths.is_portable
        {
            if let Some(parent) = folder.parent() {
                migrate_legacy_data(
                    folder,
                    &[parent.join("com.allterm.desktop"), parent.join("allterm")],
                )?;
            }
        }
        app_paths.cleanup_stale_update_artifacts();
        let store = Arc::new(store::Store::load(app_paths.connections_file())?);
        Ok(Self {
            paths: app_paths,
            vnc: vnc::Relays::default(),
            store,
            sessions: Arc::new(sessions::Sessions::default()),
            dav: webdav::Dav::new(),
            sync: cloud_sync::CloudSync::new(),
            transfers: Arc::new(transfers::Transfers::default()),
            monitor: Arc::new(monitor::MonitorService::default()),
        })
    }

    /// Clean up active sessions and relays on shutdown.
    pub fn shutdown(&self) {
        self.sessions.close_all();
        self.vnc.close_all();
    }
}

pub fn default_data_dir() -> std::path::PathBuf {
    paths::AppPaths::resolve(paths::APP_SLUG)
        .map(|p| p.root_dir)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
                .join(paths::APP_ID)
        })
}

fn migrate_legacy_data(target: &std::path::Path, candidates: &[std::path::PathBuf]) -> store::Result<()> {
    if target.join("connections.json").exists() { return Ok(()); }
    let source = candidates.iter().filter(|p| p.join("connections.json").is_file())
        .max_by_key(|p| std::fs::metadata(p.join("connections.json")).and_then(|m| m.modified()).ok());
    if let Some(source) = source {
        std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
        let mut files = std::fs::read_dir(source).map_err(|e| e.to_string())?
            .collect::<std::io::Result<Vec<_>>>().map_err(|e| e.to_string())?;
        // Publish the primary configuration last so interrupted copies can retry.
        files.sort_by_key(|f| f.file_name() == "connections.json");
        for file in files {
            let destination = target.join(file.file_name());
            if file.file_type().map_err(|e| e.to_string())?.is_file() && !destination.exists() {
                let temporary = target.join(format!(".migration-{}.tmp", file.file_name().to_string_lossy()));
                std::fs::copy(file.path(), &temporary).map_err(|e| format!("迁移旧配置失败：{e}"))?;
                std::fs::rename(temporary, destination).map_err(|e| format!("迁移旧配置失败：{e}"))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod data_dir_tests {
    use super::*;
    #[test]
    fn migration_preserves_old_data_and_never_overwrites_current_config() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("com.allterm.desktop");
        let new = root.path().join("zzjun4ai.allterm.desktop");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("connections.json"), b"old config").unwrap();
        std::fs::write(old.join("connections.before-webdav.json"), b"backup").unwrap();
        migrate_legacy_data(&new, &[old.clone()]).unwrap();
        assert_eq!(std::fs::read(new.join("connections.json")).unwrap(), b"old config");
        assert_eq!(std::fs::read(new.join("connections.before-webdav.json")).unwrap(), b"backup");
        assert!(old.join("connections.json").exists());
        std::fs::write(new.join("connections.json"), b"new config").unwrap();
        migrate_legacy_data(&new, &[old]).unwrap();
        assert_eq!(std::fs::read(new.join("connections.json")).unwrap(), b"new config");
    }
}

use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;

pub type ConfirmHandler = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync,
>;

static CONFIRM_HANDLER: OnceLock<ConfirmHandler> = OnceLock::new();

/// Register a custom GUI confirmation handler (e.g. unified GPUI host-key fingerprint modal).
pub fn set_confirm_handler(handler: ConfirmHandler) {
    let _ = CONFIRM_HANDLER.set(handler);
}

pub async fn confirm(title: &str, text: &str) -> bool {
    if let Some(handler) = CONFIRM_HANDLER.get() {
        return handler(title.to_string(), text.to_string()).await;
    }
    matches!(
        rfd::AsyncMessageDialog::new()
            .set_title(title)
            .set_description(text)
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            .await,
        rfd::MessageDialogResult::Ok
    )
}
