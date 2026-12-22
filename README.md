<p align="center">
  <img src="assets/logo-0.3.0.png" width="96" alt="AllTerm">
</p>

<h1 align="center">AllTerm</h1>

<p align="center">
  高性能原生 Windows 连接工作台，基于 Rust 与 GPUI Fast GPU 渲染：多协议主机管理、终端、双栏 SFTP/FTP 文件传输、GPU 资源监控与 WebDAV 端到端加密同步，集于一窗。
</p>

<p align="center">
  <a href="https://github.com/zzjun4ai/AllTerm/releases"><img src="https://img.shields.io/github/v/release/zzjun4ai/AllTerm?include_prereleases&label=release" alt="Release"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20x64-lightgrey" alt="Platform: Windows x64">
  <img src="https://img.shields.io/badge/rust-MSVC-orange" alt="Rust MSVC">
  <img src="https://img.shields.io/badge/UI-GPUI%20Fast-2dd4bf" alt="UI: GPUI Fast">
</p>

## 关于 AllTerm

AllTerm 是一款零 Electron、零 WebView 的原生 Windows 桌面连接工作台，使用 Rust 编写并基于 `gpui-fast`（跨帧持久化布局树 + 脏节点缓存）进行 GPU 加速渲染。后端异步 I/O 统一托管在精简的 2 线程 Tokio 运行时中，所有本地配置遵循 `zzjun4ai.allterm.desktop` 命名空间，支持便携模式与原子写入。

## 核心特性

**连接管理（Hosts）**

- 支持 SSH、SFTP、FTP / FTPS（显式与隐式）、Telnet、串口（Serial）、RDP、VNC，以及自动检测的本地 Shell（PowerShell / CMD / Git Bash / WSL）。
- 分组折叠/展开、排序、拖拽排序与跨组移动、搜索过滤与快速打开（`Ctrl+Shift+P`）。
- 首次连接 SSH 自动读取 `/etc/os-release` 并匹配操作系统图标；未连接主机也保留清晰边框卡片，状态点实时绑定连接状态。
- 支持多层 SSH 跳板机链与统一风格的指纹确认弹窗。
- 选中主机后支持 `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Delete` 快捷管理。

**终端（Terminal）**

- 基于 `alacritty_terminal` 的 GPU 渲染标签页与分屏视图，支持全屏 TUI 程序（`vim`、`htop` 等）。
- 原生中文输入法支持（`EntityInputHandler`）。
- 自动识别并高亮可点击的 HTTP(S) 与 OSC-8 链接；标签栏实时显示 SSH 往返延迟（绿/黄/红）。
- 右键上下文菜单（复制、复制主机地址、粘贴、全选、查找、清屏、打开文件传输、重新连接、断开连接）。
- 右侧历史滚动条与「返回底部」悬浮按钮；可开关终端关键字高亮。

**右侧活动栏工具（仅终端页可用）**

- 按日常高频顺序排列：**文件**、**监控**、**历史命令**、**快捷命令**、**进程**、**端口**、**Tmux**、**服务**、**转发**。
- 在右侧文件面板中右键文件或目录可选择「复制路径到终端」，自动发送**绝对路径**（含空格自动引号转义）至当前活跃终端。

**双栏文件传输（SFTP / FTP）**

- 完全对等的本地与远端双栏布局：本地盘符悬浮下拉、本地书签与按主机隔离的远端书签（均随 WebDAV 同步）、`..` 返回上级、可见滚动条。
- 借鉴 Windows 11 的右键顶部图标快捷栏（上传/下载、复制、剪切、重命名），支持 `Ctrl+C` / `Ctrl+X` / `Ctrl+V` / `Delete` / `F2`、行内就地重命名、删除确认弹窗（展示名称/类型/路径/大小）。
- 空白处右键可针对当前目录新建文件夹/文件、刷新、收藏、粘贴、复制路径或在系统资源管理器中打开。
- 文件属性弹窗支持查看修改时间与大小，远端文件支持所有者/组与 3×3 `chmod` 权限矩阵 + 八进制双向联动。
- 支持本地 ↔ 远端双向拖拽传输及从 Windows 资源管理器拖入远端面板上传。
- FileZilla 风格底部传输队列（列队的文件 / 传输失败 / 成功的传输），可鼠标上下拖拽调整高度，右键支持悬停二级子菜单切换同名文件冲突策略（`覆盖` / `跳过` / `询问`）；明确区分「立即下载/上传」与「添加到队列」。

**服务器监控与 GPU 占用脚本**

- 免安装 Agent，基于现有 SSH 会话实时采集 GPU/显存、CPU、内存、磁盘、网络、进程与 systemd 服务。
- GPU 占用脚本支持多卡选择，按显存占用着色提示（`<50%` 绿色、`50%–80%` 黄色、`≥80%` 红色），并提供推荐空闲卡提示与一键「选推荐卡」。

**外观、WebDAV 同步与自动更新**

- 整体式全宽可滚动设置页（`Ctrl+Shift+S`），支持主题/配色/密度/语言切换、界面字号与**文件目录字号**独立调节。
- WebDAV 端到端 AES-256-GCM 加密同步：支持同步连接配置、可选加密密码、本地书签与远端主机书签，带 ETag 冲突检测与备份。
- 内置 GitHub 选择性更新器，支持 Stable/Beta 频道、版本跳过、镜像前缀与 SHA-256 校验。

## 快捷键

| 快捷键 | 功能 |
| --- | --- |
| `Ctrl+Shift+1` / `2` / `3` | 切换 终端 / 监控 / 文件 |
| `Ctrl+Shift+P` | 快速打开（搜索连接与命令） |
| `Ctrl+Shift+B` | 折叠 / 展开左侧连接栏 |
| `Ctrl+Shift+S`（或 `Alt+S` / `Ctrl+,`） | 打开 / 返回工作台设置 |
| `Ctrl+Shift+L` | 切换浅色 / 深色主题 |
| `Ctrl+Shift+T` | 新建默认本地终端标签 |
| `Ctrl+W` / 双击标签 | 关闭当前窗格 / 标签 |
| `Ctrl+Shift+C` / `V` / `A` / `F` / `K` | 终端 复制 / 粘贴 / 全选 / 查找 / 清屏 |
| `Ctrl+C` / `X` / `V` / `Delete` / `F2` | 文件与选中主机 复制 / 剪切 / 粘贴 / 删除 / 原地重命名 |

## 构建与验证

需要 Rust Windows MSVC 工具链、Visual Studio C++ Build Tools 与 Windows SDK（NSIS 用于打包安装器）。

```powershell
cargo check -p allterm-core -p allterm --all-targets
cargo clippy --no-deps -p allterm --all-targets -- -D warnings
cargo test -p allterm-core -p allterm
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

打包产物位于 `release/`：`AllTerm.exe`、`AllTerm-0.3.2-portable-windows-x64.zip`、`AllTerm-0.3.2-setup.exe` 与 `checksums.json`。

## 目录结构

| 路径 | 用途 |
| --- | --- |
| `crates/allterm-gpui` | 原生 GPUI Fast 桌面界面、终端、双栏文件与监控视图 |
| `crates/allterm-core` | 连接协议、文件传输、资源采集、WebDAV 与更新器核心 |
| `vendor/gpui-fast-windows` | Windows 刷新调度补丁与测试 |
| `assets` | AllTerm 应用图标与 Logo 源文件 |
| `scripts` | Windows 打包与 NSIS 安装器脚本 |
| `docs` | 发布说明与验收记录 |

配置默认位于 `%APPDATA%\zzjun4ai.allterm.desktop`，可通过 `ZZJUN4AI_APP_HOME` 指定独立目录。
