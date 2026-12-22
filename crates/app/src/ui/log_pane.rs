//! TX/RX frame log pane: a collapsible, filterable, virtualised list.
//!
//! A port of the Electron build's `components/LogPane.tsx`. The view's root
//! element sizes itself (a header strip when collapsed, `flex_1` when
//! expanded), so the parent adds the entity as a child with no wrapper.
//!
//! The rows wrap long frames, so they are not of one height: the list is
//! gpui's `list`, which virtualises variable heights and follows the tail
//! until the reader scrolls up.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Colorize as _, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Entity, FollowMode, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, ListAlignment, ListState, ParentElement as _, Render,
    SharedString, Styled as _, StyledText, Subscription, Task, Window, div, list,
    prelude::FluentBuilder as _, px,
};

use crate::model::debugger::{LogEntry, LogKind, LogLevel};
use crate::store::Store;

/// Collapsed height: the 36 px header plus the top and bottom borders.
const COLLAPSED_HEIGHT: f32 = 38.;
/// How long the copy button shows its tick.
const COPIED_FOR: Duration = Duration::from_millis(1200);

const KINDS: [LogKind; 3] = [LogKind::Sys, LogKind::Tx, LogKind::Rx];

fn kind_index(kind: LogKind) -> usize {
    match kind {
        LogKind::Sys => 0,
        LogKind::Tx => 1,
        LogKind::Rx => 2,
    }
}

fn kind_label(kind: LogKind) -> &'static str {
    match kind {
        LogKind::Sys => "SYS",
        LogKind::Tx => "TX",
        LogKind::Rx => "RX",
    }
}

/// What the copy button puts on the clipboard: one tab-separated line per row.
fn copy_text<'a>(entries: impl Iterator<Item = &'a LogEntry>) -> String {
    entries
        .map(|e| {
            let mut line = format!("{}\t{}\t{}", e.time, kind_label(e.kind), e.msg);
            if let Some(detail) = e.detail.as_deref().filter(|d| !d.is_empty()) {
                line.push('\t');
                line.push_str(detail);
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A row's message with its detail after it, and where the detail sits.
fn row_text(msg: &str, detail: Option<&str>) -> (String, Option<Range<usize>>) {
    match detail.filter(|d| !d.is_empty()) {
        Some(detail) => {
            let text = format!("{msg}  {detail}");
            let range = text.len() - detail.len()..text.len();
            (text, Some(range))
        }
        None => (msg.to_string(), None),
    }
}

/// How to turn the listed ids `old` into `new` when rows only left the front
/// and arrived at the back: `(dropped, added)`. `None` = anything else. Ids
/// increase along both slices.
fn splice_plan(old: &[u64], new: &[u64]) -> Option<(usize, usize)> {
    let dropped = old.partition_point(|id| new.first().is_none_or(|first| id < first));
    let kept = &old[dropped..];
    (new.len() >= kept.len() && new[..kept.len()] == *kept)
        .then(|| (dropped, new.len() - kept.len()))
}

pub struct LogPane {
    store: Entity<Store>,
    /// Starts collapsed on every launch.
    expanded: bool,
    /// Directions filtered out, indexed by [`kind_index`].
    hidden: [bool; 3],
    /// Ids of the rows that pass the filter, oldest first.
    rows: Rc<Vec<u64>>,
    list: ListState,
    copied: bool,
    copied_reset: Option<Task<()>>,
    _store_changed: Subscription,
}

impl LogPane {
    pub fn new(store: Entity<Store>, _window: &mut Window, cx: &mut Context<LogPane>) -> LogPane {
        let changed = cx.observe(&store, |this: &mut Self, _, cx| {
            this.sync(cx);
            cx.notify();
        });
        let list = ListState::new(0, ListAlignment::Top, px(200.));
        list.set_follow_mode(FollowMode::Tail);
        let mut pane = LogPane {
            store,
            expanded: false,
            hidden: [false; 3],
            rows: Rc::default(),
            list,
            copied: false,
            copied_reset: None,
            _store_changed: changed,
        };
        pane.sync(cx);
        pane
    }

    fn shows(&self, entry: &LogEntry) -> bool {
        !self.hidden[kind_index(entry.kind)]
    }

    /// Bring the list in line with the model's log and the filter.
    fn sync(&mut self, cx: &App) {
        let new: Vec<u64> = self
            .store
            .read(cx)
            .dbg
            .log()
            .entries()
            .iter()
            .filter(|e| self.shows(e))
            .map(|e| e.id)
            .collect();
        if *self.rows == new {
            return;
        }
        match splice_plan(&self.rows, &new) {
            Some((dropped, added)) => {
                self.list.splice(0..dropped, 0);
                let end = self.list.item_count();
                self.list.splice(end..end, added);
            }
            None => self.list.reset(new.len()),
        }
        self.rows = Rc::new(new);
    }

    fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        if self.expanded {
            self.list.set_follow_mode(FollowMode::Tail);
        }
        cx.notify();
    }

    fn toggle_kind(&mut self, kind: LogKind, cx: &mut Context<Self>) {
        let i = kind_index(kind);
        self.hidden[i] = !self.hidden[i];
        self.sync(cx);
        self.list.set_follow_mode(FollowMode::Tail);
        cx.notify();
    }

    /// Copies what the filter shows, not the whole buffer.
    fn copy(&mut self, cx: &mut Context<Self>) {
        let log = self.store.read(cx).dbg.log();
        let text = copy_text(log.entries().iter().filter(|e| self.shows(e)));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied = true;
        self.copied_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            // The view may be gone, in which case there is nothing to reset.
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The newest row that passes the filter.
    fn newest<'a>(&self, cx: &'a App) -> Option<&'a LogEntry> {
        self.store
            .read(cx)
            .dbg
            .log()
            .entries()
            .iter()
            .rev()
            .find(|e| self.shows(e))
    }

    /// "LOGS", plus the newest entry while collapsed; a click toggles the pane.
    fn title(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let newest = (!self.expanded).then(|| self.newest(cx)).flatten();
        let tooltip = newest.map(|e| match e.detail.as_deref() {
            Some(detail) if !detail.is_empty() => format!("{}: {detail}", e.msg),
            _ => e.msg.clone(),
        });
        let tone = match newest {
            Some(e) if e.level == LogLevel::Error => theme.danger,
            _ => theme.muted_foreground,
        };
        let latest = newest.map(|e| SharedString::from(e.msg.clone()));
        Button::new("log-title")
            .ghost()
            .flex_1()
            .min_w_0()
            .h_full()
            .px_0()
            .accessibility_label("Logs")
            .aria_expanded(self.expanded)
            .when_some(tooltip, |this, tooltip| this.tooltip(tooltip))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_expanded(cx)))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .text_size(px(11.))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::BOLD)
                            .child("LOGS"),
                    )
                    .when_some(latest, |this, latest| {
                        this.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(tone)
                                .child(latest),
                        )
                    }),
            )
    }

    /// Filter chips, copy, Show Raw and Clear: shown while expanded.
    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let show_raw = self.store.read(cx).dbg.show_raw_log;
        let theme = cx.theme();
        let separator = theme.border;
        let off = theme.muted_foreground.opacity(0.6);
        let chips: Vec<Button> = KINDS
            .into_iter()
            .map(|kind| {
                let on = !self.hidden[kind_index(kind)];
                let name = kind_label(kind);
                Button::new(SharedString::from(format!("log-filter-{name}")))
                    .ghost()
                    .small()
                    .h_7()
                    .px_1p5()
                    .label(name)
                    .tooltip(format!("{} {name}", if on { "Hide" } else { "Show" }))
                    .accessibility_label(format!("Show {name} entries"))
                    .toggled(on)
                    .font_family(theme.mono_font_family.clone())
                    .font_weight(FontWeight::BOLD)
                    .text_color(if on { kind_color(kind, cx) } else { off })
                    .when(!on, |this| this.line_through())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_kind(kind, cx)))
            })
            .collect();
        h_flex()
            .flex_none()
            .gap_1()
            .child(h_flex().gap_0p5().mr_1().children(chips))
            .child(
                Button::new("log-copy")
                    .ghost()
                    .small()
                    .size_7()
                    .icon(if self.copied {
                        IconName::Check
                    } else {
                        IconName::Copy
                    })
                    .tooltip(if self.copied {
                        "Copied"
                    } else {
                        "Copy visible log"
                    })
                    .accessibility_label("Copy visible log")
                    .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
            )
            .child(div().w(px(1.)).h_4().mx_0p5().bg(separator))
            .child(
                div().px_2().text_size(px(11.)).child(
                    Checkbox::new("log-show-raw")
                        .small()
                        .label("Show Raw")
                        .checked(show_raw)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let checked = *checked;
                            this.store.update(cx, |store, cx| {
                                store.act(cx, |dbg| {
                                    dbg.show_raw_log = checked;
                                    None
                                });
                            });
                        })),
                ),
            )
            .child(
                Button::new("log-clear")
                    .ghost()
                    .small()
                    .h_7()
                    .label("Clear")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |store, cx| {
                            store.act(cx, |dbg| {
                                dbg.clear_log();
                                None
                            });
                        });
                    })),
            )
            .child(div().w(px(1.)).h_4().mx_0p5().bg(separator))
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let total = self.store.read(cx).dbg.log().entries().len();
        let body = v_flex()
            .flex_1()
            .min_h_0()
            .py_2()
            .text_xs()
            .font_family(theme.mono_font_family.clone());
        if self.rows.is_empty() {
            return body
                .px_3()
                .text_color(theme.muted_foreground)
                .when(total > 0, |this| {
                    this.child(format!("All {total} entries hidden by the filter."))
                })
                .into_any_element();
        }
        let store = self.store.clone();
        let rows = self.rows.clone();
        body.relative()
            .child(
                list(self.list.clone(), move |ix, _, cx| {
                    let log = store.read(cx).dbg.log();
                    // Ids are consecutive within the buffer.
                    let entry = rows.get(ix).and_then(|id| {
                        let first = log.entries().front()?.id;
                        log.entries()
                            .get(usize::try_from(id.checked_sub(first)?).ok()?)
                    });
                    match entry {
                        Some(entry) => row(entry, cx),
                        None => div().into_any_element(),
                    }
                })
                .size_full(),
            )
            .vertical_scrollbar(&self.list)
            .into_any_element()
    }
}

/// The direction tag's colour. The theme's `warning` and `success` are too
/// pale for small text on a light background, so the light theme darkens them.
fn kind_color(kind: LogKind, cx: &App) -> Hsla {
    let theme = cx.theme();
    let darken = if theme.mode.is_dark() { 0. } else { 0.3 };
    match kind {
        LogKind::Sys => theme.foreground,
        LogKind::Tx => theme.warning.darken(darken),
        LogKind::Rx => theme.success.darken(darken),
    }
}

fn row(entry: &LogEntry, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let error = entry.level == LogLevel::Error;
    let (text, detail) = row_text(&entry.msg, entry.detail.as_deref());
    let detail_color = if error {
        theme.danger.opacity(0.8)
    } else {
        theme.muted_foreground.opacity(0.75)
    };
    let highlights = detail.map(|range| {
        let style = HighlightStyle {
            color: Some(detail_color),
            ..Default::default()
        };
        (range, style)
    });
    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .px_3()
        .pb_1()
        .child(
            div()
                .flex_none()
                .w(px(88.))
                .text_color(theme.muted_foreground.opacity(0.75))
                .child(entry.time.clone()),
        )
        .child(
            div()
                .flex_none()
                .w(px(24.))
                .font_weight(FontWeight::BOLD)
                .text_color(if error {
                    theme.danger
                } else {
                    kind_color(entry.kind, cx)
                })
                .child(kind_label(entry.kind)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(if error {
                    theme.danger
                } else {
                    theme.muted_foreground
                })
                .child(StyledText::new(text).with_highlights(highlights)),
        )
        .into_any_element()
}

impl Render for LogPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.title(cx).into_any_element();
        let tools = self.expanded.then(|| self.tools(cx).into_any_element());
        let body = self.expanded.then(|| self.body(cx));
        let theme = cx.theme();
        v_flex()
            .id("log-pane")
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .map(|this| {
                if self.expanded {
                    this.flex_1().min_h_0()
                } else {
                    this.flex_none().h(px(COLLAPSED_HEIGHT))
                }
            })
            .child(
                h_flex()
                    .flex_none()
                    .h(px(36.))
                    .justify_between()
                    .gap_3()
                    .pl_3()
                    .pr_1()
                    .bg(theme.muted)
                    .when(self.expanded, |this| {
                        this.border_b_1().border_color(theme.border)
                    })
                    .child(title)
                    .child(
                        h_flex().flex_none().gap_1().children(tools).child(
                            Button::new("log-toggle")
                                .ghost()
                                .small()
                                .size_7()
                                .icon(if self.expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronUp
                                })
                                .accessibility_label(if self.expanded {
                                    "Collapse log pane"
                                } else {
                                    "Expand log pane"
                                })
                                .aria_expanded(self.expanded)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_expanded(cx))),
                        ),
                    ),
            )
            .children(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u64, kind: LogKind, msg: &str, detail: Option<&str>) -> LogEntry {
        LogEntry {
            id,
            time: "01:02:03.004".into(),
            kind,
            level: LogLevel::Info,
            msg: msg.into(),
            detail: detail.map(Into::into),
        }
    }

    #[test]
    fn copy_is_tab_separated_with_the_detail_only_when_present() {
        let rows = [
            entry(1, LogKind::Sys, "Read Error", Some("timeout")),
            entry(2, LogKind::Tx, "01 03", None),
            entry(3, LogKind::Rx, "01", Some("")),
        ];
        assert_eq!(
            copy_text(rows.iter()),
            "01:02:03.004\tSYS\tRead Error\ttimeout\n\
             01:02:03.004\tTX\t01 03\n\
             01:02:03.004\tRX\t01"
        );
    }

    #[test]
    fn row_text_marks_the_detail() {
        let (text, range) = row_text("Read Error", Some("timeout"));
        assert_eq!(&text[range.unwrap()], "timeout");
        assert_eq!(row_text("ok", None), ("ok".to_string(), None));
        assert_eq!(row_text("ok", Some("")), ("ok".to_string(), None));
    }

    #[test]
    fn splice_plan_follows_a_capped_log() {
        assert_eq!(splice_plan(&[], &[1, 2]), Some((0, 2)));
        assert_eq!(splice_plan(&[1, 2, 3], &[1, 2, 3, 4]), Some((0, 1)));
        assert_eq!(splice_plan(&[1, 2, 3], &[2, 3, 4]), Some((1, 1)));
        // Cleared, then new rows: every old one is dropped.
        assert_eq!(splice_plan(&[1, 2], &[5]), Some((2, 1)));
        assert_eq!(splice_plan(&[1, 2], &[]), Some((2, 0)));
        // A filter change inserts or removes rows in the middle.
        assert_eq!(splice_plan(&[1, 3], &[1, 2, 3]), None);
        assert_eq!(splice_plan(&[1, 2, 3], &[1, 3]), None);
    }
}
