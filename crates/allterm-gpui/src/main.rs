#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assets;
mod bridge;
mod clipboard;
mod files_view;
mod i18n;
mod icons;
mod monitor_view;
mod rdp;
mod terminal;
mod terminal_links;
mod theme;
mod tooltip;
mod ui;
mod vnc;
mod winscp_view;

use allterm_core::window_state::WindowState;
use app::AllTermApp;
use bridge::AppBridge;
use gpui::{point, px, size, App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

fn main() {
    let bridge = match AppBridge::init() {
        Ok(b) => b,
        Err(err) => {
            eprintln!("AllTerm 启动中止：{err}");
            return;
        }
    };
    let bridge_close = bridge.clone();

    // Load custom theme file if present in themes/
    theme::load_external_themes(&bridge.core.paths.themes_dir);

    let saved_window = WindowState::load(&bridge.core.paths.window_state_file());

    gpui_platform::application()
        .with_assets(assets::AllTermAssets)
        .run(move |cx: &mut App| {
        let win_size = size(px(saved_window.width), px(saved_window.height));
        let bounds = match (saved_window.x, saved_window.y) {
            (Some(x), Some(y)) => Bounds::new(point(px(x), px(y)), win_size),
            _ => Bounds::centered(None, win_size, cx),
        };
        let window_bounds = if saved_window.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        };
        let bridge_win = bridge.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(window_bounds),
                titlebar: Some(TitlebarOptions {
                    title: Some("AllTerm".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                ..Default::default()
            },
            move |window, cx| {
                window.activate_window();
                let view = cx.new(|cx| AllTermApp::new(bridge_win, cx));
                let fh = view.read(cx).focus_handle.clone();
                window.focus(&fh, cx);
                view
            },
        )
        .detach();
    });

    bridge_close.core.shutdown();
}
