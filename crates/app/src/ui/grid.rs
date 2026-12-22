//! The data monitor: format toggles, source line and the editable register
//! grid (`DataMonitor.tsx`, `RegisterBlock.tsx`, the grid half of
//! `ModbusDebugger.tsx`).
//!
//! Only the visible rows are built (`uniform_list`), so 2000 coils scroll as
//! smoothly as 30 registers. The grid owns one text input, moved to whichever
//! cell is being edited. The model keeps values, pending edits and the
//! selection; this view keeps only what is being typed.
//!
//! Keys, with the grid focused: arrows move, Shift+arrows extend, Enter or F2
//! edits, Ctrl+A selects all, Ctrl+C copies. While editing: Enter commits,
//! Esc cancels, Tab/Shift+Tab and Up/Down commit and move.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Once;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Theme, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, UniformListScrollHandle, Window, actions, canvas, div, px, rgb, rgba,
    uniform_list,
};

use crate::model::format::{
    AddressFormat, DataFormat, UNREAD, format_address, format_value, source_label,
};
use crate::store::Store;

actions!(
    register_grid,
    [
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        ExtendLeft,
        ExtendRight,
        ExtendUp,
        ExtendDown,
        SelectAll,
        StartEdit,
        CopyCells,
        NextCell,
        PrevCell,
        CellUp,
        CellDown,
        CommitEdit,
        CancelEdit,
    ]
);

/// Key context of the grid body. Editing bindings live in
/// "RegisterGrid > Input" so they outrank the Root's Tab and the Input's own
/// Up/Down/Escape; grid bindings lose to the Input's, so Ctrl+C and the arrows
/// keep their text meaning while a cell is being edited.
const CONTEXT: &str = "RegisterGrid";

/// Space between cells (`gap-2`).
const GAP: f32 = 8.0;
/// Grid body padding (`p-4`).
const PAD: f32 = 16.0;
/// Cell height, measured on the Electron build.
const CELL_H: f32 = 42.0;
const ROW_H: f32 = CELL_H + GAP;
/// `minmax(70px, 1fr)` and `minmax(140px, 1fr)` (`ModbusDebugger.tsx:41-42`).
const MIN_NARROW: f32 = 70.0;
const MIN_WIDE: f32 = 140.0;
/// Page margin and card border outside the body, for the first frame before
/// the body has been measured.
const OUTSIDE: f32 = 2.0 * 8.0 + 2.0;

#[cfg(target_os = "macos")]
const COPY_KEY: &str = "cmd-c";
#[cfg(not(target_os = "macos"))]
const COPY_KEY: &str = "ctrl-c";
#[cfg(target_os = "macos")]
const SELECT_ALL_KEY: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL_KEY: &str = "ctrl-a";

fn bind_keys(cx: &mut App) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let grid = Some(CONTEXT);
        let input = Some("RegisterGrid > Input");
        cx.bind_keys([
            KeyBinding::new("left", MoveLeft, grid),
            KeyBinding::new("right", MoveRight, grid),
            KeyBinding::new("up", MoveUp, grid),
            KeyBinding::new("down", MoveDown, grid),
            KeyBinding::new("shift-left", ExtendLeft, grid),
            KeyBinding::new("shift-right", ExtendRight, grid),
            KeyBinding::new("shift-up", ExtendUp, grid),
            KeyBinding::new("shift-down", ExtendDown, grid),
            KeyBinding::new(SELECT_ALL_KEY, SelectAll, grid),
            KeyBinding::new("enter", StartEdit, grid),
            KeyBinding::new("f2", StartEdit, grid),
            KeyBinding::new(COPY_KEY, CopyCells, grid),
            KeyBinding::new("tab", NextCell, input),
            KeyBinding::new("shift-tab", PrevCell, input),
            KeyBinding::new("up", CellUp, input),
            KeyBinding::new("down", CellDown, input),
            // The grid's own Enter (StartEdit) would otherwise win and reset the text.
            KeyBinding::new("enter", CommitEdit, input),
            KeyBinding::new("escape", CancelEdit, input),
        ]);
    });
}

// --- Pure helpers ------------------------------------------------------------

/// `repeat(auto-fill, minmax(min, 1fr))`: how many columns fit, at least one.
fn columns(width: f32, min: f32) -> usize {
    if !width.is_finite() || width <= 0.0 {
        return 1;
    }
    (((width + GAP) / (min + GAP)).floor() as usize).max(1)
}

/// Registers per cell: two in the 32-bit formats.
fn step(format: DataFormat) -> usize {
    if format.is_32bit() { 2 } else { 1 }
}

/// The cell's address label: `0010`, or `0010-11` for a 32-bit pair
/// (`RegisterBlock.tsx:89-91`, which keeps the last two characters).
fn address_label(addr: i64, fmt: AddressFormat, base: i64, paired: bool) -> String {
    let first = format_address(addr, fmt, base);
    if !paired {
        return first;
    }
    let second = format_address(addr + 1, fmt, base);
    let tail: String = {
        let chars: Vec<char> = second.chars().collect();
        chars[chars.len().saturating_sub(2)..].iter().collect()
    };
    format!("{first}-{tail}")
}

/// Move `delta` cells from `cell` in a grid of `count`. A step of one stops
/// at the ends; a row move (Up/Down) that would leave the grid stays put.
fn nav_target(cell: usize, delta: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    match cell.checked_add_signed(delta) {
        Some(t) if t < count => t,
        _ if delta.unsigned_abs() > 1 => cell.min(count - 1),
        Some(_) => count - 1,
        None => 0,
    }
}

/// Whether register `index` lies in the selection.
fn in_selection(selection: Option<(usize, usize)>, index: usize) -> bool {
    selection.is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&index))
}

/// What the editor starts with: what the cell shows, or nothing when unread
/// (`RegisterBlock.tsx:101`).
fn edit_seed(shown: &str) -> &str {
    if shown == UNREAD { "" } else { shown }
}

// --- Palette -------------------------------------------------------------------

/// The grid's colours. Surfaces come from the kit theme, like the rest of the
/// window; the blue action and selection colours are Electron's (`main.css`),
/// since the kit's primary is neutral and the grid needs a hue for "selected"
/// and "spans two registers".
struct Palette {
    background: Hsla,
    cell: Hsla,
    border: Hsla,
    foreground: Hsla,
    muted: Hsla,
    muted_foreground: Hsla,
    faint: Hsla,
    action: Hsla,
    chip_on: Hsla,
    chip_ring: Hsla,
    selection: Hsla,
    selection_border: Hsla,
    selection_foreground: Hsla,
}

impl Palette {
    fn new(theme: &Theme) -> Self {
        let dark = theme.is_dark();
        Palette {
            background: theme.background,
            cell: theme.muted,
            border: theme.border,
            foreground: theme.foreground,
            muted: theme.muted,
            muted_foreground: theme.muted_foreground,
            faint: theme.muted_foreground.opacity(0.75),
            action: rgb(if dark { 0x3b82f6 } else { 0x2563eb }).into(),
            chip_on: rgba(if dark { 0x3b82f638 } else { 0x2563eb1f }).into(),
            chip_ring: rgba(if dark { 0x3b82f666 } else { 0x2563eb4d }).into(),
            selection: rgba(if dark { 0x3b82f64d } else { 0x3b82f640 }).into(),
            selection_border: rgb(0x3b82f6).into(),
            selection_foreground: rgb(if dark { 0xcfe0fb } else { 0x1e3a8a }).into(),
        }
    }
}

// --- View ----------------------------------------------------------------------

/// The cell being edited, identified by where it was when editing began.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Editing {
    /// Register index into the grid's values.
    index: usize,
    /// The grid's start address and format then; if either changes the edit
    /// no longer means what was typed, so it is dropped.
    start: u32,
    format: DataFormat,
    /// Something was typed. Display is lossy for ASCII and FLOAT NaN, so an
    /// untouched cell must not be re-parsed (`RegisterBlock.tsx:79-83`).
    changed: bool,
}

/// One visible cell, copied out of the model for building.
struct CellView {
    index: usize,
    label: String,
    text: String,
    selected: bool,
    editing: bool,
    unpaired: bool,
    pending: bool,
}

pub struct GridView {
    store: Entity<Store>,
    focus: FocusHandle,
    /// One tab stop per format chip.
    chip_focus: Vec<FocusHandle>,
    editor: Entity<InputState>,
    editing: Option<Editing>,
    /// A left press on this cell is in progress: a drag selects, a release on
    /// the same cell edits it.
    press: Option<usize>,
    scroll: UniformListScrollHandle,
    /// Width of the grid body, measured after layout (0 before the first frame).
    body_width: Rc<Cell<f32>>,
    /// The next focus of the grid body comes from this view (an edit closing,
    /// a click), not from Tab, so it must not pick a cell.
    quiet_focus: bool,
    /// Columns of the last render, for Up/Down.
    cols: usize,
    _subs: Vec<Subscription>,
}

impl GridView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<GridView>) -> GridView {
        bind_keys(cx);
        let editor = cx.new(|cx| InputState::new(window, cx));
        // The body is a tab stop, so the keyboard can reach the grid without a
        // click; arriving with nothing selected selects the first cell.
        let focus = cx.focus_handle().tab_stop(true);
        let subs = vec![
            cx.on_focus(&focus, window, |this, _, cx| {
                if std::mem::take(&mut this.quiet_focus) {
                    return;
                }
                if this.store.read(cx).dbg.selection().is_none()
                    && this.shape(cx).is_some_and(|(len, _)| len > 0)
                {
                    this.act(cx, |d| {
                        d.select_start(0);
                        d.select_end();
                    });
                }
            }),
            cx.observe_in(&store, window, |this, _, window, cx| {
                this.drop_stale_edit(window, cx);
                cx.notify();
            }),
            cx.subscribe_in(
                &editor,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        if let Some(e) = this.editing.as_mut() {
                            e.changed = true;
                        }
                    }
                    InputEvent::PressEnter { .. } => {
                        this.commit(cx);
                        this.focus_grid(window, cx);
                    }
                    // A click elsewhere commits, as a blur does in Electron.
                    InputEvent::Blur => this.commit(cx),
                    InputEvent::Focus => {}
                },
            ),
        ];
        GridView {
            store,
            focus,
            chip_focus: DataFormat::ALL
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            editor,
            editing: None,
            press: None,
            scroll: UniformListScrollHandle::new(),
            body_width: Rc::new(Cell::new(0.0)),
            cols: 1,
            quiet_focus: false,
            _subs: subs,
        }
    }

    fn act(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::model::debugger::Debugger)) {
        self.store.update(cx, |s, cx| {
            s.act(cx, |d| {
                f(d);
                None
            })
        });
    }

    /// Registers in the grid and per cell, or None without a grid.
    fn shape(&self, cx: &App) -> Option<(usize, usize)> {
        let d = &self.store.read(cx).dbg;
        let len = d.grid()?.values.len();
        Some((len, step(d.form().data_format)))
    }

    // --- Editing ---

    fn begin_edit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let d = &self.store.read(cx).dbg;
        let Some(g) = d.grid() else { return };
        if index >= g.values.len() || d.cell_locked(index) {
            return;
        }
        let format = d.form().data_format;
        let shown = format_value(
            g.values[index],
            g.values.get(index + 1).copied().flatten(),
            format,
        );
        let seed = edit_seed(&shown).to_string();
        self.editing = Some(Editing {
            index,
            start: g.start,
            format,
            changed: false,
        });
        self.editor.update(cx, |st, cx| {
            st.set_value(seed, window, cx);
            st.focus(window, cx);
            st.select_all(window, cx);
        });
        self.scroll_to(index, cx);
        cx.notify();
    }

    /// Send what was typed to the model; unparsable text leaves the cell as
    /// it was (`dbg.tsx:446`).
    fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.editing.take() else { return };
        if e.changed {
            let text = self.editor.read(cx).value().to_string();
            let addr = e.start + e.index as u32;
            self.act(cx, |d| {
                d.edit_cell(addr, &text);
            });
        }
        cx.notify();
    }

    /// Commit an open cell editor as Enter would. Nothing happens without an
    /// editor; an untouched one closes without changing the cell. The shell
    /// calls this before every request-row action, because kit buttons keep
    /// focus on mouse down, so the editor never blurs (Electron committed on
    /// blur). Focus stays where the caller put it, except that a still-focused
    /// editor hands it to the grid: the editor is no longer drawn, and keys
    /// typed into it would be lost.
    pub fn commit_pending(&mut self, window: &mut Window, cx: &mut Context<GridView>) {
        if self.editing.is_some() {
            self.commit(cx);
            if self.editor.focus_handle(cx).is_focused(window) {
                self.focus_grid(window, cx);
            }
        }
    }

    /// Focus the grid body from code. Only Tab arriving with nothing selected
    /// selects the first cell; an edit closing or a click does not.
    fn focus_grid(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            self.quiet_focus = true;
            window.focus(&self.focus, cx);
        }
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.focus_grid(window, cx);
        cx.notify();
    }

    /// Commit, then edit the cell `delta` cells away.
    fn commit_and_move(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editing else { return };
        self.commit(cx);
        let Some((len, step)) = self.shape(cx) else {
            return;
        };
        let next = nav_target(e.index / step, delta, len.div_ceil(step)) * step;
        self.act(cx, |d| {
            d.select_start(next);
            d.select_end();
        });
        if self.store.read(cx).dbg.cell_locked(next) {
            self.focus_grid(window, cx);
        } else {
            self.begin_edit(next, window, cx);
        }
    }

    /// After any model change: an edit whose cell moved, changed format or got
    /// locked (auto-read started) is dropped.
    fn drop_stale_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editing else { return };
        let d = &self.store.read(cx).dbg;
        let valid = d
            .grid()
            .is_some_and(|g| g.start == e.start && e.index < g.values.len())
            && d.form().data_format == e.format
            && !d.cell_locked(e.index);
        if !valid {
            self.cancel_edit(window, cx);
        }
    }

    // --- Selection and keys ---

    fn scroll_to(&self, index: usize, cx: &App) {
        if let Some((_, step)) = self.shape(cx) {
            let row = index / step / self.cols.max(1);
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// Arrow keys: move the cursor, or with `extend` grow the selection from
    /// its anchor.
    fn navigate(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let Some((len, step)) = self.shape(cx) else {
            return;
        };
        let count = len.div_ceil(step);
        let (anchor, end) = self.store.read(cx).dbg.selection().unwrap_or((0, 0));
        let target = if self.store.read(cx).dbg.selection().is_none() {
            0
        } else {
            nav_target(end / step, delta, count) * step
        };
        self.act(cx, |d| {
            d.select_start(if extend { anchor } else { target });
            d.select_extend(target);
            d.select_end();
        });
        self.scroll_to(target, cx);
    }

    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Never while a text input has focus: only the grid itself.
        if !self.focus.is_focused(window) {
            return;
        }
        let mut text = None;
        self.store.update(cx, |s, cx| {
            s.act(cx, |d| {
                text = d.copy_selection();
                None
            })
        });
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    // --- Mouse ---

    fn mouse_down(
        &mut self,
        index: usize,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A press inside the cell being edited belongs to its text.
        if self.editing.is_some_and(|e| e.index == index) {
            return;
        }
        self.commit(cx);
        self.focus_grid(window, cx);
        let anchor = self.store.read(cx).dbg.selection().map(|(a, _)| a);
        let shift = ev.modifiers.shift;
        self.press = (!shift).then_some(index);
        self.act(cx, |d| match anchor {
            Some(a) if shift => {
                d.select_start(a);
                d.select_extend(index);
            }
            _ => d.select_start(index),
        });
    }

    fn mouse_move(&mut self, index: usize, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !ev.dragging() {
            return;
        }
        let d = &self.store.read(cx).dbg;
        if d.selection().is_some_and(|(_, end)| end != index)
            && !self.editing.is_some_and(|e| e.index == index)
        {
            self.act(cx, |d| d.select_extend(index));
        }
    }

    fn mouse_up_on_cell(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = self.press.take();
        self.act(cx, |d| d.select_end());
        // A click: press and release on the same cell edits it.
        if pressed == Some(index) && self.store.read(cx).dbg.selection() == Some((index, index)) {
            self.begin_edit(index, window, cx);
        }
    }

    fn mouse_up_elsewhere(&mut self, cx: &mut Context<Self>) {
        self.press = None;
        self.act(cx, |d| d.select_end());
    }

    // --- Building ---

    fn render_rows(
        &mut self,
        rows: std::ops::Range<usize>,
        cols: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pal = Palette::new(cx.theme());
        let mono: SharedString = cx.theme().mono_font_family.clone();
        let d = &self.store.read(cx).dbg;
        let Some(g) = d.grid() else { return Vec::new() };
        let format = d.form().data_format;
        let step = step(format);
        let paired = step == 2;
        let count = g.values.len().div_ceil(step);
        let selection = d.selection();
        let (addr_fmt, base) = (d.addr_format(), d.addr_base());

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let mut cells = Vec::with_capacity(cols);
            for col in 0..cols {
                let cell = row * cols + col;
                if cell >= count {
                    break;
                }
                let index = cell * step;
                let addr = g.start as i64 + index as i64;
                let next = g.values.get(index + 1).copied().flatten();
                cells.push(CellView {
                    index,
                    label: address_label(addr, addr_fmt, base, paired),
                    text: format_value(g.values[index], next, format),
                    selected: in_selection(selection, index),
                    editing: self.editing.is_some_and(|e| e.index == index),
                    unpaired: paired && index + 1 >= g.values.len(),
                    pending: (0..step).any(|i| g.edited.contains(&(addr as u32 + i as u32))),
                });
            }
            let filler = cols - cells.len();
            let mut el = h_flex().w_full().h(px(ROW_H)).pb(px(GAP)).gap(px(GAP));
            for c in cells {
                el = el.child(self.render_cell(c, paired, &pal, &mono, cx));
            }
            for _ in 0..filler {
                // Same padding and border as a cell, so the flex shares match.
                el = el.child(
                    div()
                        .flex_1()
                        .min_w(px(60.))
                        .px(px(2.))
                        .border_1()
                        .border_color(gpui_kit::transparent_black()),
                );
            }
            out.push(el.into_any_element());
        }
        out
    }

    fn render_cell(
        &self,
        c: CellView,
        paired: bool,
        pal: &Palette,
        mono: &SharedString,
        cx: &Context<Self>,
    ) -> AnyElement {
        let index = c.index;
        // Selected wins over editing, as in Electron.
        let (bg, border) = if c.selected {
            (pal.selection, pal.selection_border)
        } else if c.editing {
            (pal.background, pal.action)
        } else {
            (pal.cell, pal.border)
        };
        let value_color = if paired { pal.action } else { pal.foreground };
        let size = if paired { 14. } else { 13. };
        let value: AnyElement = if c.editing {
            div()
                .w_full()
                .h(px(19.))
                .px(px(2.))
                .child(
                    Input::new(&self.editor)
                        .appearance(false)
                        .text_color(value_color)
                        .h(px(19.))
                        .text_center(),
                )
                .into_any_element()
        } else {
            div()
                .w_full()
                .h(px(19.))
                .flex()
                .justify_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(c.text)
                .into_any_element()
        };
        let mut cell = v_flex()
            .id(("cell", index))
            .relative()
            .flex_1()
            .min_w(px(60.))
            .h(px(CELL_H))
            .px(px(2.))
            .py(px(4.))
            .items_center()
            .rounded(px(4.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .font_family(mono.clone())
            .child(
                div()
                    .h(px(15.))
                    .mb(px(2.))
                    .text_size(px(10.))
                    .line_height(px(15.))
                    .text_color(if c.selected {
                        pal.selection_foreground
                    } else {
                        pal.faint
                    })
                    .child(c.label),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(size))
                    .line_height(px(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(value_color)
                    .child(value),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.mouse_down(index, ev, window, cx)
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, ev: &MouseMoveEvent, _, cx| this.mouse_move(index, ev, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseUpEvent, window, cx| {
                    this.mouse_up_on_cell(index, window, cx)
                }),
            );
        if c.pending {
            // Not in Electron, which shows only the count in the status strip.
            cell = cell.child(
                div()
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .size(px(5.))
                    .rounded_full()
                    .bg(pal.action),
            );
        }
        if c.unpaired {
            cell = cell.tooltip(|window, cx| {
                Tooltip::new("Unpaired register: use an even count").build(window, cx)
            });
        }
        cell.into_any_element()
    }

    fn render_header(
        &self,
        pal: &Palette,
        mono: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let d = &self.store.read(cx).dbg;
        let write = d.is_write();
        let current = d.form().data_format;
        let source = d.grid().and_then(|g| g.source);

        let mut title = h_flex().items_baseline().child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.foreground)
                .child(if write {
                    "Write Buffer"
                } else {
                    "Data Monitor"
                }),
        );
        if let Some(s) = source {
            title = title.child(
                div()
                    .ml(px(8.))
                    .font_family(mono.clone())
                    .text_size(px(11.))
                    .text_color(pal.muted_foreground)
                    .child(source_label(s.fc, s.at_ms)),
            );
        }
        let mut left = v_flex().child(title);
        if write {
            left = left.child(
                div()
                    .text_size(px(11.))
                    .text_color(pal.muted_foreground)
                    .child("Edit values, then Exec to write. Only edited cells are written."),
            );
        }

        let mut chips = h_flex().gap(px(4.)).flex_shrink_0();
        for (i, f) in DataFormat::ALL.into_iter().enumerate() {
            let on = f == current;
            let ring = pal.selection_border;
            // A transparent border on every chip, so the focus ring and the
            // selected ring do not move the text.
            let chip = div()
                .id(("format", i))
                .track_focus(&self.chip_focus[i])
                .px(px(7.))
                .py(px(3.))
                .rounded(px(4.))
                .border_1()
                .border_color(if on {
                    pal.chip_ring
                } else {
                    gpui_kit::transparent_black()
                })
                .text_size(px(11.))
                .line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .focus_visible(move |s| s.border_color(ring))
                .child(f.as_str());
            let chip = if on {
                chip.bg(pal.chip_on).text_color(pal.action)
            } else {
                let hover = pal.muted;
                chip.text_color(pal.muted_foreground)
                    .hover(move |s| s.bg(hover))
            };
            chips = chips.child(
                chip.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    this.set_format(f, window, cx);
                    // A mouse click hands focus back to the grid so Ctrl+C and
                    // the arrows keep working; the keyboard stays on the chip.
                    if !ev.is_keyboard() {
                        this.focus_grid(window, cx);
                    }
                }))
                .on_key_down(cx.listener(
                    move |this, ev: &KeyDownEvent, window, cx| {
                        let k = &ev.keystroke;
                        if !k.modifiers.modified() && matches!(k.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.set_format(f, window, cx);
                        }
                    },
                )),
            );
        }

        h_flex()
            .flex_shrink_0()
            .justify_between()
            .gap(px(12.))
            .px(px(16.))
            .py(px(8.))
            .border_b_1()
            .border_color(pal.border)
            .child(left)
            .child(chips)
            .into_any_element()
    }

    /// A format chip: an open edit is committed first, as its blur did in
    /// Electron, rather than dropped because the format changed under it.
    fn set_format(&mut self, f: DataFormat, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.commit(cx);
            // Keep focus on the chip if the click moved it there.
            if self.editor.focus_handle(cx).is_focused(window) {
                self.focus_grid(window, cx);
            }
        }
        self.act(cx, |d| d.update(|form| form.data_format = f));
    }

    fn render_empty(pal: &Palette) -> AnyElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .text_color(pal.faint)
            .child(
                div()
                    .mb(px(12.))
                    .text_size(px(32.))
                    .opacity(0.3)
                    .child("\u{229E}"),
            )
            .child(div().text_size(px(13.)).child("No Data Available"))
            .into_any_element()
    }
}

impl Render for GridView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = Palette::new(cx.theme());
        let mono: SharedString = cx.theme().mono_font_family.clone();
        let header = self.render_header(&pal, &mono, cx);

        let d = &self.store.read(cx).dbg;
        let shape = d.grid().map(|g| (g.values.len(), d.form().data_format));

        let body: AnyElement = match shape {
            None => Self::render_empty(&pal),
            Some((len, format)) => {
                let measured = self.body_width.get();
                let width = if measured > 0.0 {
                    measured
                } else {
                    f32::from(window.viewport_size().width) - OUTSIDE
                } - 2.0 * PAD;
                let min = if matches!(format, DataFormat::Bin) || format.is_32bit() {
                    MIN_WIDE
                } else {
                    MIN_NARROW
                };
                let cols = columns(width, min);
                self.cols = cols;
                let rows = len.div_ceil(step(format)).div_ceil(cols);
                let entity = cx.entity();
                let body_width = self.body_width.clone();
                div()
                    .relative()
                    .size_full()
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let w = f32::from(bounds.size.width);
                                if (w - body_width.get()).abs() > 0.5 {
                                    body_width.set(w);
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(
                        uniform_list("register-grid", rows, move |range, _, cx| {
                            entity.update(cx, |this, cx| this.render_rows(range, cols, cx))
                        })
                        .track_scroll(&self.scroll)
                        .size_full()
                        .px(px(PAD))
                        .pt(px(PAD))
                        .pb(px(PAD - GAP)),
                    )
                    .child(
                        Scrollbar::vertical(&self.scroll)
                            // Always, like Electron's native bar: a row cut by
                            // the panel edge must read as "scroll for more".
                            .mode(ScrollbarMode::Always),
                    )
                    .into_any_element()
            }
        };

        super::card(cx)
            .size_full()
            .text_color(pal.foreground)
            .child(header)
            .child(
                div()
                    .id("grid-body")
                    .key_context(CONTEXT)
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h_0()
                    .on_action(
                        cx.listener(|this, _: &MoveLeft, _, cx| this.navigate(-1, false, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &MoveRight, _, cx| this.navigate(1, false, cx)),
                    )
                    .on_action(cx.listener(|this, _: &MoveUp, _, cx| {
                        let c = this.cols as isize;
                        this.navigate(-c, false, cx)
                    }))
                    .on_action(cx.listener(|this, _: &MoveDown, _, cx| {
                        let c = this.cols as isize;
                        this.navigate(c, false, cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &ExtendLeft, _, cx| this.navigate(-1, true, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &ExtendRight, _, cx| this.navigate(1, true, cx)),
                    )
                    .on_action(cx.listener(|this, _: &ExtendUp, _, cx| {
                        let c = this.cols as isize;
                        this.navigate(-c, true, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ExtendDown, _, cx| {
                        let c = this.cols as isize;
                        this.navigate(c, true, cx)
                    }))
                    .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                        if let Some((len, step)) = this.shape(cx)
                            && len > 0
                        {
                            let last = (len - 1) / step * step;
                            this.act(cx, |d| {
                                d.select_start(0);
                                d.select_extend(last);
                                d.select_end();
                            });
                        }
                    }))
                    .on_action(cx.listener(|this, _: &StartEdit, window, cx| {
                        if let Some((_, end)) = this.store.read(cx).dbg.selection() {
                            this.begin_edit(end, window, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &CopyCells, window, cx| this.copy(window, cx)))
                    .on_action(
                        cx.listener(|this, _: &NextCell, w, cx| this.commit_and_move(1, w, cx)),
                    )
                    .on_action(
                        cx.listener(|this, _: &PrevCell, w, cx| this.commit_and_move(-1, w, cx)),
                    )
                    .on_action(cx.listener(|this, _: &CellUp, w, cx| {
                        let c = this.cols as isize;
                        this.commit_and_move(-c, w, cx)
                    }))
                    .on_action(cx.listener(|this, _: &CellDown, w, cx| {
                        let c = this.cols as isize;
                        this.commit_and_move(c, w, cx)
                    }))
                    .on_action(cx.listener(|this, _: &CommitEdit, window, cx| {
                        this.commit(cx);
                        this.focus_grid(window, cx);
                    }))
                    .on_action(
                        cx.listener(|this, _: &CancelEdit, window, cx| {
                            this.cancel_edit(window, cx)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, cx| this.mouse_up_elsewhere(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, cx| this.mouse_up_elsewhere(cx)),
                    )
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_auto_fill() {
        // floor((w + 8) / (min + 8)), never zero.
        assert_eq!(columns(1206.0, MIN_NARROW), 15);
        assert_eq!(columns(1206.0, MIN_WIDE), 8);
        assert_eq!(columns(70.0, MIN_NARROW), 1);
        assert_eq!(columns(147.0, MIN_NARROW), 1);
        assert_eq!(columns(148.0, MIN_NARROW), 2);
        assert_eq!(columns(0.0, MIN_NARROW), 1);
        assert_eq!(columns(-5.0, MIN_WIDE), 1);
        assert_eq!(columns(f32::NAN, MIN_WIDE), 1);
    }

    #[test]
    fn step_is_two_for_32bit() {
        assert_eq!(step(DataFormat::Uint32), 2);
        assert_eq!(step(DataFormat::Float), 2);
        for f in [
            DataFormat::Bin,
            DataFormat::Hex,
            DataFormat::Uint16,
            DataFormat::Sint16,
            DataFormat::Ascii,
        ] {
            assert_eq!(step(f), 1);
        }
    }

    #[test]
    fn address_labels() {
        assert_eq!(address_label(0, AddressFormat::Dec, 0, false), "0");
        assert_eq!(address_label(10, AddressFormat::Dec, 1, false), "11");
        assert_eq!(address_label(0x10, AddressFormat::Hex, 0, false), "0010");
        // Pairs keep the last two characters of the second address.
        assert_eq!(address_label(0x10, AddressFormat::Hex, 0, true), "0010-11");
        assert_eq!(address_label(0xFF, AddressFormat::Hex, 0, true), "00FF-00");
        assert_eq!(address_label(8, AddressFormat::Dec, 0, true), "8-9");
        assert_eq!(address_label(9, AddressFormat::Dec, 0, true), "9-10");
        assert_eq!(address_label(98, AddressFormat::Dec, 1, true), "99-00");
    }

    #[test]
    fn navigation_clamps() {
        assert_eq!(nav_target(0, -1, 10), 0);
        assert_eq!(nav_target(5, 1, 10), 6);
        assert_eq!(nav_target(9, 1, 10), 9);
        // Rows: Up from the first row and Down past the last stay put.
        assert_eq!(nav_target(3, -15, 10), 3);
        assert_eq!(nav_target(3, 15, 10), 3);
        assert_eq!(nav_target(20, 15, 30), 20);
        assert_eq!(nav_target(20, -15, 30), 5);
        assert_eq!(nav_target(12, 15, 30), 27);
        assert_eq!(nav_target(0, 1, 0), 0);
    }

    #[test]
    fn selection_is_inclusive_either_way() {
        assert!(!in_selection(None, 0));
        assert!(in_selection(Some((2, 5)), 2));
        assert!(in_selection(Some((2, 5)), 5));
        assert!(in_selection(Some((5, 2)), 3));
        assert!(!in_selection(Some((5, 2)), 6));
        assert!(!in_selection(Some((5, 2)), 1));
    }

    #[test]
    fn unread_cells_edit_from_empty() {
        assert_eq!(edit_seed(UNREAD), "");
        assert_eq!(edit_seed("0x00FF"), "0x00FF");
        assert_eq!(edit_seed("0"), "0");
    }
}
