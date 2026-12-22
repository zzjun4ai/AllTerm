# AllTerm 0.3.1 更新日志

发布日期：2026-12-22

## 全面工程与体验优化（遵循 `zzjun4ai` Rust + GPUI Fast 规范）

- **标准化数据目录与生产级基建**：
  - 统一 `AppPaths::resolve("allterm")` 路径解析，支持 `ZZJUN4AI_APP_HOME`（兼容 `ALLTERM_DATA_DIR`）、便携模式（`portable.flag` / 同级 `zzjun4ai.allterm.desktop/`）与跨平台原生目录，分离易失目录（`cache/`、`logs/`、`updates/`）。
  - 新增单实例独占锁（`state/app.lock`）、崩溃报告钩子（`logs/crash-*.log`）、7 天滚动日志清理与窗口几何/最大化状态持久化（`state/window.json`）。
- **高性能与低内存调优**：
  - Tokio 后台线程池收敛为 2 线程（`worker_threads(2)`、`thread_keep_alive(15s)`），显著降低空闲内存与线程开销。
  - 优化 Cargo Release 编译配置（`opt-level = 3`、`lto = "thin"`、`codegen-units = 1`、`strip = "symbols"`、`panic = "abort"`），新增 `[profile.release-small]`。
- **WebDAV 自动上传与冲突保护**：
  - 支持连接变更后尾沿防抖自动上传（默认 3 秒防抖）与后台定时兜底同步。
  - 支持冲突解决策略（保留双方 / 本地优先 / 远端优先），冲突副本自动备份至 `sync/conflicts/`。
- **GitHub 自动检查与多维选择性更新**：
  - 支持 ETag 条件请求节省 API 配额、Stable / Beta 频道切换、跳过指定版本、`release-manifest.json` 模块勾选、下载镜像前缀（失败自动回退直连）、流式进度条与 SHA-256 强制校验，替换前自动备份旧程序至 `updates/backup/`。
- **`zzjun4ai-flat` 扁平化界面与双主题**：
  - 新增 `zzjun4ai Flat Light`（扁平浅色）与 `zzjun4ai Flat Dark`（扁平深色）主题，支持 `themes/*.json` 自定义主题加载，彻底消除视图层硬编码颜色。
  - 统一 `36px` 扁平标题栏、整行圆角侧栏选中态与 `24px` 状态栏（集成 WebDAV 同步徽章、更新可用徽章、GPU 摘要、实时 RAM 占用与版本号）。
  - 模块化拆分 `ui/titlebar.rs`、`ui/status_bar.rs`、`ui/widgets.rs`、`ui/update_dialog.rs`，并固化项目级 `AGENTS.md` 规范。

## 修复

- **修复 SSH / 终端窗口无法输入命令与按 Enter 重复打开连接的问题**：
  - 打开新连接、切换标签页或点击终端面板时自动将键盘焦点切换至目标 `TerminalPaneView` 并清除外部输入框焦点状态。
  - `TerminalPaneView::handle_key_down` 在处理终端按键（含 `Enter`、`Space`、方向键、控制键与文本输入）后调用 `cx.stop_propagation()`，彻底阻止按键冒泡触发全局快捷键或重复打开连接；同时在 `AllTermApp::handle_global_key` 中校验根焦点后才响应 `Enter` 快速连接。
- **所有文本输入框新增可见输入光标（Caret）**：
  - 在 `ui/widgets.rs` 新增统一 `input_caret()` 竖线光标组件，覆盖表单输入框（新建/编辑连接、登录密码、WebDAV、端口转发、更新镜像）、侧栏搜索框、命令面板（`Ctrl+K`）与终端输出搜索栏。
- **全局输入框支持复制、粘贴与剪切**：
  - 新增统一剪贴板处理模块（`crates/allterm-gpui/src/clipboard.rs`），支持 `Ctrl+V`、`Ctrl+Shift+V`、`Shift+Insert` 粘贴（单行输入框自动剔除 `\r` / `\n` / `\0`）、`Ctrl+C` / `Ctrl+Shift+C` 复制、`Ctrl+X` 剪切与 `Ctrl+Backspace` 清空。
  - 覆盖主界面全部输入框，以及远端文件编辑器、新建目录/重命名输入框、终端搜索框、RDP 认证输入框与 VNC 密码框；密码输入框自动禁用复制/剪切以保护凭据。

## 打包与分发

- **Windows 一键打包脚本与 NSIS 安装器**：
  - `scripts/package-windows.ps1` 与 `packaging/installer.nsi` 生成便携版 `AllTerm.exe`、`AllTerm-0.3.1-portable-windows-x64.zip`、双语 NSIS 安装包 `AllTerm-0.3.1-setup.exe`、`checksums.json` 及 `release-manifest.json`。
  - 卸载时保留用户配置目录 `%APPDATA%\zzjun4ai.allterm.desktop`。

## 验证

- `cargo clippy --no-deps -p allterm --all-targets -- -D warnings`：0 警告、0 错误。
- `cargo test -p allterm-core -p allterm`：81 / 81 通过（`allterm` 10 个 + `allterm-core` 71 个）。
- `scripts/package-windows.ps1`：Release 编译、便携包、NSIS 安装器与 SHA-256 校验文件全部生成完成。
