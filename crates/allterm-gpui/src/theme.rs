use allterm_core::monitor::StatusLevel;
use allterm_core::store::Preferences;
use gpui::{rgb, Hsla};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, RwLock};

// Theme palette indices: 0 = dark, 1 = midnight, 2 = slate, 3 = flat-dark, 4 = light
static THEME_IDX: AtomicU8 = AtomicU8::new(0);
// Accent indices: 0 = mint, 1 = blue, 2 = amber, 3 = violet
static ACCENT_IDX: AtomicU8 = AtomicU8::new(0);
// Density: 0 = standard, 1 = compact
static DENSITY_IDX: AtomicU8 = AtomicU8::new(0);
// Font sizes in px
static UI_FONT_PX: AtomicU8 = AtomicU8::new(13);
static FILE_FONT_PX: AtomicU8 = AtomicU8::new(13);
static TERM_FONT_PX: AtomicU8 = AtomicU8::new(14);
// Terminal cursor style: 0 = bar, 1 = block, 2 = underline
static TERM_CURSOR_STYLE: AtomicU8 = AtomicU8::new(0);
static COPY_ON_SELECT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RIGHT_CLICK_PASTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TERM_FONT_FAMILY: LazyLock<RwLock<String>> =
    LazyLock::new(|| RwLock::new("Consolas".to_string()));

#[derive(Default, Clone)]
struct CustomPalette {
    colors: HashMap<String, u32>,
}

static EXTERNAL_THEMES: LazyLock<RwLock<HashMap<String, CustomPalette>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[derive(Deserialize)]
struct ThemeFile {
    themes: Vec<ThemeEntry>,
}

#[derive(Deserialize)]
struct ThemeEntry {
    name: String,
    mode: Option<String>,
    colors: HashMap<String, String>,
}

fn parse_hex_rgb(hex: &str) -> Option<u32> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() >= 6 {
        u32::from_str_radix(&s[..6], 16).ok()
    } else {
        None
    }
}

/// Load custom themes from `zzjun4ai.allterm.desktop/themes/*.json` (including `zzjun4ai-theme.json`).
pub fn load_external_themes(themes_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(themes_dir) else {
        return;
    };
    let mut loaded: HashMap<String, CustomPalette> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(file) = serde_json::from_slice::<ThemeFile>(&bytes) else {
            continue;
        };
        for theme in file.themes {
            let mut palette = CustomPalette::default();
            for (k, v) in theme.colors {
                if let Some(hex) = parse_hex_rgb(&v) {
                    palette.colors.insert(k, hex);
                }
            }
            let key = match theme.mode.as_deref() {
                Some("light") if theme.name.contains("zzjun4ai") => "light".to_string(),
                Some("dark") if theme.name.contains("zzjun4ai") => "flat-dark".to_string(),
                _ => theme.name.to_ascii_lowercase(),
            };
            loaded.insert(key, palette);
        }
    }
    if let Ok(mut guard) = EXTERNAL_THEMES.write() {
        *guard = loaded;
    }
}

fn custom_token(theme_key: &str, token: &str) -> Option<Hsla> {
    EXTERNAL_THEMES
        .read()
        .ok()
        .and_then(|m| m.get(theme_key)?.colors.get(token).copied())
        .map(|hex| rgb(hex).into())
}

pub fn apply_preferences(prefs: &Preferences) {
    let t = match prefs.ui_theme.as_str() {
        "midnight" => 1,
        "slate" => 2,
        "flat-dark" => 3,
        "light" => 4,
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
    UI_FONT_PX.store(prefs.ui_font_size.clamp(11, 18), Ordering::Relaxed);
    FILE_FONT_PX.store(prefs.file_font_size.clamp(11, 20), Ordering::Relaxed);
    TERM_FONT_PX.store(prefs.terminal_font_size.clamp(11, 24), Ordering::Relaxed);
    let cursor = match prefs.terminal_cursor_style.as_str() {
        "block" => 1,
        "underline" => 2,
        _ => 0,
    };
    TERM_CURSOR_STYLE.store(cursor, Ordering::Relaxed);
    COPY_ON_SELECT.store(prefs.copy_on_select, Ordering::Relaxed);
    RIGHT_CLICK_PASTE.store(prefs.right_click_paste, Ordering::Relaxed);
    if let Ok(mut fam) = TERM_FONT_FAMILY.write() {
        let next = prefs.terminal_font_family.trim();
        fam.clear();
        fam.push_str(if next.is_empty() { "Consolas" } else { next });
    }
    crate::i18n::set_language(&prefs.ui_language);
}

pub fn is_light() -> bool {
    THEME_IDX.load(Ordering::Relaxed) == 4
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

pub fn file_font_px() -> f32 {
    FILE_FONT_PX.load(Ordering::Relaxed) as f32
}

pub fn file_row_height() -> f32 {
    (file_font_px() + 14.0).max(24.0)
}

pub fn terminal_font_px() -> f32 {
    TERM_FONT_PX.load(Ordering::Relaxed) as f32
}

pub fn terminal_font_family() -> String {
    TERM_FONT_FAMILY
        .read()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "Consolas".to_string())
}

/// 0 = bar, 1 = block, 2 = underline
pub fn terminal_cursor_style() -> u8 {
    TERM_CURSOR_STYLE.load(Ordering::Relaxed)
}

pub fn copy_on_select() -> bool {
    COPY_ON_SELECT.load(Ordering::Relaxed)
}

pub fn right_click_paste() -> bool {
    RIGHT_CLICK_PASTE.load(Ordering::Relaxed)
}

#[allow(dead_code)]
pub fn row_height() -> f32 {
    if is_compact() {
        28.0
    } else {
        32.0
    }
}

pub fn pad_md() -> f32 {
    if is_compact() {
        8.0
    } else {
        12.0
    }
}

/// Layer 0 (Surface / Working Area): terminal canvas & main content area.
pub fn bg_base() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x080b0f).into(),
        2 => rgb(0x12161d).into(),
        3 => custom_token("flat-dark", "background").unwrap_or_else(|| rgb(0x0f172a).into()),
        4 => custom_token("light", "background").unwrap_or_else(|| rgb(0xffffff).into()),
        _ => rgb(0x0d1117).into(),
    }
}

/// Layer 1 (Canvas / Chrome): sidebar, icon rail, titlebar, status bar.
pub fn bg_surface() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x10141b).into(),
        2 => rgb(0x1a202a).into(),
        3 => custom_token("flat-dark", "sidebar.background").unwrap_or_else(|| rgb(0x0b1120).into()),
        4 => custom_token("light", "sidebar.background").unwrap_or_else(|| rgb(0xf8fafc).into()),
        _ => rgb(0x151b23).into(),
    }
}

/// Layer 2 (Elevated / Overlay): modals, menus, active tab, selected items.
pub fn bg_elevated() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x181f29).into(),
        2 => rgb(0x242c39).into(),
        3 => custom_token("flat-dark", "popover.background").unwrap_or_else(|| rgb(0x1e293b).into()),
        4 => custom_token("light", "secondary.background").unwrap_or_else(|| rgb(0xf1f5f9).into()),
        _ => rgb(0x1e2631).into(),
    }
}

pub fn bg_hover() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x212a37).into(),
        2 => rgb(0x2e3848).into(),
        3 => custom_token("flat-dark", "secondary.hover.background").unwrap_or_else(|| rgb(0x334155).into()),
        4 => custom_token("light", "list.hover.background").unwrap_or_else(|| rgb(0xe2e8f0).into()),
        _ => rgb(0x273140).into(),
    }
}

pub fn bg_active() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x2a3545).into(),
        2 => rgb(0x384457).into(),
        3 => custom_token("flat-dark", "list.active.background").unwrap_or_else(|| rgb(0x1e293b).into()),
        4 => custom_token("light", "list.active.background").unwrap_or_else(|| rgb(0xe8f0fe).into()),
        _ => rgb(0x303c4e).into(),
    }
}

pub fn border_subtle() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x1f2733).into(),
        2 => rgb(0x303a49).into(),
        3 => custom_token("flat-dark", "border").unwrap_or_else(|| rgb(0x1e293b).into()),
        4 => custom_token("light", "border").unwrap_or_else(|| rgb(0xe2e8f0).into()),
        _ => rgb(0x26303d).into(),
    }
}

pub fn text_primary() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        3 => custom_token("flat-dark", "foreground").unwrap_or_else(|| rgb(0xf1f5f9).into()),
        4 => custom_token("light", "foreground").unwrap_or_else(|| rgb(0x0f172a).into()),
        _ => rgb(0xe2e8f0).into(),
    }
}

pub fn text_secondary() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        3 => custom_token("flat-dark", "sidebar.foreground").unwrap_or_else(|| rgb(0xcbd5e1).into()),
        4 => custom_token("light", "sidebar.foreground").unwrap_or_else(|| rgb(0x334155).into()),
        _ => rgb(0xa8b5c4).into(),
    }
}

pub fn text_muted() -> Hsla {
    match THEME_IDX.load(Ordering::Relaxed) {
        3 => custom_token("flat-dark", "muted.foreground").unwrap_or_else(|| rgb(0x94a3b8).into()),
        4 => custom_token("light", "muted.foreground").unwrap_or_else(|| rgb(0x64748b).into()),
        _ => rgb(0x8290a0).into(),
    }
}

/// Brand accent color (configurable; defaults to restrained mint green or zzjun4ai flat blue).
pub fn accent_mint() -> Hsla {
    if is_light() {
        return match ACCENT_IDX.load(Ordering::Relaxed) {
            1 => rgb(0x2563eb).into(),
            2 => rgb(0xb45309).into(),
            3 => rgb(0x7c3aed).into(),
            _ => rgb(0x047857).into(),
        };
    }
    match ACCENT_IDX.load(Ordering::Relaxed) {
        1 => rgb(0x3b82f6).into(),
        2 => rgb(0xeab66a).into(),
        3 => rgb(0xa78bfa).into(),
        _ => rgb(0x6ee0b8).into(),
    }
}

pub fn accent_subtle() -> Hsla {
    let mut c = accent_mint();
    c.a = if is_light() { 0.12 } else { 0.14 };
    c
}

pub fn accent_blue() -> Hsla {
    if is_light() {
        rgb(0x1d4ed8).into()
    } else {
        rgb(0x60a5fa).into()
    }
}

/// Semantic close button hover & modal backdrop tokens (replaces hardcoded rgb() in views).
pub fn close_hover() -> Hsla {
    let mut c: Hsla = if is_light() {
        rgb(0xdc2626).into()
    } else {
        rgb(0xd14d52).into()
    };
    c.a = 0.9;
    c
}

pub fn close_hover_fg() -> Hsla {
    rgb(0xffffff).into()
}

pub fn modal_backdrop() -> Hsla {
    let mut c: Hsla = rgb(0x000000).into();
    c.a = if is_light() { 0.35 } else { 0.62 };
    c
}

/// Independent semantic status colors (unaffected by brand accent choice).
pub fn status_ok() -> Hsla {
    if is_light() {
        rgb(0x047857).into()
    } else {
        rgb(0x5fd3a6).into()
    }
}

pub fn status_warn() -> Hsla {
    if is_light() {
        rgb(0xb45309).into()
    } else {
        rgb(0xe4c384).into()
    }
}

pub fn status_crit() -> Hsla {
    if is_light() {
        rgb(0xdc2626).into()
    } else {
        rgb(0xf27d80).into()
    }
}

pub fn status_offline() -> Hsla {
    if is_light() {
        rgb(0x94a3b8).into()
    } else {
        rgb(0x6e7681).into()
    }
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
        assert!(!is_light());
        assert_eq!(ui_font_px(), 13.0);
        assert_eq!(terminal_font_px(), 14.0);
        assert_eq!(row_height(), 32.0);

        prefs.ui_density = "compact".into();
        prefs.ui_font_size = 15;
        prefs.terminal_font_size = 16;
        prefs.ui_theme = "light".into();
        prefs.accent_color = "blue".into();
        apply_preferences(&prefs);
        assert!(is_compact());
        assert!(is_light());
        assert_eq!(ui_font_px(), 15.0);
        assert_eq!(terminal_font_px(), 16.0);
        assert_eq!(row_height(), 28.0);

        // Restore defaults for other tests
        apply_preferences(&Preferences::default());
    }
}
