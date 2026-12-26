//! Whole account pills and the width they take in the status bar.

use super::usage::{self, Standing, Usage};
use crate::kit::{self, Gel, Tipped};
use crate::scale::u;
use crate::selector::Selector;
use crate::term::paste::Provider;
use crate::theme::Palette;
use gpui::{Div, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString, Stateful, Styled, div};

/// One cell of the window's font at 100%, rounded up for width budgets.
pub(super) const CELL: f32 = 7.1;
pub(super) const GAP: f32 = 5.;
const METER: f32 = 38.;
const DOT: f32 = 7.;
/// A capsule's padding on each side.
const PAD: f32 = 9.;
const NAME_MAX: f32 = 126.;

fn text_width(text: &str) -> f32 {
    text.chars().count() as f32 * CELL
}

pub(super) fn overflow_label(hidden: usize) -> String {
    format!("+{hidden}")
}

pub(super) fn overflow_width(hidden: usize) -> f32 {
    text_width(&overflow_label(hidden)) + 2. * PAD
}

/// Fit an ordered prefix of whole pills, leaving room for a count if there
/// are any more. An empty prefix still leaves all accounts under the count.
pub(super) fn visible(widths: &[f32], room: f32) -> usize {
    let mut row = 0.;
    for (i, width) in widths.iter().enumerate() {
        row += width + if i == 0 { 0. } else { GAP };
        let hidden = widths.len() - i - 1;
        let overflow = if hidden > 0 { GAP + overflow_width(hidden) } else { 0. };
        if row + overflow > room {
            return i;
        }
    }
    widths.len()
}

pub(super) struct Reading<'a> {
    account: &'a Usage,
    blocked: bool,
    percent: Option<i64>,
    reset: Option<String>,
    /// A word beside the meter: its usage was refused, so the figure is old
    /// or there is none.
    note: Option<&'static str>,
}

impl<'a> Reading<'a> {
    pub(super) fn new(account: &'a Usage, blocked: bool, now: u64) -> Self {
        let window = account.meter_window();
        let refused = account.refused;
        Self {
            account,
            blocked,
            percent: window.map(usage::percent),
            // Not beside "old", where the two would read as one: "5d old".
            reset: window.filter(|_| !refused).and_then(|w| w.reset_at.as_deref()).map(|at| usage::fmt_reset(Some(at), now)),
            note: refused.then_some(if window.is_some() { "old" } else { "refused" }),
        }
    }

    fn name_width(&self) -> f32 {
        (text_width(&self.account.name) + 2.).clamp(20., NAME_MAX)
    }

    pub(super) fn width(&self) -> f32 {
        let mut width = 2. * PAD + DOT + GAP + self.name_width();
        if let Some(percent) = self.percent {
            width += 2. * GAP + METER + text_width(&format!("{percent}%"));
        }
        if let Some(reset) = &self.reset {
            width += GAP + text_width(reset);
        }
        if let Some(note) = self.note {
            width += GAP + text_width(note);
        }
        width
    }

    fn tooltip(&self, target: Option<&str>, now: u64) -> Vec<SharedString> {
        let a = self.account;
        let provider = match a.provider {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
        };
        let status = if a.signed_out() {
            "signed out"
        } else if a.signed_in {
            "signed in"
        } else if a.sync == Standing::Loading {
            "loading"
        } else {
            "usage unavailable"
        };
        let prefix = target.map(|name| format!("{name} · ")).unwrap_or_default();
        let mut lines = vec![format!("{prefix}{} · {provider} · {status}", a.name).into()];
        if self.blocked {
            lines.push("Agents may not use this account.".into());
        }
        if let Some((said, _)) = a.refusal() {
            lines.push(said.into());
            lines.push("Refresh on its Accounts page asks again.".into());
        }
        if a.signed_in {
            lines.extend(a.windows.iter().map(|w| {
                let pct = usage::percent(w);
                let reset =
                    w.reset_at.as_deref().and_then(|at| usage::reset_detail(at, now)).map_or_else(String::new, |s| format!(" · {s}"));
                SharedString::from(format!("{} · {pct}%{reset}", w.label))
            }));
        }
        lines
    }

    pub(super) fn pill(&self, p: &Palette, target: Option<&str>, now: u64, tips: bool, index: usize) -> Stateful<Div> {
        let a = self.account;
        let mut gel = match a.provider {
            Provider::Claude => Gel::claude(p),
            Provider::Codex => Gel::codex(p),
        };
        let dot = if a.signed_out() {
            gel = gel.muted();
            kit::hollow_dot(gel.text, DOT)
        } else {
            let fill = if self.blocked {
                p.error
            } else if self.note.is_some() {
                p.attention
            } else if a.signed_in {
                p.ok
            } else {
                p.well
            };
            kit::dot_on_gel(fill, DOT)
        };
        let row = div()
            .flex()
            .items_center()
            .gap(u(GAP))
            .child(dot)
            .child(div().w(u(self.name_width())).flex_none().truncate().child(SharedString::from(a.name.clone())))
            .children(self.percent.map(|percent| {
                div().flex_none().flex().w(u(METER)).child(kit::account_meter(p, percent as f32 / 100., meter_color(p, percent)))
            }))
            .children(self.percent.map(|percent| {
                let label = format!("{percent}%");
                div().w(u(text_width(&label))).flex_none().child(label)
            }))
            .children(
                self.reset
                    .iter()
                    .map(|reset| div().w(u(text_width(reset))).flex_none().font_weight(FontWeight::NORMAL).child(reset.clone())),
            )
            .children(self.note.map(|note| div().w(u(text_width(note))).flex_none().font_weight(FontWeight::NORMAL).child(note)));
        kit::capsule_gel(gel, true, row)
            .w(u(self.width()))
            .id(("status-account", index))
            .selector(move || format!("status-account-{index}"))
            .tip(tips, p, self.tooltip(target, now))
    }
}

fn meter_color(p: &Palette, percent: i64) -> Hsla {
    if percent >= 90 {
        p.error
    } else if percent >= 70 {
        p.attention
    } else {
        p.ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_changes_the_whole_pill_prefix_and_reserves_the_count() {
        let widths = [120., 150., 90.];
        assert_eq!(visible(&widths, 370.), 3);
        assert_eq!(visible(&widths, 369.), 2);
        assert_eq!(visible(&widths, 275.), 1);
        assert_eq!(visible(&widths, 120.), 0);
        assert_eq!(visible(&[], 0.), 0);
    }
}
