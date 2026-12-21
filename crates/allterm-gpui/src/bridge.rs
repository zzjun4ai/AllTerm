use allterm_core::CoreApp;
use std::sync::Arc;
use tokio::runtime::Runtime;

pub struct AppBridge {
    pub core: Arc<CoreApp>,
    pub rt: Arc<Runtime>,
}

impl AppBridge {
    pub fn init() -> Result<Arc<Self>, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("allterm-tokio")
            .build()
            .map_err(|e| format!("初始化 Tokio 运行时失败：{e}"))?;
        let core = CoreApp::load_default()?;
        Ok(Arc::new(Self {
            core: Arc::new(core),
            rt: Arc::new(rt),
        }))
    }
}
