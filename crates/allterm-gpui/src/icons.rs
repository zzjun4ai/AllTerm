use allterm_core::store::{Profile, Protocol};
use gpui::{div, prelude::*, px, rgb, svg, Hsla};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsKind {
    Auto,
    Ubuntu,
    Debian,
    CentOs,
    Fedora,
    Arch,
    Alpine,
    Windows,
    MacOs,
    Docker,
    FreeBsd,
    Linux,
    Generic,
}

impl OsKind {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Auto => "",
            Self::Ubuntu => "ubuntu",
            Self::Debian => "debian",
            Self::CentOs => "centos",
            Self::Fedora => "fedora",
            Self::Arch => "arch",
            Self::Alpine => "alpine",
            Self::Windows => "windows",
            Self::MacOs => "macos",
            Self::Docker => "docker",
            Self::FreeBsd => "freebsd",
            Self::Linux => "linux",
            Self::Generic => "generic",
        }
    }

    pub fn from_key(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "ubuntu" => Self::Ubuntu,
            "debian" => Self::Debian,
            "centos" | "rocky" | "alma" | "rhel" => Self::CentOs,
            "fedora" => Self::Fedora,
            "arch" => Self::Arch,
            "alpine" => Self::Alpine,
            "windows" | "win" => Self::Windows,
            "macos" | "mac" | "darwin" => Self::MacOs,
            "docker" | "k8s" | "kube" => Self::Docker,
            "freebsd" | "bsd" => Self::FreeBsd,
            "linux" => Self::Linux,
            "generic" => Self::Generic,
            _ => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Ubuntu => "Ubuntu",
            Self::Debian => "Debian",
            Self::CentOs => "CentOS",
            Self::Fedora => "Fedora",
            Self::Arch => "Arch",
            Self::Alpine => "Alpine",
            Self::Windows => "Windows",
            Self::MacOs => "macOS",
            Self::Docker => "Docker",
            Self::FreeBsd => "FreeBSD",
            Self::Linux => "Linux",
            Self::Generic => "通用",
        }
    }

    pub fn all_selectable() -> &'static [Self] {
        &[
            Self::Auto,
            Self::Ubuntu,
            Self::Debian,
            Self::CentOs,
            Self::Fedora,
            Self::Arch,
            Self::Alpine,
            Self::Windows,
            Self::MacOs,
            Self::Docker,
            Self::FreeBsd,
            Self::Linux,
        ]
    }

    /// Real CC0 brand SVG logos for operating systems & distributions.
    pub fn asset_path(self) -> &'static str {
        match self {
            Self::Ubuntu => "icons/os/ubuntu.svg",
            Self::Debian => "icons/os/debian.svg",
            Self::CentOs => "icons/os/centos.svg",
            Self::Fedora => "icons/os/fedora.svg",
            Self::Arch => "icons/os/archlinux.svg",
            Self::Alpine => "icons/os/alpinelinux.svg",
            Self::Windows => "icons/os/windows.svg",
            Self::MacOs => "icons/os/apple.svg",
            Self::Docker => "icons/os/docker.svg",
            Self::FreeBsd => "icons/os/freebsd.svg",
            Self::Linux | Self::Auto => "icons/os/linux.svg",
            Self::Generic => "icons/tabler/server.svg",
        }
    }

    /// Parse `/etc/os-release` + `uname -s` output captured after first SSH connection.
    pub fn detect_from_os_release(raw: &str) -> Option<Self> {
        let lower = raw.to_ascii_lowercase();
        let mut id = String::new();
        let mut id_like = String::new();
        for line in lower.lines() {
            let trimmed = line.trim();
            if let Some(v) = trimmed.strip_prefix("id=") {
                id = v.trim_matches('"').trim_matches('\'').to_string();
            } else if let Some(v) = trimmed.strip_prefix("id_like=") {
                id_like = v.trim_matches('"').trim_matches('\'').to_string();
            }
        }
        let match_id = |tok: &str| match tok {
            "ubuntu" | "linuxmint" | "pop" => Some(Self::Ubuntu),
            "debian" | "raspbian" | "kali" => Some(Self::Debian),
            "centos" | "rocky" | "almalinux" | "rhel" | "ol" => Some(Self::CentOs),
            "fedora" => Some(Self::Fedora),
            "arch" | "manjaro" | "endeavouros" => Some(Self::Arch),
            "alpine" => Some(Self::Alpine),
            "freebsd" | "openbsd" | "netbsd" => Some(Self::FreeBsd),
            _ => None,
        };
        if !id.is_empty() {
            if let Some(k) = match_id(&id) {
                return Some(k);
            }
        }
        for tok in id_like.split_whitespace() {
            if let Some(k) = match_id(tok) {
                return Some(k);
            }
        }
        if lower.contains("darwin") {
            Some(Self::MacOs)
        } else if lower.contains("freebsd") || lower.contains("openbsd") || lower.contains("netbsd")
        {
            Some(Self::FreeBsd)
        } else if lower.contains("mingw") || lower.contains("msys") || lower.contains("windows") {
            Some(Self::Windows)
        } else if lower.contains("linux") {
            Some(Self::Linux)
        } else {
            None
        }
    }

    /// Detect OS icon from explicit `profile.os_icon` override, protocol, or profile keywords.
    pub fn detect(profile: &Profile) -> Self {
        let explicit = Self::from_key(&profile.os_icon);
        if explicit != Self::Auto {
            return explicit;
        }
        if profile.protocol == Protocol::Rdp {
            return Self::Windows;
        }
        let hay = format!(
            "{} {} {} {}",
            profile.name, profile.host, profile.username, profile.group
        )
        .to_ascii_lowercase();
        let rules: &[(&[&str], OsKind)] = &[
            (&["ubuntu", "ubt"], Self::Ubuntu),
            (&["debian", "deb"], Self::Debian),
            (&["centos", "rocky", "alma", "rhel", "redhat"], Self::CentOs),
            (&["fedora"], Self::Fedora),
            (&["archlinux", "arch"], Self::Arch),
            (&["alpine"], Self::Alpine),
            (&["windows", "win10", "win11", "winserver", "win-"], Self::Windows),
            (&["macos", "darwin", "macbook", "macmini", "osx"], Self::MacOs),
            (&["docker", "k8s", "kube", "podman", "container"], Self::Docker),
            (&["freebsd", "openbsd", "netbsd", "pfsense", "opnsense"], Self::FreeBsd),
            (&["linux", "kali", "suse", "nixos", "raspbian", "pi"], Self::Linux),
        ];
        for (keywords, kind) in rules {
            if keywords.iter().any(|kw| hay.contains(kw)) {
                return *kind;
            }
        }
        if profile.protocol == Protocol::Ssh {
            Self::Linux
        } else {
            Self::Generic
        }
    }
}

/// Renders a crisp flat rounded OS emblem backed by real CC0 OS SVG logos.
pub fn os_icon_badge(kind: OsKind, size_px: f32) -> impl IntoElement {
    let (bg_hex, fg_hex) = match kind {
        OsKind::Ubuntu => (0xe95420_u32, 0xfb923c_u32),
        OsKind::Debian => (0xd70a53_u32, 0xf43f5e_u32),
        OsKind::CentOs => (0x932279_u32, 0xe879f9_u32),
        OsKind::Fedora => (0x3c6eb4_u32, 0x60a5fa_u32),
        OsKind::Arch => (0x1793d1_u32, 0x38bdf8_u32),
        OsKind::Alpine => (0x0d597f_u32, 0x2dd4bf_u32),
        OsKind::Windows => (0x0078d4_u32, 0x60a5fa_u32),
        OsKind::MacOs => (0x64748b_u32, 0xe2e8f0_u32),
        OsKind::Docker => (0x2496ed_u32, 0x38bdf8_u32),
        OsKind::FreeBsd => (0xab2b28_u32, 0xf87171_u32),
        OsKind::Linux | OsKind::Auto => (0x10b981_u32, 0x6ee0b8_u32),
        OsKind::Generic => (0x64748b_u32, 0x94a3b8_u32),
    };
    let mut bg: Hsla = rgb(bg_hex).into();
    bg.a = 0.16;
    let fg: Hsla = rgb(fg_hex).into();
    let icon_sz = (size_px * 0.72).max(11.0);
    div()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(5.0))
        .bg(bg)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(svg().path(kind.asset_path()).size(px(icon_sz)).text_color(fg))
}

/// Unified Tabler Icons (`https://github.com/tabler/tabler-icons`) outline catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Icon {
    Terminal,
    Activity,
    Folder,
    Settings,
    PanelLeft,
    PanelRight,
    Search,
    Plus,
    Split,
    ChevronDown,
    ChevronRight,
    Edit,
    Copy,
    CopyPlus,
    Trash,
    Refresh,
    Pin,
    Close,
    Shield,
    Server,
    Sun,
    Moon,
    Bolt,
    Network,
    Command,
    CloudUpload,
    CircleArrowUp,
    Minus,
    Square,
    RestoreWindow,
    ExternalLink,
    PlugConnected,
    Plug,
    Lock,
    InfoCircle,
    Keyboard,
    Highlight,
    Palette,
    FileCode,
    FileText,
    ArrowDown,
    ArrowsSort,
    ChevronsDown,
    ChevronsUp,
    Dots,
    Cpu,
    History,
    LayoutGrid,
    Adjustments,
    Play,
    Stop,
    RotateClockwise,
    Target,
    Maximize,
    Minimize,
    GripVertical,
    ListDetails,
    Bookmark,
    FolderUp,
    Home,
    ArrowLeft,
    ArrowRight,
    Link,
    Eye,
    EyeOff,
    Download,
    Upload,
    FolderPlus,
    FilePlus,
    Slash,
}

impl Icon {
    pub fn asset_path(self) -> &'static str {
        match self {
            Self::Terminal => "icons/tabler/terminal-2.svg",
            Self::Activity => "icons/tabler/activity.svg",
            Self::Folder => "icons/tabler/folder.svg",
            Self::Settings => "icons/tabler/settings.svg",
            Self::PanelLeft => "icons/tabler/layout-sidebar.svg",
            Self::PanelRight => "icons/tabler/layout-sidebar-right.svg",
            Self::Search => "icons/tabler/search.svg",
            Self::Plus => "icons/tabler/plus.svg",
            Self::Split => "icons/tabler/layout-columns.svg",
            Self::ChevronDown => "icons/tabler/chevron-down.svg",
            Self::ChevronRight => "icons/tabler/chevron-right.svg",
            Self::Edit => "icons/tabler/pencil.svg",
            Self::Copy => "icons/tabler/copy.svg",
            Self::CopyPlus => "icons/tabler/copy-plus.svg",
            Self::Trash => "icons/tabler/trash.svg",
            Self::Refresh => "icons/tabler/refresh.svg",
            Self::Pin => "icons/tabler/pin.svg",
            Self::Close => "icons/tabler/x.svg",
            Self::Shield => "icons/tabler/shield.svg",
            Self::Server => "icons/tabler/server.svg",
            Self::Sun => "icons/tabler/sun.svg",
            Self::Moon => "icons/tabler/moon.svg",
            Self::Bolt => "icons/tabler/bolt.svg",
            Self::Network => "icons/tabler/network.svg",
            Self::Command => "icons/tabler/command.svg",
            Self::CloudUpload => "icons/tabler/cloud-upload.svg",
            Self::CircleArrowUp => "icons/tabler/circle-arrow-up.svg",
            Self::Minus => "icons/tabler/minus.svg",
            Self::Square => "icons/tabler/square.svg",
            Self::RestoreWindow => "icons/tabler/copy.svg",
            Self::ExternalLink => "icons/tabler/external-link.svg",
            Self::PlugConnected => "icons/tabler/plug-connected.svg",
            Self::Plug => "icons/tabler/plug.svg",
            Self::Lock => "icons/tabler/lock.svg",
            Self::InfoCircle => "icons/tabler/info-circle.svg",
            Self::Keyboard => "icons/tabler/keyboard.svg",
            Self::Highlight => "icons/tabler/highlight.svg",
            Self::Palette => "icons/tabler/palette.svg",
            Self::FileCode => "icons/tabler/file-code.svg",
            Self::FileText => "icons/tabler/file-description.svg",
            Self::ArrowDown => "icons/tabler/arrow-down.svg",
            Self::ArrowsSort => "icons/tabler/arrows-sort.svg",
            Self::ChevronsDown => "icons/tabler/chevrons-down.svg",
            Self::ChevronsUp => "icons/tabler/chevrons-up.svg",
            Self::Dots => "icons/tabler/dots.svg",
            Self::Cpu => "icons/tabler/cpu.svg",
            Self::History => "icons/tabler/history.svg",
            Self::LayoutGrid => "icons/tabler/layout-grid.svg",
            Self::Adjustments => "icons/tabler/adjustments.svg",
            Self::Play => "icons/tabler/player-play.svg",
            Self::Stop => "icons/tabler/player-stop.svg",
            Self::RotateClockwise => "icons/tabler/rotate-clockwise.svg",
            Self::Target => "icons/tabler/target.svg",
            Self::Maximize => "icons/tabler/arrows-maximize.svg",
            Self::Minimize => "icons/tabler/arrows-minimize.svg",
            Self::GripVertical => "icons/tabler/grip-vertical.svg",
            Self::ListDetails => "icons/tabler/list-details.svg",
            Self::Bookmark => "icons/tabler/bookmark.svg",
            Self::FolderUp => "icons/tabler/folder-up.svg",
            Self::Home => "icons/tabler/home.svg",
            Self::ArrowLeft => "icons/tabler/arrow-left.svg",
            Self::ArrowRight => "icons/tabler/arrow-right.svg",
            Self::Link => "icons/tabler/link.svg",
            Self::Eye => "icons/tabler/eye.svg",
            Self::EyeOff => "icons/tabler/eye-off.svg",
            Self::Download => "icons/tabler/download.svg",
            Self::Upload => "icons/tabler/upload.svg",
            Self::FolderPlus => "icons/tabler/folder-plus.svg",
            Self::FilePlus => "icons/tabler/file-plus.svg",
            Self::Slash => "icons/tabler/slash.svg",
        }
    }

    #[cfg(test)]
    pub fn all() -> &'static [Self] {
        &[
            Self::Terminal,
            Self::Activity,
            Self::Folder,
            Self::Settings,
            Self::PanelLeft,
            Self::PanelRight,
            Self::Search,
            Self::Plus,
            Self::Split,
            Self::ChevronDown,
            Self::ChevronRight,
            Self::Edit,
            Self::Copy,
            Self::CopyPlus,
            Self::Trash,
            Self::Refresh,
            Self::Pin,
            Self::Close,
            Self::Shield,
            Self::Server,
            Self::Sun,
            Self::Moon,
            Self::Bolt,
            Self::Network,
            Self::Command,
            Self::CloudUpload,
            Self::CircleArrowUp,
            Self::Minus,
            Self::Square,
            Self::RestoreWindow,
            Self::ExternalLink,
            Self::PlugConnected,
            Self::Plug,
            Self::Lock,
            Self::InfoCircle,
            Self::Keyboard,
            Self::Highlight,
            Self::Palette,
            Self::FileCode,
            Self::FileText,
            Self::ArrowDown,
            Self::ArrowsSort,
            Self::ChevronsDown,
            Self::ChevronsUp,
            Self::Dots,
            Self::Cpu,
            Self::History,
            Self::LayoutGrid,
            Self::Adjustments,
            Self::Play,
            Self::Stop,
            Self::RotateClockwise,
            Self::Target,
            Self::Maximize,
            Self::Minimize,
            Self::GripVertical,
            Self::ListDetails,
            Self::Bookmark,
            Self::FolderUp,
            Self::Home,
            Self::ArrowLeft,
            Self::ArrowRight,
            Self::Link,
            Self::Eye,
            Self::EyeOff,
            Self::Download,
            Self::Upload,
            Self::FolderPlus,
            Self::FilePlus,
            Self::Slash,
        ]
    }
}

/// Renders a crisp Tabler Icons outline SVG at the requested size and color.
pub fn icon(kind: Icon, size_px: f32, color: Hsla) -> impl IntoElement {
    svg()
        .path(kind.asset_path())
        .size(px(size_px))
        .text_color(color)
        .flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::AllTermAssets;
    use gpui::AssetSource;

    #[test]
    fn all_icons_and_os_logos_resolve_in_assets() {
        let assets = AllTermAssets;
        for kind in Icon::all() {
            let path = kind.asset_path();
            let bytes = assets
                .load(path)
                .expect("asset load ok")
                .unwrap_or_else(|| panic!("missing asset {path}"));
            let text = std::str::from_utf8(&bytes).expect("utf-8 svg");
            assert!(text.contains("<svg"), "{path} must contain <svg");
        }
        for os in OsKind::all_selectable() {
            let path = os.asset_path();
            let bytes = assets
                .load(path)
                .expect("asset load ok")
                .unwrap_or_else(|| panic!("missing OS asset {path}"));
            let text = std::str::from_utf8(&bytes).expect("utf-8 svg");
            assert!(text.contains("<svg"), "{path} must contain <svg");
        }
    }

    #[test]
    fn detects_os_from_os_release_and_uname() {
        assert_eq!(
            OsKind::detect_from_os_release("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nLinux"),
            Some(OsKind::Ubuntu)
        );
        assert_eq!(
            OsKind::detect_from_os_release("ID=rocky\nID_LIKE=\"rhel centos fedora\""),
            Some(OsKind::CentOs)
        );
        assert_eq!(
            OsKind::detect_from_os_release("ID=alpine\nVERSION_ID=3.19"),
            Some(OsKind::Alpine)
        );
        assert_eq!(OsKind::detect_from_os_release("Darwin\n"), Some(OsKind::MacOs));
        assert_eq!(OsKind::detect_from_os_release("FreeBSD\n"), Some(OsKind::FreeBsd));
        assert_eq!(OsKind::detect_from_os_release("MINGW64_NT-10.0"), Some(OsKind::Windows));
    }
}
