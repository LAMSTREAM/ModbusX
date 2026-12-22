//! ModbusX-rs: a Modbus RTU/TCP debugger built with GPUI.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod model;
mod platform;
mod store;
mod ui;

use gpui_kit::component::TitleBar;
use gpui_kit::{
    AppContext as _, Bounds, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

fn main() {
    // Must run before gpui creates any window (see platform.rs).
    platform::set_process_app_id();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            platform::set_app_identity(cx);
            gpui_kit::init(cx);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(800.)),
                    cx,
                ))),
                window_min_size: Some(size(px(900.), px(670.))),
                // TitleBar::title_bar_options() leaves the title unset, which
                // would leave the taskbar entry blank.
                titlebar: Some(TitlebarOptions {
                    title: Some(app::TITLE.into()),
                    ..TitleBar::title_bar_options()
                }),
                app_id: platform::linux_app_id(),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| app::ModbusX::new(window, cx))
            })
            .detach_and_log_err(cx);

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
