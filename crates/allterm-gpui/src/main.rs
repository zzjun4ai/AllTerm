#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bridge;
mod files_view;
mod i18n;
mod icons;
mod monitor_view;
mod rdp;
mod terminal;
mod theme;
mod tooltip;
mod vnc;

use app::AllTermApp;
use bridge::AppBridge;
use gpui::{px, App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

fn main() {
    let bridge = AppBridge::init().expect("初始化 AllTerm 核心失败");
    let bridge_close = bridge.clone();

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, gpui::size(px(1360.0), px(860.0)), cx);
        let bridge_win = bridge.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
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
