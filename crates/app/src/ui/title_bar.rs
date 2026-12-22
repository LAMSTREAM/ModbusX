//! Title bar contents: the app name and the icon-only settings trigger, which
//! opens the settings panel in a popover (`TitleBar.tsx`, `AppSettings.tsx`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{IconName, Sizable as _, TitleBar, h_flex};
use gpui_kit::{
    AppContext as _, Context, DismissEvent, Entity, Focusable as _, FontWeight, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
};

use crate::store::Store;
use crate::ui::settings::SettingsPanel;

pub struct AppTitleBar {
    settings: Entity<SettingsPanel>,
    open: bool,
    _subscriptions: Vec<Subscription>,
}

impl AppTitleBar {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.new(|cx| SettingsPanel::new(store, window, cx));
        let focus = settings.focus_handle(cx);
        let subscriptions = vec![
            cx.subscribe(&settings, |this: &mut Self, _, _: &DismissEvent, cx| {
                this.open = false;
                cx.notify();
            }),
            // Tabbing out of the panel closes it, as in the Electron build.
            cx.on_focus_out(&focus, window, {
                let focus = focus.clone();
                move |this, _, window, cx| {
                    // An inactive window also reports focus out, but keeps
                    // its focused element.
                    if !focus.contains_focused(window, cx) {
                        this.open = false;
                        cx.notify();
                    }
                }
            }),
        ];
        Self {
            settings,
            open: false,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for AppTitleBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.clone();
        let this = cx.entity().downgrade();
        let focus = settings.focus_handle(cx);
        TitleBar::new().child(
            h_flex()
                .flex_1()
                .h_full()
                .justify_between()
                .pr(px(4.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(crate::app::TITLE),
                )
                .child(
                    Popover::new("settings-popover")
                        .anchor(gpui_kit::Anchor::TopRight)
                        .open(self.open)
                        .on_open_change(move |open, _, cx| {
                            this.update(cx, |this, cx| {
                                this.open = *open;
                                cx.notify();
                            })
                            .ok();
                        })
                        .appearance(true)
                        .p_0()
                        .track_focus(&focus)
                        .trigger(
                            Button::new("settings-trigger")
                                .ghost()
                                .small()
                                .icon(IconName::Settings2)
                                .accessibility_label("Settings")
                                .tooltip("Settings"),
                        )
                        .content(move |_, _, _| settings.clone()),
                ),
        )
    }
}
