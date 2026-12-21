//! Root view of the main window.

use gpui_kit::component::{ActiveTheme as _, TitleBar, v_flex};
use gpui_kit::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div};

/// Window and taskbar title.
pub const TITLE: &str = "ModbusX-rs";

pub struct ModbusX;

impl ModbusX {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self
    }
}

impl Render for ModbusX {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(TitleBar::new().child(div().text_sm().child(TITLE)))
    }
}
