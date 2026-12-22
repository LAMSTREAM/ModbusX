//! GPUI views, and the layout metrics they share (DESIGN.md: 36 px controls,
//! 8 px margins and gaps, a 28 px status strip).

pub mod connection_row;
pub mod grid;
pub mod log_pane;
pub mod request_row;
pub mod settings;
pub mod status_bar;
pub mod title_bar;

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, v_flex};
use gpui_kit::{
    App, Div, ElementId, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

/// Page margin, panel spacing and the gap between controls.
pub const GAP: f32 = 8.;
/// Height of every input, select and button in the two rows.
pub const CONTROL_H: f32 = 36.;
/// Font size inside controls.
pub const CONTROL_TEXT: f32 = 13.;
/// The reserved status strip.
pub const STATUS_H: f32 = 28.;

/// The Electron build's palette (`main.css`) for the solid action buttons:
/// action blue, destructive red, success green.
pub fn action_color(cx: &App) -> Hsla {
    if cx.theme().is_dark() {
        gpui_kit::rgb(0x3b82f6).into()
    } else {
        gpui_kit::rgb(0x2563eb).into()
    }
}
pub fn destructive_color() -> Hsla {
    gpui_kit::rgb(0xef4444).into()
}
pub fn success_color() -> Hsla {
    gpui_kit::rgb(0x10b981).into()
}

/// A filled button in `color` with white text. Kit's coloured variants are
/// tinted; the TS buttons are solid.
pub fn solid(button: Button, color: Hsla, disabled: bool, cx: &App) -> Button {
    let fg = gpui_kit::white();
    button
        .custom(
            ButtonCustomVariant::new(cx)
                .color(color)
                .foreground(fg)
                .hover(color.opacity(0.9))
                .active(color.opacity(0.8)),
        )
        .bg(color)
        .text_color(fg)
        .when(disabled, |b| b.opacity(0.5))
}

/// A bordered, rounded panel on the card colour.
pub fn card(cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .overflow_hidden()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
}

/// A field label above its control.
pub fn field_label(text: impl Into<gpui_kit::SharedString>) -> impl IntoElement {
    div()
        .h(px(16.))
        .mb(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(px(16.))
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .child(text.into())
}

/// A label with its control below it.
pub fn field(label: impl Into<gpui_kit::SharedString>, control: impl IntoElement) -> Div {
    v_flex().min_w_0().child(field_label(label)).child(control)
}

/// What the TS `fieldNumber` reads from a numeric field: whole numbers only,
/// `None` for empty or other text.
pub fn field_number(text: &str) -> Option<i64> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(n) = s.parse::<i64>() {
        return Some(n);
    }
    s.parse::<f64>()
        .ok()
        .filter(|f| f.is_finite() && f.fract() == 0.0 && f.abs() < 9.007_199_254_740_992e15)
        .map(|f| f as i64)
}

/// `fieldText`: `None` shows as an empty field.
pub fn field_text(n: Option<i64>) -> String {
    n.map(|n| n.to_string()).unwrap_or_default()
}

/// Up or down by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Up,
    Down,
}

/// Steps a numeric field by one within its bounds; text that is not a
/// number starts from `min` (`StepperInput.tsx:30`).
pub fn step(text: &str, dir: Step, min: i64, max: i64, radix: u32) -> String {
    let s = text.trim();
    let parsed = if radix == 16 {
        let body = s
            .strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s);
        i64::from_str_radix(body, 16).ok()
    } else {
        field_number(s)
    };
    let next = match (parsed, dir) {
        (Some(v), Step::Up) => v.saturating_add(1),
        (Some(v), Step::Down) => v.saturating_sub(1),
        (None, _) => min,
    };
    let next = next.clamp(min, max);
    if radix == 16 {
        format!("{next:X}")
    } else {
        next.to_string()
    }
}

fn apply_step(
    input: &Entity<InputState>,
    dir: Step,
    bounds: (i64, i64, u32),
    window: &mut Window,
    cx: &mut App,
) {
    let (min, max, radix) = bounds;
    let next = step(&input.read(cx).value(), dir, min, max, radix);
    input.update(cx, |state, cx| state.set_value(next, window, cx));
}

/// `StepperInput`: a left-aligned monospace field that ArrowUp/ArrowDown and
/// thin chevrons (shown on hover) step by one within `min..=max`.
pub struct Stepper {
    pub id: &'static str,
    pub label: &'static str,
    pub min: i64,
    pub max: i64,
    pub radix: u32,
    pub disabled: bool,
    pub invalid: bool,
    /// Joined to a button on its right: square right corners.
    pub joined: bool,
}

impl Stepper {
    pub fn render(self, input: &Entity<InputState>, cx: &App) -> gpui_kit::Stateful<Div> {
        let theme = cx.theme();
        let bounds = (self.min, self.max, self.radix);
        let disabled = self.disabled;
        let group: SharedString = format!("stepper-{}", self.id).into();
        let chevron = |dir: Step| {
            let input = input.clone();
            div()
                .id(ElementId::Name(
                    format!(
                        "{}-{}",
                        self.id,
                        if dir == Step::Up { "up" } else { "down" }
                    )
                    .into(),
                ))
                .flex_1()
                .w(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .text_color(theme.muted_foreground)
                .hover(|s| s.bg(theme.accent))
                .child(
                    Icon::new(if dir == Step::Up {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .size(px(10.)),
                )
                // Keep focus where it is.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |_, window, cx| {
                    if !disabled {
                        apply_step(&input, dir, bounds, window, cx);
                    }
                })
        };
        let keys = input.clone();
        let label = self.label;
        div()
            .id(ElementId::Name(self.id.into()))
            .group(group.clone())
            .min_w_0()
            .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                let k = &event.keystroke;
                if disabled || k.modifiers.modified() {
                    return;
                }
                let dir = match k.key.as_str() {
                    "up" => Step::Up,
                    "down" => Step::Down,
                    _ => return,
                };
                apply_step(&keys, dir, bounds, window, cx);
                cx.stop_propagation();
            })
            .child(
                Input::new(input)
                    .min_h(px(CONTROL_H))
                    .font_family(theme.mono_font_family.clone())
                    .aria_label(label)
                    .disabled(disabled)
                    .when(self.invalid, |i| i.border_color(theme.danger))
                    .when(self.joined, |i| i.rounded_r_none())
                    .when(!disabled, |i| {
                        i.suffix(
                            v_flex()
                                .h(px(CONTROL_H - 10.))
                                .mr(px(-6.))
                                .opacity(0.)
                                .group_hover(group, |s| s.opacity(1.))
                                .child(chevron(Step::Up))
                                .child(chevron(Step::Down)),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_numbers() {
        assert_eq!(field_number(" 12 "), Some(12));
        assert_eq!(field_number("1e3"), Some(1000));
        assert_eq!(field_number("1.0"), Some(1));
        assert_eq!(field_number("1.5"), None);
        assert_eq!(field_number(""), None);
        assert_eq!(field_number("abc"), None);
        assert_eq!(field_number("-1"), Some(-1));
        assert_eq!(field_text(None), "");
        assert_eq!(field_text(Some(7)), "7");
    }

    #[test]
    fn stepping() {
        assert_eq!(step("5", Step::Up, 0, 255, 10), "6");
        assert_eq!(step("255", Step::Up, 0, 255, 10), "255");
        assert_eq!(step("0", Step::Down, 0, 255, 10), "0");
        assert_eq!(step("", Step::Up, 1, 9, 10), "1");
        assert_eq!(step("FF", Step::Up, 0, 0xFFFF, 16), "100");
        assert_eq!(step("0x10", Step::Down, 0, 0xFFFF, 16), "F");
        assert_eq!(step("x", Step::Down, 3, 9, 16), "3");
    }
}
