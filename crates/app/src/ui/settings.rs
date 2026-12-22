//! Content of the settings popover: theme, auto-read interval, address base.
//!
//! A port of the Electron build's `components/AppSettings.tsx`. Every valid
//! change applies and saves at once. An invalid draft changes nothing, and a
//! field without focus always shows the value in effect.
//!
//! The popover itself belongs to the title bar. The close button emits
//! [`DismissEvent`]; the panel has its own padding, so the popover needs none.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, IconName, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Window, div, px,
};

use crate::model::config::{MIN_AUTO_READ_INTERVAL, Theme};
use crate::model::debugger::Debugger;
use crate::store::Store;

/// The dropdown's rows, in the order of the Electron build.
const THEMES: [(&str, Theme); 3] = [
    ("System", Theme::System),
    ("Light", Theme::Light),
    ("Dark", Theme::Dark),
];

fn theme_row(theme: Theme) -> usize {
    THEMES.iter().position(|(_, t)| *t == theme).unwrap_or(0)
}

fn theme_named(name: &str) -> Option<Theme> {
    THEMES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)
}

/// The interval as the Electron field reads it: a number input's text through
/// `Number` and `Number.isInteger`, so "1e3" and "1000.0" count. The model
/// checks the range.
fn parse_interval(text: &str) -> Option<u64> {
    let text = text.trim();
    // Rust also reads "inf" and "nan", which a number input never yields.
    if !text
        .bytes()
        .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
    {
        return None;
    }
    let ms: f64 = text.parse().ok()?;
    (ms >= 0.0 && ms.fract() == 0.0).then_some(ms as u64)
}

/// The address base: digits only, so a sign, a fraction or an empty field is
/// not applied.
fn parse_whole(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

type ThemeList = SearchableVec<&'static str>;

pub struct SettingsPanel {
    store: Entity<Store>,
    /// Holds focus anywhere in the panel, so leaving it can be noticed.
    focus_handle: FocusHandle,
    theme: Entity<SelectState<ThemeList>>,
    interval: Entity<InputState>,
    base: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for SettingsPanel {}

impl Focusable for SettingsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsPanel {
    pub fn new(
        store: Entity<Store>,
        window: &mut Window,
        cx: &mut Context<SettingsPanel>,
    ) -> SettingsPanel {
        let config = store.read(cx).dbg.config();
        let theme = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(THEMES.map(|(name, _)| name).to_vec()),
                Some(IndexPath::new(theme_row(config.theme))),
                window,
                cx,
            )
        });
        let interval = cx.new(|cx| {
            InputState::new(window, cx).default_value(config.auto_read_interval.to_string())
        });
        let base =
            cx.new(|cx| InputState::new(window, cx).default_value(config.addr_base.to_string()));

        let subscriptions = vec![
            cx.observe_in(&store, window, |this: &mut Self, _, window, cx| {
                this.refresh(window, cx);
                cx.notify();
            }),
            cx.subscribe(
                &theme,
                |this: &mut Self, _, event: &SelectEvent<ThemeList>, cx| {
                    let SelectEvent::Confirm(name) = event;
                    if let Some(theme) = name.and_then(theme_named) {
                        this.apply(cx, |dbg| dbg.theme = theme);
                    }
                },
            ),
            cx.subscribe_in(
                &interval,
                window,
                |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(ms) = parse_interval(&input.read(cx).value()) {
                            this.apply(cx, |dbg| {
                                dbg.set_auto_read_interval(ms);
                            });
                        }
                    }
                    // Leaving the field shows the value in effect.
                    InputEvent::Blur => this.refresh(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &base,
                window,
                |this: &mut Self, input, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(base) = parse_whole(&input.read(cx).value())
                            && let Ok(base) = i64::try_from(base)
                        {
                            this.apply(cx, |dbg| dbg.set_addr_base(base));
                        }
                    }
                    InputEvent::Blur => this.refresh(window, cx),
                    _ => {}
                },
            ),
        ];

        SettingsPanel {
            store,
            focus_handle: cx.focus_handle(),
            theme,
            interval,
            base,
            _subscriptions: subscriptions,
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Debugger)) {
        self.store.update(cx, |store, cx| {
            store.act(cx, |dbg| {
                change(dbg);
                None
            });
        });
    }

    /// Replace any draft nobody is typing in with the value in effect.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.store.read(cx).dbg.config();
        for (input, value) in [
            (&self.interval, config.auto_read_interval.to_string()),
            (&self.base, config.addr_base.to_string()),
        ] {
            if !input.focus_handle(cx).is_focused(window)
                && input.read(cx).value() != value.as_str()
            {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let heading = |text: &'static str| {
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let help = move |text: String| div().text_size(px(11.)).text_color(muted).child(text);

        v_flex()
            .track_focus(&self.focus_handle)
            .w(px(384.))
            .child(
                h_flex()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Settings"),
                    )
                    .child(
                        Button::new("settings-close")
                            .ghost()
                            .small()
                            .size_7()
                            .icon(IconName::Close)
                            .accessibility_label("Close settings")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
            .child(
                v_flex()
                    .p_3()
                    .gap_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_3()
                            .child(heading("Theme"))
                            .child(
                                div()
                                    .w(px(160.))
                                    .child(Select::new(&self.theme).accessibility_label("Theme")),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .pt_3()
                            .border_t_1()
                            .border_color(border)
                            .child(heading("Requests"))
                            .child(help("Auto-read interval (ms)".into()))
                            .child(
                                Input::new(&self.interval)
                                    .font_family(mono.clone())
                                    .aria_label("Auto-read interval in milliseconds"),
                            )
                            .child(help(format!(
                                "Minimum {MIN_AUTO_READ_INTERVAL} ms. Applies immediately, \
                                 including during auto-read."
                            ))),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .pt_3()
                            .border_t_1()
                            .border_color(border)
                            .child(heading("Address base (decimal)"))
                            .child(
                                Input::new(&self.base)
                                    .font_family(mono)
                                    .aria_label("Address base, decimal"),
                            )
                            .child(help(
                                "Display address that maps to wire address 0. Use 0 for protocol \
                                 addresses, or 1 for one-based addressing."
                                    .into(),
                            )),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(border)
                    .bg(theme.muted)
                    .child(help("Changes are saved automatically.".into())),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_numbers_are_applied() {
        assert_eq!(parse_whole(" 250 "), Some(250));
        assert_eq!(parse_whole("0"), Some(0));
        for bad in [
            "",
            " ",
            "-1",
            "+1",
            "1.5",
            "1e3",
            "abc",
            "99999999999999999999",
        ] {
            assert_eq!(parse_whole(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_interval_accepts_any_spelling_of_an_integer() {
        for (text, ms) in [
            ("250", 250),
            (" 1000.0 ", 1000),
            ("1e3", 1000),
            ("1.5E3", 1500),
            ("+100", 100),
        ] {
            assert_eq!(parse_interval(text), Some(ms), "{text:?}");
        }
        for bad in [
            "", " ", "-1", "1.5", "1e-3", "e3", "abc", "inf", "nan", "0x64",
        ] {
            assert_eq!(parse_interval(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn theme_rows_round_trip() {
        for theme in [Theme::System, Theme::Light, Theme::Dark] {
            assert_eq!(theme_named(THEMES[theme_row(theme)].0), Some(theme));
        }
        assert_eq!(theme_named("Sepia"), None);
    }
}
