//! Request row: function code (standard or custom), address, count, Auto and
//! Exec (`CommandBar.tsx`). Its problems are shown in the status strip below.

use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, IndexPath, Selectable as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};

use crate::model::config::{FUNCTION_CODES, FunctionCode};
use crate::model::debugger::{Direction, Form};
use crate::model::format::AddressFormat;
use crate::store::Store;
use crate::ui::status_bar::RequestErrors;
use crate::ui::{CONTROL_H, CONTROL_TEXT, GAP, Stepper, action_color, field, solid, success_color};

/// One row of the function menu: `0x03  Read Holding Registers`.
#[derive(Clone)]
pub struct FcItem(FunctionCode);

impl SearchableListItem for FcItem {
    type Value = &'static str;

    fn title(&self) -> SharedString {
        format!("{} {}", self.0.label, self.0.name).into()
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(fc_row(self.0).into_any_element())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        fc_row(self.0)
    }

    fn value(&self) -> &Self::Value {
        &self.0.value
    }
}

fn fc_row(fc: FunctionCode) -> impl IntoElement {
    h_flex()
        .gap(px(8.))
        .min_w_0()
        .child(div().flex_none().font_family("Consolas").child(fc.label))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .opacity(0.7)
                .child(fc.name),
        )
}

type FcList = Vec<FcItem>;

pub struct RequestRow {
    store: Entity<Store>,
    function: Entity<SelectState<FcList>>,
    custom: Entity<InputState>,
    address: Entity<InputState>,
    count: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl RequestRow {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let form = store.read(cx).dbg.form().clone();
        let items: FcList = FUNCTION_CODES.iter().map(|f| FcItem(*f)).collect();
        let row = FUNCTION_CODES
            .iter()
            .position(|f| f.value == form.standard_fc);
        let function = cx.new(|cx| SelectState::new(items, row.map(IndexPath::new), window, cx));
        let custom = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("FC (e.g. 0x6A)")
                .default_value(form.custom_fc_value.clone())
        });
        let address = cx.new(|cx| InputState::new(window, cx).default_value(form.address.clone()));
        let count =
            cx.new(|cx| InputState::new(window, cx).default_value(form.count_param.clone()));

        type Text = fn(&mut Form) -> &mut String;
        let mut subs = vec![
            cx.observe_in(&store, window, |this, _, window, cx| {
                this.sync_inputs(window, cx);
                cx.notify();
            }),
            cx.subscribe(&function, |this, _, event: &SelectEvent<FcList>, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    let value = value.to_string();
                    this.edit(cx, |f| f.standard_fc = value);
                }
            }),
        ];
        let texts: [(&Entity<InputState>, Text); 3] = [
            (&custom, |f| &mut f.custom_fc_value),
            (&address, |f| &mut f.address),
            (&count, |f| &mut f.count_param),
        ];
        for (input, get) in texts {
            subs.push(
                cx.subscribe(input, move |this, input, event: &InputEvent, cx| {
                    match event {
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            let mut form = this.store.read(cx).dbg.form().clone();
                            if *get(&mut form) != text {
                                this.edit(cx, |f| *get(f) = text);
                            }
                        }
                        // `submitOnEnter` (`CommandBar.tsx:153`).
                        InputEvent::PressEnter { .. } => this.exec_if_ready(cx),
                        _ => {}
                    }
                }),
            );
        }
        Self {
            store,
            function,
            custom,
            address,
            count,
            _subscriptions: subs,
        }
    }

    fn edit(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Form)) {
        self.store.update(cx, |store, cx| {
            store.act(cx, |d| {
                d.update(f);
                None
            })
        });
    }

    fn exec_if_ready(&self, cx: &mut Context<Self>) {
        let dbg = &self.store.read(cx).dbg;
        let needs_confirm = dbg.broadcast_write() && !dbg.broadcast_confirmed();
        if !RequestErrors::of(dbg).invalid() && !needs_confirm {
            self.exec(cx);
        }
    }

    fn exec(&self, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.act(cx, |d| d.exec()));
    }

    /// Show model text that changed elsewhere, such as the radix toggle.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.store.read(cx).dbg.form().clone();
        for (input, text) in [
            (&self.custom, &form.custom_fc_value),
            (&self.address, &form.address),
            (&self.count, &form.count_param),
        ] {
            if input.read(cx).value() != text.as_str() {
                let text = text.clone();
                input.update(cx, |state, cx| state.set_value(text, window, cx));
            }
        }
    }
}

impl Render for RequestRow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dbg = &self.store.read(cx).dbg;
        let form = dbg.form().clone();
        let errors = RequestErrors::of(dbg);
        let invalid = errors.invalid();
        let write = dbg.is_write();
        let connected = dbg.connected();
        let sending = dbg.sending() || dbg.disconnecting();
        let auto = dbg.auto_read();
        let auto_enabled = dbg.auto_enabled();
        let needs_confirm = dbg.broadcast_write() && !dbg.broadcast_confirmed();
        let label = dbg.exec_label();
        let format = dbg.addr_format();
        let base = dbg.addr_base();
        let danger = theme.danger;

        let toggle_custom = cx.listener(|this, _, _, cx| {
            this.edit(cx, |f| {
                if !f.custom_fc_mode {
                    f.custom_fc_value.clear();
                }
                f.custom_fc_mode = !f.custom_fc_mode;
            })
        });
        let function_control = if form.custom_fc_mode {
            Input::new(&self.custom)
                .min_h(px(CONTROL_H))
                .flex_1()
                .font_family(theme.mono_font_family.clone())
                .aria_label("Function code")
                .rounded_r_none()
                .when(errors.function.is_some(), |i| i.border_color(danger))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .child(
                    Select::new(&self.function)
                        .h(px(CONTROL_H))
                        .accessibility_label("Function")
                        .rounded_r_none(),
                )
                .into_any_element()
        };
        let direction = form.custom_fc_mode.then(|| {
            let read = form.custom_direction == Direction::Read;
            ButtonGroup::new("custom-direction")
                .outline()
                .ml(px(GAP))
                .child(
                    Button::new("dir-read")
                        .label("Read")
                        .h(px(CONTROL_H))
                        .selected(read),
                )
                .child(
                    Button::new("dir-write")
                        .label("Write")
                        .h(px(CONTROL_H))
                        .selected(!read),
                )
                .on_click(cx.listener(|this, picked: &Vec<usize>, _, cx| {
                    if let Some(&i) = picked.first() {
                        let dir = if i == 0 {
                            Direction::Read
                        } else {
                            Direction::Write
                        };
                        this.edit(cx, |f| f.custom_direction = dir);
                    }
                }))
        });
        let function = field(
            "Function",
            h_flex()
                .min_w_0()
                .child(function_control)
                .child(
                    Button::new("fc-mode")
                        .outline()
                        .w(px(64.))
                        .px_0()
                        .text_size(px(12.))
                        .h(px(CONTROL_H))
                        .flex_none()
                        .rounded_l_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .label(if form.custom_fc_mode { "Custom" } else { "Std" })
                        .accessibility_label(if form.custom_fc_mode {
                            "Use standard function code"
                        } else {
                            "Use custom function code"
                        })
                        .on_click(toggle_custom),
                )
                .children(direction),
        )
        .flex_grow(1.)
        .flex_basis(px(0.))
        .min_w(px(260.));

        let format_name = match format {
            AddressFormat::Hex => "HEX",
            AddressFormat::Dec => "DEC",
        };
        let other = match format {
            AddressFormat::Hex => "DEC",
            AddressFormat::Dec => "HEX",
        };
        let address = field(
            format!("Address ({format_name})"),
            h_flex()
                .min_w_0()
                .child(
                    Stepper {
                        id: "request-address",
                        label: "Address",
                        min: base,
                        max: base.saturating_add(0xffff),
                        radix: if format == AddressFormat::Hex { 16 } else { 10 },
                        disabled: false,
                        invalid: errors.address.is_some(),
                        joined: true,
                    }
                    .render(&self.address, cx)
                    .flex_1(),
                )
                .child(
                    Button::new("addr-format")
                        .outline()
                        .w(px(48.))
                        .px_0()
                        .text_size(px(12.))
                        .h(px(CONTROL_H))
                        .flex_none()
                        .rounded_l_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .label(format_name)
                        .accessibility_label(format!(
                            "Address format {format_name}; switch to {other}"
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| {
                                store.act(cx, |d| {
                                    d.toggle_addr_format();
                                    None
                                })
                            })
                        })),
                ),
        )
        .flex_grow(1.)
        .flex_basis(px(0.))
        .min_w(px(140.));

        let count = field(
            "Count",
            Stepper {
                id: "request-count",
                label: "Count",
                min: 1,
                max: i64::MAX,
                radix: 10,
                disabled: false,
                invalid: errors.count.is_some(),
                joined: false,
            }
            .render(&self.count, cx),
        )
        .w(px(80.))
        .flex_none();

        let auto_button = Button::new("auto-read");
        let auto_button = if auto {
            solid(auto_button, success_color(), !auto_enabled, cx)
        } else {
            auto_button
        };
        let auto_button = auto_button
            .w(px(80.))
            .h(px(CONTROL_H))
            .flex_none()
            .icon(if auto {
                IconName::Square
            } else {
                IconName::Play
            })
            .label(if auto { "Stop" } else { "Auto" })
            .when(!auto, |b| b.secondary())
            .disabled(!auto_enabled)
            .when(write, |b| {
                b.tooltip("Auto-read only runs in the read direction")
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.store.update(cx, |store, cx| {
                    store.act(cx, |d| {
                        d.toggle_auto_read();
                        None
                    })
                })
            }));
        let exec_tip = if invalid {
            errors.first().map(str::to_string)
        } else if needs_confirm {
            Some(
                "Tick \"Confirm broadcast\" first: slave ID 0 reaches every device on the bus"
                    .to_string(),
            )
        } else {
            None
        };
        let exec_disabled = !connected || sending || invalid || needs_confirm;
        let exec_button = solid(Button::new("exec"), action_color(cx), exec_disabled, cx)
            .h(px(CONTROL_H))
            .flex_1()
            .loading(sending)
            .when(!sending, |b| b.icon(IconName::ArrowRight))
            .label(label)
            .disabled(exec_disabled)
            .when_some(exec_tip, |b, tip| b.tooltip(tip))
            .on_click(cx.listener(|this, _, _, cx| this.exec(cx)));

        v_flex()
            .border_t_1()
            .border_color(theme.border)
            .text_size(px(CONTROL_TEXT))
            .child(
                h_flex()
                    .items_end()
                    .gap(px(GAP))
                    .p(px(GAP))
                    .child(function)
                    .child(address)
                    .child(count)
                    .child(
                        h_flex()
                            .w(px(248.))
                            .flex_none()
                            .gap(px(GAP))
                            .child(auto_button)
                            .child(exec_button),
                    ),
            )
    }
}
