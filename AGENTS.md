# AGENTS.md — zzjun4ai.allterm.desktop (AllTerm) 开发规范

> 本文件遵循 `D:\zzjun4ai\docs\rust-gpui-dev-guide` 统一工程规范。所有 AI 编程助手在读写代码前必须遵守以下规则。

## 1. 核心技术栈
- **Workspace 架构**：`crates/allterm-core`（纯业务逻辑、协议、存储、WebDAV、更新器、无 GPU 依赖）+ `crates/allterm-gpui`（原生 GPUI Fast 桌面界面）+ `vendor/gpui-fast-windows`（Windows 渲染刷新补丁）。
- **UI 渲染引擎**：`gpui-fast`（跨帧持久化布局树 + 脏节点缓存）。
- **异步运行时**：`crates/allterm-gpui/src/bridge.rs` 托管的精简 **2 线程 Tokio 运行时**（`worker_threads(2)`, `thread_keep_alive(15s)`），统一通过 `bridge.spawn_tokio(...)` 派发。
- **数据存储**：`allterm_core::paths::AppPaths::resolve("allterm")`，全平台严格使用 **`zzjun4ai.allterm.desktop`** 命名空间，支持 `ZZJUN4AI_APP_HOME`、便携模式（`portable.flag`）与原子写入（`write_atomic`）。
- **WebDAV 同步**：`allterm_core::webdav` 支持端到端 AES-256-GCM 加密、ETag 冲突检测、尾沿防抖自动上传（`run_auto_upload_loop`）及冲突备份到 `sync/conflicts/`。
- **GitHub 选择性更新**：`allterm_core::updater` 支持 ETag 条件请求、Stable/Beta 频道、版本跳过、`release-manifest.json` 模块选择、镜像前缀回退与 SHA-256 校验。

## 2. GPUI 编码硬性规则
1. **现代 API**：使用 `Entity<T>`、`WeakEntity<T>`、`Context<T>`、`Window`、`App`、`cx.new`。禁止使用过时的 `View<T>`、`Model<T>`、`ViewContext<T>`。
2. **`render()` 必须是纯函数**：严禁在 `render()` 中调用 `cx.new(...)`、磁盘 I/O 或网络请求。
3. **显式刷新与节流**：修改影响 UI 的字段后调用 `cx.notify()`；值未变化时不调用。
4. **Tokio 桥接**：调用 `reqwest` / `russh` / `tokio::fs` 必须通过 `bridge.spawn_tokio(...)`，禁止在 GPUI executor 中直接调用。
5. **弱引用回写**：跨 `.await` 前使用 `cx.spawn(async move |this, cx| ...)` 并通过 `this.update(cx, ...)` 安全回写。
6. **`gpui-fast` 缓存友好**：动态列表项使用稳定业务 ID（如 `prof-{id}`、`tab-{id}`）作 `ElementId`，严禁使用循环索引 `idx`。

## 3. UI 设计规范（`zzjun4ai-flat`）
1. **零硬编码颜色**：一律通过 `crate::theme::*` 语义 Token 获取颜色，严禁在视图中硬编码 `rgb(0x...)`。支持 `zzjun4ai Flat Light`、`zzjun4ai Flat Dark` 与 `themes/*.json` 自定义主题。
2. **扁平三层表面**：`bg_surface()`（Chrome/侧栏/标题栏/状态栏）/ `bg_base()`（工作区/输入）/ `bg_elevated()`（弹窗/菜单/浮层）。禁止卡片套卡片与装饰性重阴影。
3. **空间标尺**：间距遵循 `2, 4, 8, 12, 16, 24, 32 px`；圆角遵循 `4px` / `6px` / `8px`。
4. **统一 5 区骨架**：`36px` Titlebar + `48px` 图标轨/可折叠侧栏 + 主工作区 + `24px` StatusBar（含 WebDAV 同步徽章、更新可用徽章、GPU 摘要、RAM 与版本号）。
5. **侧栏选中态**：使用整行圆角背景填充，禁止使用 Web 风格左侧竖条指示器。
6. **按钮层级**：同一操作区最多 1 个 Primary 主按钮；纯图标按钮必须带 Tooltip。

## 4. 数据目录与安全红线
1. 禁止使用 `directories::ProjectDirs::from(...)`；统一通过 `allterm_core::paths::AppPaths` 解析路径。
2. 配置文件写入必须走 `write_atomic`。
3. 严禁将 WebDAV 密码或 SSH 凭据明文写入 JSON/TOML。
4. 严禁把 `state/window.json`、`state/app.lock`、`cache/`、`logs/`、`updates/` 同步到 WebDAV。
5. 更新下载必须校验 SHA-256 并在替换前备份到 `updates/backup/`。

## 5. 提交前强制验证
```powershell
cargo check -p allterm-core -p allterm --all-targets
cargo clippy -p allterm-core -p allterm --all-targets -- -D warnings
cargo test -p allterm-core -p allterm
```
