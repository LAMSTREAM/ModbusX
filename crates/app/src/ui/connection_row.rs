//! Connection row: mode, slave ID, timeout, the selected transport's fields
//! and Connect (`SettingsBar.tsx`, `BaudRateSelect.tsx`, `SerialFraming.tsx`).
//!
//! RTU and TCP keep separate fields in the model, so switching the mode keeps
//! what was typed for the other transport. Serial ports are listed whenever
//! RTU is selected, including at launch.

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, IndexPath, Selectable as _, Sizable as _, h_flex,
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use modbus_core::ConnState;

use crate::model::config::{BAUD_RATES, ConnectionSettings, Mode, Parity};
use crate::model::format::connection_field_errors;
use crate::store::Store;
use crate::ui::{
    CONTROL_H, GAP, Stepper, destructive_color, field, field_number, field_text, solid,
};

const MODES: [&str; 2] = ["RTU", "TCP"];

type ModeList = Vec<&'static str>;
type PortList = Vec<SharedString>;

/// A custom baud rate: digits only, above zero (`BaudRateSelect.tsx:20`).
fn parse_baud(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<i64>().ok())
        .flatten()
        .filter(|b| *b > 0 && *b <= i64::from(u32::MAX))
}

pub struct ConnectionRow {
    store: Entity<Store>,
    mode: Entity<SelectState<ModeList>>,
    slave: Entity<InputState>,
    timeout: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    serial: Entity<SelectState<PortList>>,
    ports: Vec<SharedString>,
    ports_scanned: bool,
    baud_open: bool,
    baud_custom: Entity<InputState>,
    framing_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl ConnectionRow {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let s = store.read(cx).dbg.form().settings.clone();
        let mode_row = usize::from(s.mode == Mode::Tcp);
        let mode = cx
            .new(|cx| SelectState::new(MODES.to_vec(), Some(IndexPath::new(mode_row)), window, cx));
        let mut text =
            |value: String| cx.new(|cx| InputState::new(window, cx).default_value(value));
        let slave = text(field_text(s.slave_id));
        let timeout = text(field_text(s.timeout));
        let host = text(s.ip_address.clone());
        let port = text(field_text(s.port));
        let serial = cx.new(|cx| SelectState::new(PortList::new(), None, window, cx));
        let baud_custom = cx.new(|cx| InputState::new(window, cx).placeholder("Custom baud rate"));

        let mut subs = vec![
            cx.observe_in(&store, window, |this, _, window, cx| {
                this.sync_inputs(window, cx);
                cx.notify();
            }),
            cx.subscribe_in(
                &mode,
                window,
                |this, _, event: &SelectEvent<ModeList>, window, cx| {
                    let SelectEvent::Confirm(Some(name)) = event else {
                        return;
                    };
                    let mode = if *name == "TCP" { Mode::Tcp } else { Mode::Rtu };
                    this.edit(cx, |s| s.mode = mode);
                    if mode == Mode::Rtu {
                        this.scan_ports(window, cx);
                    }
                },
            ),
            cx.subscribe(&serial, |this, _, event: &SelectEvent<PortList>, cx| {
                if let SelectEvent::Confirm(Some(path)) = event {
                    let path = path.to_string();
                    this.edit(cx, |s| s.serial_port = path);
                }
            }),
            cx.subscribe(&host, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    if this.settings(cx).ip_address != text {
                        this.edit(cx, |s| s.ip_address = text);
                    }
                }
            }),
            cx.subscribe_in(
                &baud_custom,
                window,
                |this, input, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        if let Some(rate) = parse_baud(input.read(cx).value().trim()) {
                            this.set_baud(rate, cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        type Field = fn(&mut ConnectionSettings) -> &mut Option<i64>;
        let numbers: [(&Entity<InputState>, Field); 3] = [
            (&slave, |s| &mut s.slave_id),
            (&timeout, |s| &mut s.timeout),
            (&port, |s| &mut s.port),
        ];
        for (input, get) in numbers {
            subs.push(
                cx.subscribe(input, move |this, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = field_number(&input.read(cx).value());
                        let mut s = this.settings(cx).clone();
                        if *get(&mut s) != value {
                            this.edit(cx, |s| *get(s) = value);
                        }
                    }
                }),
            );
        }

        let mut row = Self {
            store,
            mode,
            slave,
            timeout,
            host,
            port,
            serial,
            ports: Vec::new(),
            ports_scanned: false,
            baud_open: false,
            baud_custom,
            framing_open: false,
            _subscriptions: subs,
        };
        if s.mode == Mode::Rtu {
            row.scan_ports(window, cx);
        }
        row
    }

    fn settings<'a>(&self, cx: &'a gpui_kit::App) -> &'a ConnectionSettings {
        &self.store.read(cx).dbg.form().settings
    }

    fn edit(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut ConnectionSettings)) {
        self.store.update(cx, |store, cx| {
            store.act(cx, |d| {
                d.update(|form| f(&mut form.settings));
                None
            })
        });
    }

    /// Show model values the inputs do not already mean.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.settings(cx).clone();
        for (input, value) in [
            (&self.slave, s.slave_id),
            (&self.timeout, s.timeout),
            (&self.port, s.port),
        ] {
            if field_number(&input.read(cx).value()) != value {
                input.update(cx, |state, cx| {
                    state.set_value(field_text(value), window, cx)
                });
            }
        }
        if self.host.read(cx).value() != s.ip_address.as_str() {
            self.host.update(cx, |state, cx| {
                state.set_value(s.ip_address.clone(), window, cx)
            });
        }
        let selected = self.serial.read(cx).selected_value().map(|v| v.to_string());
        if selected.as_deref() != Some(s.serial_port.as_str()) && !s.serial_port.is_empty() {
            self.refresh_port_items(window, cx);
        }
    }

    /// The port menu: the listed ports, plus a saved one that is not present.
    fn refresh_port_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.settings(cx).serial_port.clone();
        let mut items = self.ports.clone();
        if !current.is_empty() && !items.iter().any(|p| p.as_ref() == current) {
            items.insert(0, current.clone().into());
        }
        let row = items.iter().position(|p| p.as_ref() == current);
        self.serial.update(cx, |state, cx| {
            state.set_items(items, window, cx);
            state.set_selected_index(row.map(IndexPath::new), window, cx);
        });
    }

    /// `scanPorts` (`dbg.tsx:519`): list ports off the UI thread; pick the
    /// first when none is chosen.
    fn scan_ports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async { modbus_core::list_ports() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                this.ports_scanned = true;
                match result {
                    Ok(list) => {
                        this.ports = list.into_iter().map(|p| p.path.into()).collect();
                        let first = this.ports.first().map(|p| p.to_string());
                        this.store.update(cx, |store, cx| {
                            store.act(cx, |d| {
                                d.operation_error = None;
                                if let Some(first) = first
                                    && d.form().settings.serial_port.is_empty()
                                {
                                    d.update(|f| f.settings.serial_port = first);
                                }
                                None
                            })
                        });
                    }
                    Err(e) => {
                        let message = format!("Serial port scan: {e}");
                        this.store.update(cx, |store, cx| {
                            store.act(cx, |d| {
                                d.operation_error = Some(message);
                                None
                            })
                        });
                    }
                }
                this.refresh_port_items(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_baud(&mut self, rate: i64, cx: &mut Context<Self>) {
        self.baud_open = false;
        self.edit(cx, |s| s.baud_rate = Some(rate));
        cx.notify();
    }

    fn open_baud(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open {
            // The draft starts with a saved non-preset rate (`BaudRateSelect.tsx:29`).
            let rate = self.settings(cx).baud_rate.unwrap_or(115_200);
            let draft = if BAUD_RATES.iter().any(|b| i64::from(*b) == rate) {
                String::new()
            } else {
                rate.to_string()
            };
            self.baud_custom
                .update(cx, |state, cx| state.set_value(draft, window, cx));
        }
        self.baud_open = open;
        cx.notify();
    }

    fn render_baud(&self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let rate = self.settings(cx).baud_rate.unwrap_or(115_200);
        let preset = BAUD_RATES.iter().any(|b| i64::from(*b) == rate);
        let draft = self.baud_custom.read(cx).value().trim().to_string();
        let invalid = !draft.is_empty() && parse_baud(&draft).is_none();
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let pick = cx.entity().downgrade();
        let custom = self.baud_custom.clone();
        let mut rates: Vec<i64> = BAUD_RATES.iter().map(|b| i64::from(*b)).collect();
        if !preset {
            rates.insert(0, rate);
        }
        Popover::new("baud-popover")
            .open(self.baud_open && !locked)
            .on_open_change(move |open, window, cx| {
                this.update(cx, |this, cx| this.open_baud(*open, window, cx))
                    .ok();
            })
            .trigger(
                Button::new("connection-baud")
                    .outline()
                    .w(px(96.))
                    .h(px(CONTROL_H))
                    .disabled(locked)
                    .tooltip(if preset {
                        format!("{rate} baud")
                    } else {
                        format!("{rate} baud (custom)")
                    })
                    .accessibility_label("Baud rate")
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .child(rate.to_string())
                            .child(gpui_kit::component::Icon::new(IconName::ChevronDown).xsmall()),
                    ),
            )
            .content(move |_, _, _| {
                let pick = pick.clone();
                v_flex()
                    .w(px(176.))
                    .gap(px(2.))
                    .child(
                        v_flex()
                            .id("baud-options")
                            .max_h(px(280.))
                            .overflow_y_scroll()
                            .children(rates.iter().map(|r| {
                                let rate_value = *r;
                                let pick = pick.clone();
                                Button::new(("baud", rate_value as u64))
                                    .ghost()
                                    .w_full()
                                    .justify_start()
                                    .selected(rate_value == rate)
                                    .label(rate_value.to_string())
                                    .on_click(move |_, _, cx| {
                                        pick.update(cx, |this, cx| this.set_baud(rate_value, cx))
                                            .ok();
                                    })
                            })),
                    )
                    .child(
                        v_flex()
                            .mt(px(4.))
                            .pt(px(8.))
                            .border_t_1()
                            .border_color(theme.border)
                            .gap(px(4.))
                            .child(
                                Input::new(&custom)
                                    .min_h(px(CONTROL_H))
                                    .aria_label("Custom baud rate")
                                    .when(invalid, |i| i.border_color(theme.danger)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(if invalid {
                                        theme.danger
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(if invalid {
                                        "Use a positive whole number."
                                    } else {
                                        "Enter to apply"
                                    }),
                            ),
                    )
            })
    }

    fn render_framing(&self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.settings(cx).clone();
        let letter = match s.parity {
            Parity::None => "N",
            Parity::Even => "E",
            Parity::Odd => "O",
        };
        let parity_name = match s.parity {
            Parity::None => "none",
            Parity::Even => "even",
            Parity::Odd => "odd",
        };
        let summary = format!("{}{letter}{}", s.data_bits, s.stop_bits);
        let this = cx.entity().downgrade();
        let edit = cx.entity().downgrade();
        let muted = cx.theme().muted_foreground;
        Popover::new("framing-popover")
            .anchor(gpui_kit::Anchor::TopRight)
            .open(self.framing_open && !locked)
            .on_open_change(move |open, _, cx| {
                this.update(cx, |this, cx| {
                    this.framing_open = *open;
                    cx.notify();
                })
                .ok();
            })
            .trigger(
                Button::new("connection-framing")
                    .outline()
                    .w(px(74.))
                    .h(px(CONTROL_H))
                    .disabled(locked)
                    .tooltip(format!(
                        "Data bits {}, parity {parity_name}, stop bits {}",
                        s.data_bits, s.stop_bits
                    ))
                    .accessibility_label("Framing")
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .font_family(cx.theme().mono_font_family.clone())
                            .child(summary)
                            .child(gpui_kit::component::Icon::new(IconName::ChevronDown).xsmall()),
                    ),
            )
            .content(move |_, _, _| {
                let group =
                    |id: &'static str,
                     options: Vec<(&'static str, bool)>,
                     apply: fn(&mut ConnectionSettings, usize)| {
                        let edit = edit.clone();
                        ButtonGroup::new(id)
                            .outline()
                            .small()
                            .children(options.into_iter().enumerate().map(|(i, (label, on))| {
                                Button::new((id, i)).label(label).selected(on)
                            }))
                            .on_click(move |picked: &Vec<usize>, _, cx| {
                                if let Some(&i) = picked.first() {
                                    edit.update(cx, |this, cx| this.edit(cx, |s| apply(s, i)))
                                        .ok();
                                }
                            })
                    };
                let line = |label: &'static str, control| {
                    h_flex()
                        .justify_between()
                        .gap(px(GAP))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label),
                        )
                        .child(control)
                };
                v_flex()
                    .w(px(224.))
                    .gap(px(12.))
                    .child(line(
                        "Data bits",
                        group(
                            "framing-data",
                            vec![("8", s.data_bits == 8), ("7", s.data_bits == 7)],
                            |s, i| s.data_bits = if i == 0 { 8 } else { 7 },
                        ),
                    ))
                    .child(line(
                        "Parity",
                        group(
                            "framing-parity",
                            vec![
                                ("None", s.parity == Parity::None),
                                ("Even", s.parity == Parity::Even),
                                ("Odd", s.parity == Parity::Odd),
                            ],
                            |s, i| {
                                s.parity = [Parity::None, Parity::Even, Parity::Odd][i];
                            },
                        ),
                    ))
                    .child(line(
                        "Stop bits",
                        group(
                            "framing-stop",
                            vec![("1", s.stop_bits == 1), ("2", s.stop_bits == 2)],
                            |s, i| s.stop_bits = if i == 0 { 1 } else { 2 },
                        ),
                    ))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(muted)
                            .child("Applied on the next connect."),
                    )
            })
    }
}

impl Render for ConnectionRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let theme = cx.theme().clone();
        let dbg = &self.store.read(cx).dbg;
        let s = dbg.form().settings.clone();
        let connected = dbg.connected();
        let sending = dbg.sending();
        let disconnecting = dbg.disconnecting();
        let lost = matches!(dbg.link(), ConnState::Lost { .. });
        let conn_error = dbg.conn_error.is_some();
        let locked = connected || sending;
        let errors = connection_field_errors(
            s.slave_id,
            s.timeout,
            (s.mode == Mode::Tcp).then_some(s.port),
        );
        let blocked = !connected && !errors.is_empty();

        let (dot, status) = if connected {
            (theme.success, "Online")
        } else if lost {
            (theme.danger, "Connection lost")
        } else if conn_error {
            (theme.danger, "Connection failed")
        } else {
            (theme.muted_foreground.opacity(0.6), "Offline")
        };

        let header = h_flex()
            .h(px(16.))
            .mb(px(6.))
            .justify_between()
            .text_size(px(11.))
            .child(
                h_flex()
                    .gap(px(6.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        gpui_kit::component::Icon::new(IconName::Network)
                            .xsmall()
                            .text_color(theme.muted_foreground),
                    )
                    .child("Connection"),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().size(px(6.)).rounded_full().bg(dot))
                    .child(status),
            );

        let transport = if s.mode == Mode::Rtu {
            let placeholder = if self.ports_scanned {
                "No ports found"
            } else {
                "Scanning\u{2026}"
            };
            let no_ports = self.ports.is_empty() && s.serial_port.is_empty();
            let scan = cx.listener(|this, _, window, cx| this.scan_ports(window, cx));
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(GAP))
                .child(
                    field(
                        "Serial port",
                        h_flex()
                            .gap(px(GAP))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Select::new(&self.serial)
                                        .h(px(CONTROL_H))
                                        .placeholder(placeholder)
                                        .accessibility_label("Serial port")
                                        .disabled(locked || no_ports),
                                ),
                            )
                            .child(
                                Button::new("scan-ports")
                                    .outline()
                                    .icon(IconName::RefreshCw)
                                    .size(px(CONTROL_H))
                                    .disabled(locked)
                                    .accessibility_label("Scan serial ports")
                                    .tooltip("Scan serial ports")
                                    .on_click(scan),
                            ),
                    )
                    .flex_1(),
                )
                .child(field("Baud rate", self.render_baud(locked, cx)).flex_none())
                .child(field("Framing", self.render_framing(locked, cx)).flex_none())
                .into_any_element()
        } else {
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(GAP))
                .child(
                    field(
                        "IP address / Host",
                        Input::new(&self.host)
                            .min_h(px(CONTROL_H))
                            .font_family(theme.mono_font_family.clone())
                            .aria_label("IP address / Host")
                            .disabled(locked),
                    )
                    .flex_1(),
                )
                .child(
                    field(
                        "Port",
                        Stepper {
                            id: "connection-port",
                            label: "Port",
                            min: 1,
                            max: 65535,
                            radix: 10,
                            disabled: locked,
                            joined: false,
                            invalid: errors.port.is_some(),
                        }
                        .render(&self.port, cx),
                    )
                    .w(px(80.))
                    .flex_none(),
                )
                .into_any_element()
        };

        let label = if disconnecting {
            "Disconnecting\u{2026}"
        } else if connected {
            "Disconnect"
        } else if sending {
            "Wait\u{2026}"
        } else {
            "Connect"
        };
        let connect_disabled = disconnecting || (!connected && (sending || blocked));
        let connect = Button::new("connect");
        let connect = if connected {
            solid(connect, destructive_color(), connect_disabled, cx)
        } else {
            connect.primary()
        };
        let connect = connect
            .label(label)
            .h(px(CONTROL_H))
            .w_full()
            .loading(disconnecting || (sending && !connected))
            .disabled(connect_disabled)
            .when_some(
                blocked.then(|| errors.first().unwrap_or_default().to_string()),
                |b, t| b.tooltip(t),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.store
                    .update(cx, |store, cx| store.act(cx, |d| d.toggle_connection()));
            }));

        v_flex().p(px(GAP)).child(header).child(
            h_flex()
                .items_end()
                .gap(px(GAP))
                .child(
                    field(
                        "Mode",
                        Select::new(&self.mode)
                            .h(px(CONTROL_H))
                            .accessibility_label("Mode")
                            .disabled(locked),
                    )
                    .w(px(72.))
                    .flex_none(),
                )
                .child(
                    field(
                        "Slave ID",
                        Stepper {
                            id: "connection-slave",
                            label: "Slave ID",
                            min: 0,
                            max: 255,
                            radix: 10,
                            disabled: locked,
                            joined: false,
                            invalid: errors.slave_id.is_some(),
                        }
                        .render(&self.slave, cx),
                    )
                    .w(px(68.))
                    .flex_none(),
                )
                .child(
                    field(
                        "Timeout (ms)",
                        Stepper {
                            id: "connection-timeout",
                            label: "Timeout (ms)",
                            min: 1,
                            max: 2_147_483_647,
                            radix: 10,
                            disabled: locked,
                            joined: false,
                            invalid: errors.timeout.is_some(),
                        }
                        .render(&self.timeout, cx),
                    )
                    .w(px(96.))
                    .flex_none(),
                )
                .child(transport)
                .child(div().w(px(160.)).flex_none().child(connect)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baud_text() {
        assert_eq!(parse_baud("9600"), Some(9600));
        assert_eq!(parse_baud("0"), None);
        assert_eq!(parse_baud("-5"), None);
        assert_eq!(parse_baud("12.5"), None);
        assert_eq!(parse_baud(""), None);
        assert_eq!(parse_baud("99999999999"), None);
    }
}
