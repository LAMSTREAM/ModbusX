//! The reserved status strip under the request row (`CommandBar.tsx:340`).
//!
//! It always takes the same 28 px, whatever it says, so validation and
//! runtime failures never move a control or the grid. Errors come first;
//! otherwise it says what Exec will do. A message that does not fit is cut
//! with an ellipsis and its tooltip holds all of it, one part per line.

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex};
use gpui_kit::{
    Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::model::debugger::Debugger;
use crate::model::format::{
    AddressFormat, direction_error, parse_count, read_range_error, write_range_error,
};
use crate::store::Store;
use crate::ui::{GAP, STATUS_H};

const RTU_BROADCAST_READ: &str =
    "Slave ID 0 is the RTU broadcast address; devices do not reply to reads";

/// Per-field request problems, as the TS request bar splits them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RequestErrors {
    pub function: Option<String>,
    pub address: Option<String>,
    pub count: Option<String>,
    pub slave: Option<String>,
    /// Custom mode with an empty code: Exec waits, nothing is shown.
    pub empty_custom: bool,
}

impl RequestErrors {
    pub fn of(dbg: &Debugger) -> Self {
        let form = dbg.form();
        let write = dbg.is_write();
        let base = dbg.addr_base();
        let wire = dbg.wire_address();
        let address = match wire {
            None => Some(format!(
                "Not a valid {} number",
                match dbg.addr_format() {
                    AddressFormat::Hex => "HEX",
                    AddressFormat::Dec => "DEC",
                }
            )),
            Some(w) if w < 0 => Some(format!("Below the base offset ({base})")),
            Some(w) if w > 0xffff => Some("Above 0xFFFF".into()),
            _ => None,
        };
        let empty_custom = form.custom_fc_mode && form.custom_fc_value.trim().is_empty();
        let fc = dbg.fc();
        let function = if empty_custom {
            None
        } else {
            match fc {
                None => Some(format!(
                    "\"{}\" is not a number; use 0x6A for hex",
                    form.custom_fc_value.trim()
                )),
                Some(f) if !(1..=0x7f).contains(&f) => {
                    Some("Use a function code from 1 to 127".into())
                }
                Some(_) => direction_error(fc, write),
            }
        };
        let count = parse_count(&form.count_param);
        let range = if write {
            write_range_error(fc, wire, count)
        } else {
            read_range_error(fc, wire, count)
        };
        let count = if empty_custom || function.is_some() || address.is_some() {
            None
        } else {
            range
        };
        let slave = (!write && dbg.rtu_broadcast()).then(|| RTU_BROADCAST_READ.to_string());
        Self {
            function,
            address,
            count,
            slave,
            empty_custom,
        }
    }

    pub fn invalid(&self) -> bool {
        self.empty_custom
            || self.function.is_some()
            || self.address.is_some()
            || self.count.is_some()
            || self.slave.is_some()
    }

    /// The first problem, for the Exec tooltip.
    pub fn first(&self) -> Option<&str> {
        self.function
            .as_deref()
            .or(self.address.as_deref())
            .or(self.count.as_deref())
            .or(self.slave.as_deref())
    }
}

/// What the strip says: `(errors, normal parts)`. Exactly one is shown.
pub fn status_lines(dbg: &Debugger) -> (Vec<String>, Vec<String>) {
    let e = RequestErrors::of(dbg);
    let invalid = e.invalid();
    let write = dbg.is_write();
    let connected = dbg.connected();
    let operation = dbg.conn_error.clone().or(dbg.operation_error.clone());
    let mut errors: Vec<String> = [
        e.function.map(|m| format!("Function: {m}")),
        e.address.map(|m| format!("Address: {m}")),
        e.count.map(|m| format!("Count / range: {m}")),
        e.slave,
        operation,
    ]
    .into_iter()
    .flatten()
    .collect();
    // Auto-read stays on but skips its ticks here; say so.
    let pause = if !(connected && dbg.auto_read()) {
        None
    } else if write {
        Some("Auto-read paused: write direction selected")
    } else if invalid {
        Some("Auto-read paused: invalid range")
    } else {
        None
    };
    if let Some(p) = pause
        && invalid
    {
        errors.insert(0, p.to_string());
    }
    let wire = dbg
        .wire_address()
        .map_or("\u{2014}".to_string(), |w| w.to_string());
    let edited = dbg.grid().map_or(0, |g| g.edited.len());
    let mut parts = vec![
        if dbg.broadcast_write() {
            "Broadcast write: slave ID 0 reaches every device on the RTU bus and none replies"
                .to_string()
        } else if connected {
            if dbg.auto_read() {
                pause
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Auto-read every {} ms", dbg.auto_read_interval()))
            } else {
                "Ready to execute".to_string()
            }
        } else {
            "Connect to execute \u{b7} Edit values offline".to_string()
        },
        format!("Base {} \u{b7} Wire address {wire}", dbg.addr_base()),
    ];
    if edited > 0 {
        parts.push(format!(
            "{edited} edited {} pending",
            if edited == 1 { "cell" } else { "cells" }
        ));
    }
    (errors, parts)
}

pub struct StatusBar {
    store: Entity<Store>,
    _changed: gpui_kit::Subscription,
}

impl StatusBar {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let changed = cx.observe(&store, |_, _, cx| cx.notify());
        Self {
            store,
            _changed: changed,
        }
    }
}

impl Render for StatusBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dbg = &self.store.read(cx).dbg;
        let (errors, parts) = status_lines(dbg);
        let broadcast = dbg.broadcast_write();
        let confirmed = dbg.broadcast_confirmed();
        let failing = !errors.is_empty();
        let full = if failing {
            errors.join("\n")
        } else {
            parts.join("\n")
        };
        let store = self.store.clone();

        let text = div()
            .id("request-status")
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            .map(|this| {
                if failing {
                    this.child(errors.join(" \u{b7} "))
                } else {
                    this.child(
                        h_flex()
                            .gap(px(12.))
                            .children(parts.into_iter().map(|p| div().flex_none().child(p))),
                    )
                }
            });

        h_flex()
            .h(px(STATUS_H))
            .flex_none()
            .min_w_0()
            .gap(px(6.))
            .px(px(GAP))
            .border_t_1()
            .border_color(theme.border)
            .text_size(px(11.))
            .map(|this| {
                if failing {
                    this.bg(theme.danger.opacity(0.05)).text_color(theme.danger)
                } else {
                    this.bg(theme.muted.opacity(0.4))
                        .text_color(theme.muted_foreground)
                }
            })
            .when(failing, |this| {
                this.child(
                    gpui_kit::component::Icon::new(IconName::CircleAlert)
                        .xsmall()
                        .flex_none(),
                )
            })
            .child(text)
            .when(broadcast, |this| {
                this.child(
                    Checkbox::new("confirm-broadcast")
                        .checked(confirmed)
                        .label("Confirm broadcast")
                        .small()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .flex_none()
                        .on_click(move |checked, _, cx| {
                            let checked = *checked;
                            store.update(cx, |store, cx| {
                                store.act(cx, |d| {
                                    d.set_broadcast_confirmed(checked);
                                    None
                                })
                            });
                        }),
                )
            })
    }
}
