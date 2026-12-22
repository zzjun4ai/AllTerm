use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

/// Embedded Tabler Icons outline SVGs (`https://github.com/tabler/tabler-icons`, MIT)
/// and CC0 OS brand logo SVGs (Simple Icons / shell-rs).
pub struct AllTermAssets;

macro_rules! embedded_svgs {
    (tabler: [$($t:literal,)*], os: [$($o:literal,)*]) => {
        const ALL_SVGS: &[(&str, &[u8])] = &[
            $((
                concat!("icons/tabler/", $t, ".svg"),
                include_bytes!(concat!("../assets/icons/tabler/", $t, ".svg")),
            ),)*
            $((
                concat!("icons/os/", $o, ".svg"),
                include_bytes!(concat!("../assets/icons/os/", $o, ".svg")),
            ),)*
        ];
    };
}

embedded_svgs! {
    tabler: [
        "terminal-2",
        "activity",
        "folder",
        "settings",
        "layout-sidebar",
        "layout-sidebar-right",
        "search",
        "plus",
        "layout-columns",
        "chevron-down",
        "chevron-right",
        "pencil",
        "copy",
        "trash",
        "refresh",
        "pin",
        "x",
        "shield",
        "server",
        "sun",
        "moon",
        "bolt",
        "network",
        "command",
        "cloud-upload",
        "circle-arrow-up",
        "minus",
        "square",
        "external-link",
        "plug-connected",
        "lock",
        "info-circle",
        "keyboard",
        "highlight",
        "palette",
        "file-code",
        "arrow-down",
        "arrows-sort",
        "chevrons-down",
        "chevrons-up",
        "dots",
        "cpu",
        "history",
        "layout-grid",
        "adjustments",
        "player-play",
        "player-stop",
        "rotate-clockwise",
        "target",
        "arrows-maximize",
        "arrows-minimize",
        "file-description",
        "grip-vertical",
        "copy-plus",
        "plug",
        "list-details",
        "bookmark",
        "folder-up",
        "home",
        "arrow-left",
        "arrow-right",
        "link",
        "eye",
        "eye-off",
        "download",
        "upload",
        "folder-plus",
        "file-plus",
        "slash",
        "brand-ubuntu",
        "brand-debian",
        "brand-windows",
        "brand-apple",
        "brand-docker",
        "brand-alpine-js",
        "brand-redhat",
        "brand-coreos",
        "brand-git",
    ],
    os: [
        "ubuntu",
        "debian",
        "centos",
        "rockylinux",
        "almalinux",
        "fedora",
        "redhat",
        "archlinux",
        "alpinelinux",
        "opensuse",
        "gentoo",
        "kalilinux",
        "manjaro",
        "freebsd",
        "openbsd",
        "netbsd",
        "raspberrypi",
        "apple",
        "windows",
        "linux",
        "docker",
    ]
}

impl AssetSource for AllTermAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ALL_SVGS
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ALL_SVGS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}
