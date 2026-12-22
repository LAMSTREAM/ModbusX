//! Root view of the main window: title bar, connection and request rows,
//! status strip, register grid and log, top to bottom (DESIGN.md).

use gpui_kit::component::{ActiveTheme as _, Theme as KitTheme, ThemeMode, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div, px,
};

use crate::model::config::Theme;
use crate::store::Store;
use crate::ui::connection_row::ConnectionRow;
use crate::ui::request_row::RequestRow;
use crate::ui::status_bar::StatusBar;
use crate::ui::title_bar::AppTitleBar;
use crate::ui::{GAP, card};

/// Window and taskbar title.
pub const TITLE: &str = "ModbusX-rs";

pub struct ModbusX {
    store: Entity<Store>,
    title_bar: Entity<AppTitleBar>,
    connection: Entity<ConnectionRow>,
    request: Entity<RequestRow>,
    status: Entity<StatusBar>,
    grid: Entity<crate::ui::grid::GridView>,
    log: Entity<crate::ui::log_pane::LogPane>,
    /// The theme last applied, so a store change applies it only once.
    applied: Option<ThemeMode>,
    _subscriptions: Vec<Subscription>,
}

impl ModbusX {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = cx.new(Store::new);
        let title_bar = cx.new(|cx| AppTitleBar::new(store.clone(), window, cx));
        let connection = cx.new(|cx| ConnectionRow::new(store.clone(), window, cx));
        let request = cx.new(|cx| RequestRow::new(store.clone(), window, cx));
        let status = cx.new(|cx| StatusBar::new(store.clone(), cx));
        let grid = cx.new(|cx| crate::ui::grid::GridView::new(store.clone(), window, cx));
        let log = cx.new(|cx| crate::ui::log_pane::LogPane::new(store.clone(), window, cx));

        let subscriptions = vec![
            cx.observe_in(&store, window, |this, _, window, cx| {
                this.apply_theme(window, cx)
            }),
            // System follows the OS live (useTheme.ts).
            cx.observe_window_appearance(window, |this, window, cx| this.apply_theme(window, cx)),
        ];
        let mut this = Self {
            store,
            title_bar,
            connection,
            request,
            status,
            grid,
            log,
            applied: None,
            _subscriptions: subscriptions,
        };
        this.apply_theme(window, cx);
        this
    }

    fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = match self.store.read(cx).dbg.theme {
            Theme::Light => ThemeMode::Light,
            Theme::Dark => ThemeMode::Dark,
            Theme::System => window.appearance().into(),
        };
        if self.applied != Some(mode) {
            self.applied = Some(mode);
            KitTheme::change(mode, Some(window), cx);
        }
    }
}

impl Render for ModbusX {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grid = self.grid.clone();
        let theme = cx.theme();
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.title_bar.clone())
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p(px(GAP))
                    .gap(px(GAP))
                    .child(
                        card(cx)
                            .flex_none()
                            // Kit buttons keep focus where it is, so a cell being
                            // edited would not commit before Exec, Connect or any
                            // other control here acts: commit it first.
                            .capture_any_mouse_down(move |_, window, cx| {
                                grid.update(cx, |grid, cx| grid.commit_pending(window, cx));
                            })
                            .child(self.connection.clone())
                            .child(self.request.clone())
                            .child(self.status.clone()),
                    )
                    .child(div().flex_1().min_h_0().child(self.grid.clone()))
                    .child(self.log.clone()),
            )
    }
}
