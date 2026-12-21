# AllTerm 0.3.0

Windows 原生连接工作台，使用 Rust + GPUI Fast。当前入口为 `crates/allterm-gpui/src/main.rs`，业务核心在 `crates/allterm-core`。

## 构建与运行

需要 Rust Windows MSVC 工具链、Visual Studio C++ Build Tools 与 Windows SDK。

```powershell
cargo build --release -p allterm
cargo run --release -p allterm
```

构建输出为 `target/release/allterm.exe`。`release/AllTerm-0.3.0.exe` 为当前版本的便携程序；旧 Tauri 安装器已移出项目，当前未提供 GPUI 安装器。

## 验证

核心的 FTP/FTPS、WebDAV 集成测试会启动 `tests/` 内的 Node 服务，因此测试需要 Node.js。SSH 测试夹具另外需要 `ssh2`：

```powershell
npm ci
# 如环境设置了 HTTP_PROXY/HTTPS_PROXY，测试本地服务前设置：
$env:NO_PROXY = '127.0.0.1,localhost'
npm test
cargo test -p gpui-fast-windows --lib --features test-support fast::frame_schedule::tests
```

Node 和 npm 仅用于测试夹具，运行桌面程序无需 Electron、React、Vite、Tauri 或 Node。

## 目录

| 路径 | 用途 |
| --- | --- |
| `crates/allterm-gpui` | 原生界面、终端和嵌入式桌面视图 |
| `crates/allterm-core` | 连接、协议、文件、资源采集与配置 |
| `vendor/gpui-fast-windows` | Windows 刷新调度补丁及测试 |
| `tests` | 独立协议测试夹具、测试证书和测试密钥 |
| `assets` | AllTerm 图标源文件 |
| `release` | 当前便携程序和文件校验信息 |
| `docs` | 当前清理与验证记录 |

配置默认位于 `%APPDATA%/zzjun4ai.allterm.desktop`，可通过 `ALLTERM_DATA_DIR` 指定独立目录。

## WebDAV 同步目录

在设置中填写已有的 WebDAV 父目录地址，例如 `https://example.com/dav/`。上传时会创建或复用其中的 `AllTerm/` 文件夹，将连接配置保存为 `AllTerm/allterm-config.json`；恢复也从该文件读取。服务器需要允许创建目录和写入文件。

旧版直接放在父目录中的 `allterm-config.json` 不会自动移动。要恢复旧配置，请先在远端创建 `AllTerm` 文件夹，将旧文件移入该文件夹，再使用恢复功能。

实际点击验收及验证边界见 [0.3.0 验收记录](docs/ACCEPTANCE_0.3.0.md)。

## 0.3.0 资源脚本

GPU 按钮支持多选，显存参数按每张卡计算；启动时分别创建后台进程，停止全部会释放这些进程。界面只列出已检测到的 GPU。显存与算力脚本只需远端 Python 标准库、NVIDIA 驱动及 nvidia-smi，无需 torch、CuPy、NumPy。GPU 以 nvidia-smi 的卡号映射到 PCI 地址，避免选错设备。

默认数据目录首次启用时，会从 `com.allterm.desktop` 或 `allterm` 中复制较新的配置与同目录文件；旧文件保留，新目录已有配置时不会覆盖。`ALLTERM_DATA_DIR` 显式指定目录时不执行自动迁移。

Logo 源图位于 `assets/logo-0.3.0.png`，Windows 图标位于 `assets/icon-0.3.0.ico`。
