use allterm_core::monitor::StatusLevel;
use allterm_core::store::Preferences;
use gpui::{rgb, Hsla};
use std::sync::atomic::{AtomicU8, Ordering};

// Theme palette indices: 0 = dark, 1 = midnight, 2 = slate
static THEME_IDX: AtomicU8 = AtomicU8::new(0);
// Accent indices: 0 = mint, 1 = blue, 2 = amber, 3 = violet
static ACCENT_IDX: AtomicU8 = AtomicU8::new(0);
// Density: 0 = standard, 1 = compact
static DENSITY_IDX: AtomicU8 = AtomicU8::new(0);
// Font sizes in px
static UI_FONT_PX: AtomicU8 = AtomicU8::new(13);
static TERM_FONT_PX: AtomicU8 = AtomicU8::new(14);

pub fn apply_preferences(prefs: &Preferences) {
    let t = match prefs.ui_theme.as_str() {
        "midnight" => 1,
        "slate" => 2,
        _ => 0,
    };
    let a = match prefs.accent_color.as_str() {
        "blue" => 1,
        "amber" => 2,
        "violet" => 3,
        _ => 0,
    };
    let d = if prefs.ui_density == "compact" { 1 } else { 0 };
    THEME_IDX.store(t, Ordering::Relaxed);
    ACCENT_IDX.store(a, Ordering::Relaxed);
    DENSITY_IDX.store(d, Ordering::Relaxed);
    UI_FONT_PX.store(prefs.ui_font_size.clamp(12, 16), Ordering::Relaxed);
    TERM_FONT_PX.store(prefs.terminal_font_size.clamp(11, 24), Ordering::Relaxed);
    crate::i18n::set_language(&prefs.ui_language);
}

pub fn is_compact() -> bool {
    DENSITY_IDX.load(Ordering::Relaxed) == 1
}

pub fn ui_font_px() -> f32 {
    UI_FONT_PX.load(Ordering::Relaxed) as f32
}

pub fn ui_font_sm_px() -> f32 {
    (ui_font_px() - 1.0).max(12.0)
}

pub fn ui_font_title_px() -> f32 {
    ui_font_px() + 3.0
}

pub fn terminal_font_px() -> f32 {
    TERM_FONT_PX.load(Ordering::Relaxed) as f32
}

pub fn row_height() -> f32 {
    if is_compact() {
        28.0
    } else {
        34.0
    }
}

pub fn pad_md() -> f32 {
    if is_compact() {
        8.0
    } else {
        12.0
    }
}

/// Layer 0 (deepest): terminal canvas & main content area.
pub fn bg_base() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x080b0f).into(),
        2 => rgb(0x12161d).into(),
        _ => rgb(0x0d1117).into(),
    }
}

/// Layer 1 (middle): connection sidebar, icon rail, tabbar, auxiliary panel.
pub fn bg_surface() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x10141b).into(),
        2 => rgb(0x1a202a).into(),
        _ => rgb(0x151b23).into(),
    }
}

/// Layer 2 (elevated): modals, menus, active tab, selected items, floating bars.
pub fn bg_elevated() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x181f29).into(),
        2 => rgb(0x242c39).into(),
        _ => rgb(0x1e2631).into(),
    }
}

pub fn bg_hover() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x212a37).into(),
        2 => rgb(0x2e3848).into(),
        _ => rgb(0x273140).into(),
    }
}

pub fn bg_active() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x2a3545).into(),
        2 => rgb(0x384457).into(),
        _ => rgb(0x303c4e).into(),
    }
}

pub fn border_subtle() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x1f2733).into(),
        2 => rgb(0x303a49).into(),
        _ => rgb(0x26303d).into(),
    }
}

pub fn text_primary() -> Hsla {
    rgb(0xe2e8f0).into()
}

pub fn text_secondary() -> Hsla {
    rgb(0xa8b5c4).into()
}

pub fn text_muted() -> Hsla {
    rgb(0x8290a0).into()
}

/// Brand accent color (configurable; defaults to restrained mint green).
pub fn accent_mint() -> Hsla {
    match ACCENT_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x6cb4f5).into(),
        2 => rgb(0xeab66a).into(),
        3 => rgb(0xa78bfa).into(),
        _ => rgb(0x6ee0b8).into(),
    }
}

pub fn accent_subtle() -> Hsla {
    let mut c = accent_mint();
    c.a = 0.14;
    c
}

pub fn accent_blue() -> Hsla {
    rgb(0x8db6ee).into()
}

/// Independent semantic status colors (unaffected by brand accent choice).
pub fn status_ok() -> Hsla {
    rgb(0x5fd3a6).into()
}

pub fn status_warn() -> Hsla {
    rgb(0xe4c384).into()
}

pub fn status_crit() -> Hsla {
    rgb(0xf27d80).into()
}

pub fn status_offline() -> Hsla {
    rgb(0x6e7681).into()
}

pub fn status_color(level: StatusLevel) -> Hsla {
    match level {
        StatusLevel::Normal => status_ok(),
        StatusLevel::Warning => status_warn(),
        StatusLevel::Critical => status_crit(),
        StatusLevel::Offline => status_offline(),
    }
}

pub fn status_icon(level: StatusLevel) -> &'static str {
    match level {
        StatusLevel::Normal => "●",
        StatusLevel::Warning => "▲",
        StatusLevel::Critical => "■",
        StatusLevel::Offline => "○",
    }
}

pub fn protocol_badge_color(proto: allterm_core::store::Protocol) -> Hsla {
    use allterm_core::store::Protocol;
    match proto {
        Protocol::Ssh => status_ok(),
        Protocol::Ftp | Protocol::Ftps | Protocol::FtpsImplicit => accent_blue(),
        Protocol::Rdp | Protocol::Vnc => status_warn(),
        Protocol::Telnet | Protocol::Serial => text_muted(),
    }
}

pub fn format_bytes(bytes: f64) -> String {
    if bytes < 1024.0 {
        return format!("{bytes:.0} B");
    }
    let units = ["KiB", "MiB", "GiB", "TiB"];
    let mut val = bytes / 1024.0;
    for unit in units {
        if val < 1024.0 || unit == "TiB" {
            return format!("{val:.1} {unit}");
        }
        val /= 1024.0;
    }
    format!("{val:.1} TiB")
}

pub fn format_rate(bytes_per_sec: f64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec))
}

pub fn format_uptime(secs: f64) -> String {
    let s = secs as u64;
    let days = s / 86400;
    let hours = (s % 86400) / 3600;
    let mins = (s % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes_rates_and_uptime() {
        assert_eq!(format_bytes(512.0), "512 B");
        assert_eq!(format_bytes(2048.0), "2.0 KiB");
        assert_eq!(format_rate(1024.0 * 1024.0), "1.0 MiB/s");
        assert_eq!(format_uptime(125.0), "2m");
        assert_eq!(format_uptime(3720.0), "1h 2m");
        assert_eq!(format_uptime(90061.0), "1d 1h");
        assert_eq!(status_icon(StatusLevel::Normal), "●");
        assert_eq!(status_icon(StatusLevel::Warning), "▲");
        assert_eq!(status_icon(StatusLevel::Critical), "■");
        assert_eq!(status_icon(StatusLevel::Offline), "○");
    }

    #[test]
    fn applies_ui_preferences_to_theme_metrics() {
        let mut prefs = Preferences::default();
        apply_preferences(&prefs);
        assert!(!is_compact());
        assert_eq!(ui_font_px(), 13.0);
        assert_eq!(terminal_font_px(), 14.0);
        assert_eq!(row_height(), 34.0);

        prefs.ui_density = "compact".into();
        prefs.ui_font_size = 15;
        prefs.terminal_font_size = 16;
        prefs.ui_theme = "midnight".into();
        prefs.accent_color = "blue".into();
        apply_preferences(&prefs);
        assert!(is_compact());
        assert_eq!(ui_font_px(), 15.0);
        assert_eq!(terminal_font_px(), 16.0);
        assert_eq!(row_height(), 28.0);

        // Restore defaults for other tests
        apply_preferences(&Preferences::default());
    }
}
