use allterm_core::telemetry::{init_logging, install_panic_hook, log_line, SingleInstanceGuard};
use allterm_core::CoreApp;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;

pub struct AppBridge {
    pub core: Arc<CoreApp>,
    pub rt: Arc<Runtime>,
    _instance_lock: Option<SingleInstanceGuard>,
}

impl AppBridge {
    pub fn init() -> Result<Arc<Self>, String> {
        let core = CoreApp::load_default()?;
        install_panic_hook(core.paths.logs_dir.clone());
        init_logging(&core.paths.logs_dir, 7);

        let instance_lock = SingleInstanceGuard::try_acquire(&core.paths.app_lock_file())?;
        if instance_lock.is_none() {
            log_line("WARN", "Another AllTerm instance is already running");
            return Err("AllTerm 已在运行中，请切换至现有窗口".into());
        }

        // Materialize default zzjun4ai-theme.json into themes/ if not present
        let _ = core
            .paths
            .ensure_default_theme(include_bytes!("../../../assets/themes/zzjun4ai-theme.json"));

        // Per 03 & 04 dev-guide: limit Tokio worker threads to 2 for low idle memory
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("zzjun4ai-io")
            .thread_keep_alive(Duration::from_secs(15))
            .enable_all()
            .build()
            .map_err(|e| format!("初始化 Tokio 运行时失败：{e}"))?;

        log_line(
            "INFO",
            &format!(
                "Core initialized: root={} portable={}",
                core.paths.root_dir.display(),
                core.paths.is_portable
            ),
        );

        Ok(Arc::new(Self {
            core: Arc::new(core),
            rt: Arc::new(rt),
            _instance_lock: instance_lock,
        }))
    }

    /// Spawn a Tokio-dependent async future onto the 2-thread background runtime.
    pub fn spawn_tokio<F, T>(&self, future: F) -> tokio::task::JoinHandle<T>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        self.rt.spawn(future)
    }
}
