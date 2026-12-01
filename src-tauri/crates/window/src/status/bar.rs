//! The status bar, the full width of the window at its foot: what the chats
//! are doing, every account at a glance with its usage meters, the update,
//! the CLIs' downloads, the power rule, and the way into Settings.
//!
//! Static: it redraws when what it shows changed, nothing else; the one
//! number that counts down (the power rule's) is the model's one-second
//! clock, which runs only while a countdown does. The accounts give up detail
//! a step at a time as the window narrows (usage.rs `Fit`); the other fields
//! never shrink. A panel (the power rule, the update's confirmation) opens
//! upward from the bar, over the board, and closes on Esc or a click away.

use super::dto::CliStatus;
use super::power::{self, Kind};
use super::updates::{self, Tone, Update};
use super::usage::{self, CELL, Fit, METER_W, Usage};
use super::vitals::{self, Arm, Popover, Vitals};
use crate::models::Models;
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::theme::Palette;
use crate::title_bar::NARROW_BELOW;
use crate::widgets::{bar, button, cast, gloss, lifted, shine, sunk, tag, toggle};
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, MouseDownEvent, ParentElement, Pixels, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, deferred, div,
};

/// Its height at the window's scale: the view is cached at this size
/// (root.rs).
pub fn height() -> Pixels {
    u(28.)
}
/// The width of a panel opened from the bar.
const PANEL_W: f32 = 420.;

pub struct StatusBar {
    models: Models,
    vitals: Entity<Vitals>,
    /// Times rendered, for the tests that hold renders to what changed.
    pub(crate) renders: usize,
    /// The list of what a narrow window leaves out of the bar is open.
    more: bool,
}

impl StatusBar {
    pub fn new(models: Models, cx: &mut Context<Self>) -> StatusBar {
        cx.observe(&models.shell, |_, _, cx| cx.notify()).detach();
        let vitals = models.status.clone();
        cx.observe(&vitals, |_, _, cx| cx.notify()).detach();
        StatusBar { models, vitals, renders: 0, more: false }
    }

    /// Closes the panel: Esc, or a click away. True when one was open.
    pub fn close_panel(&mut self, cx: &mut Context<Self>) -> bool {
        if std::mem::take(&mut self.more) {
            cx.notify();
            return true;
        }
        self.vitals.update(cx, |v, cx| v.close_popover(cx))
    }

    /// The list of what the bar leaves out opened, as its button opens it
    /// (the shots').
    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn open_more(&mut self, cx: &mut Context<Self>) {
        self.more = true;
        cx.notify();
    }
}

/// A field of the bar: sunken for a reading, raised (glossy, lifted) for
/// what a click does, and where it is loud a capsule in `fill`, a status
/// fill with its text, under the glass.
fn field(p: &Palette, raised: bool, fill: Option<(Hsla, Hsla)>, content: impl IntoElement) -> Div {
    let (bg, fg) = fill.unwrap_or((p.surface, p.text_dim));
    let base = div()
        .relative()
        .flex()
        .items_center()
        .gap(u(5.))
        .px(u(7.))
        .h(u(20.))
        .border_1()
        .border_color(p.frame)
        .text_color(fg)
        .whitespace_nowrap();
    let base = match (fill.is_some(), raised) {
        (true, _) => base.rounded_full().bg(gloss(bg)).font_weight(FontWeight::BOLD).child(shine(p, true, u(9.))),
        (false, true) => base.rounded(u(4.)).bg(gloss(bg)).shadow(lifted()).child(shine(p, false, u(3.))),
        (false, false) => base.rounded(u(4.)).bg(bg).shadow(sunk()),
    };
    let base = if raised && fill.is_some() { base.shadow(lifted()) } else { base };
    let base = if raised { base.child(crate::glow::glow(if fill.is_some() { u(10.) } else { u(4.) })) } else { base };
    base.child(div().relative().flex().items_center().gap(u(5.)).child(content))
}

/// A small framed dot: a status.
fn dot(p: &Palette, fill: Hsla) -> Div {
    div().flex_none().w(u(8.)).h(u(8.)).rounded_full().bg(gloss(fill)).border_1().border_color(p.frame)
}

/// How full a window is, as a fill: green, then yellow, then red.
fn limit_fill(p: &Palette, used: f64) -> Hsla {
    if used >= 0.85 {
        p.error
    } else if used >= 0.6 {
        p.attention
    } else {
        p.ok
    }
}

/// A window's meter: a sunken track, filled in proportion.
fn meter(p: &Palette, used: f64) -> Div {
    let fill = (METER_W - 2.) * used.clamp(0., 1.) as f32;
    div()
        .flex_none()
        .w(u(METER_W))
        .h(u(8.))
        .rounded_full()
        .bg(p.well)
        .border_1()
        .border_color(p.frame)
        .child(div().h_full().w(u(fill)).rounded_full().bg(gloss(limit_fill(p, used))))
}

fn provider_tag(provider: crate::term::paste::Provider) -> &'static str {
    match provider {
        crate::term::paste::Provider::Claude => "CC",
        crate::term::paste::Provider::Codex => "CX",
    }
}

/// A CLI's chip, while its pass downloads or has failed: `compact`, its tag
/// and the number or the word alone, where the bar has no room for more.
fn cli_text(cli: &CliStatus, compact: bool) -> Option<String> {
    let tag = provider_tag(cli.provider?);
    match (cli.phase.as_str(), compact) {
        ("downloading", _) => {
            let pct = updates::percent(cli.got, cli.total).map_or("…".to_owned(), |n| format!("{n}%"));
            Some(if compact { format!("{tag} {pct}") } else { format!("{tag} download {pct}") })
        }
        ("error", false) => Some(format!("{tag} update failed")),
        ("error", true) => Some(format!("{tag} failed")),
        _ => None,
    }
}

/// The least the accounts' field is left before the CLIs' chips say less.
const ACCOUNTS_MIN: f32 = 160.;

/// The three counts' words, in full and for a narrow window (title_bar.rs
/// `NARROW_BELOW`), where the bar says them in fewer and gathers the update's
/// and the CLIs' chips under a "..." button, so that its other controls stay
/// in reach on the small screens the window is run on and the accounts keep a
/// field to show in.
fn count_words(narrow: bool) -> [&'static str; 3] {
    if narrow { ["work", "wait", "bg"] } else { ["working", "waiting", "background"] }
}

/// One account as the bar shows it: a dot, its provider, its name, and its
/// windows as far as `fit` leaves room for.
fn glance(p: &Palette, a: &Usage, fit: Fit, now_ms: u64) -> Div {
    let loading = a.sync == usage::Standing::Loading && !a.have_usage;
    let dot_fill = if loading {
        p.well
    } else if a.signed_out() || a.worst() >= 0.85 {
        p.error
    } else if a.have_usage {
        p.ok
    } else {
        p.well
    };
    let row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(4.))
        .child(dot(p, dot_fill))
        .child(tag(p, None, provider_tag(a.provider)))
        .child(div().font_weight(FontWeight::BOLD).text_color(p.text).child(SharedString::from(a.name.clone())));
    // Signed-in is only known once an answer is in: until then the account
    // is loading, not signed out, and an ask that failed says nothing of it.
    if loading {
        return row.child(div().text_color(p.text_dim).child("…"));
    }
    if a.signed_out() {
        return row.child(div().text_color(p.text).font_weight(FontWeight::BOLD).child("signed out"));
    }
    let windows = usage::shown(a, fit);
    if windows.is_empty() {
        return row.child(div().text_color(p.text_dim).child("—"));
    }
    let mut row = row;
    for w in windows {
        let mut one = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .pl(u(4.))
            .child(div().text_color(p.text_dim).child(SharedString::from(w.short.clone())));
        if fit < Fit::NoMeter {
            one = one.child(meter(p, w.used));
        }
        let pct = div().text_color(p.text).child(usage::percent(w));
        one = one.child(if w.used >= 0.85 { pct.font_weight(FontWeight::BOLD) } else { pct });
        if fit == Fit::Full && w.reset_at.is_some() {
            one = one.child(div().text_color(p.text_dim).child(usage::fmt_reset(w.reset_at.as_deref(), now_ms)));
        }
        row = row.child(one);
    }
    row
}

/// About how wide a chip with `text` is, in pixels.
fn chip_w(text: &str) -> f32 {
    text.chars().count() as f32 * CELL + 16.
}

impl Render for StatusBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let p = self.models.shell.read(cx).palette();
        let v = self.vitals.read(cx);
        let counts = v.counts();
        let now = v.now_ms();
        let seams = self.models.workspace.read(cx).seams.clone();
        let vitals = self.vitals.clone();
        let ws = self.models.workspace.clone();
        // At 100%, as every width the bar adds up is (scale.rs `width`).
        let width = scale::width(window);
        let narrow = width < NARROW_BELOW;
        let words = count_words(narrow);

        // The three counts: filled while there is something, a plain reading
        // while there is not.
        // A count is always a capsule: its status's color, gray at nought.
        let loud = |n: usize, fill: Hsla| Some(if n > 0 { (fill, p.on_status) } else { (p.surface, p.text_dim) });
        let working = field(&p, false, loud(counts.working, p.ok), format!("{} {}", counts.working, words[0]));
        let waiting = {
            let ws = ws.clone();
            div()
                .id("status-waiting")
                .selector(|| "status-waiting".into())
                .flex_none()
                .on_click(move |_, _, cx| ws.update(cx, |w, cx| w.next_waiting(cx)))
                .child(field(&p, true, loud(counts.waiting, p.attention), format!("{} {}", counts.waiting, words[1])))
        };
        let background = {
            let seam = seams.helpers.clone();
            div()
                .id("status-background")
                .selector(|| "status-background".into())
                .flex_none()
                .on_click(move |_, window, cx| match &seam {
                    Some(seam) => seam(window, cx),
                    None => log::warn!("background helpers: their popover is not in this build yet"),
                })
                .child(field(&p, true, loud(counts.background, p.info), format!("{} {}", counts.background, words[2])))
        };

        // The update, the CLIs' downloads, the power rule, in the order of
        // how rarely they speak.
        let mut chips: Vec<AnyElement> = Vec::new();
        let mut reserve = 0.;
        if let Some((tone, text)) = updates::chip(v.phase()) {
            let fill = match tone {
                Tone::Loud => (p.attention, p.on_status),
                Tone::Busy => (p.info, p.on_status),
                Tone::Bad => (p.error, p.on_status),
            };
            let clickable = !matches!(v.phase(), Update::Idle | Update::Downloading { .. } | Update::Installing(_));
            reserve += chip_w(&text);
            let vitals = vitals.clone();
            chips.push(
                div()
                    .id("status-update")
                    .selector(|| "status-update".into())
                    .flex_none()
                    .when_clickable(clickable, move |d| d.on_click(move |_, _, cx| vitals.update(cx, |v, cx| v.open_update(cx))))
                    .child(field(&p, clickable, Some(fill), text))
                    .into_any_element(),
            );
        }
        // Where every chip in words would leave the accounts too little, the
        // CLIs' chips say less: the bar's controls stay in reach at the
        // window's minimum width with every chip up.
        let compact = {
            let counts_w: f32 =
                [counts.working, counts.waiting, counts.background].iter().zip(words).map(|(n, word)| chip_w(&format!("{n} {word}"))).sum();
            let others = updates::chip(v.phase()).map_or(0., |(_, t)| chip_w(&t)) + chip_w(&v.power_chip().text) + 60.;
            let clis: f32 = v.clis().iter().filter_map(|c| cli_text(c, false)).map(|t| chip_w(&t)).sum();
            // A narrow bar has them under its "..." button, in words.
            !narrow && width - 4. - counts_w - others - clis - chip_w("Settings") - 4. * 12. - 28. < ACCOUNTS_MIN
        };
        for cli in v.clis() {
            let Some(provider) = cli.provider else { continue };
            let key = vitals::provider_key(provider);
            let Some(text) = cli_text(cli, compact) else { continue };
            match cli.phase.as_str() {
                "downloading" => {
                    // The first download is the one that matters: without it a
                    // fresh install has nothing to run, so it alone is loud.
                    let fill = cli.version.is_none().then_some((p.info, p.on_status));
                    reserve += chip_w(&text);
                    chips.push(
                        div()
                            .id(SharedString::from(format!("status-cli-{key}")))
                            .selector(move || format!("status-cli-{key}"))
                            .flex_none()
                            .child(field(&p, false, fill, text))
                            .into_any_element(),
                    );
                }
                "error" => {
                    reserve += chip_w(&text);
                    let vitals = vitals.clone();
                    chips.push(
                        div()
                            .id(SharedString::from(format!("status-cli-{key}")))
                            .selector(move || format!("status-cli-{key}"))
                            .flex_none()
                            .on_click(move |_, _, cx| vitals.update(cx, |v, cx| v.retry_cli(provider, cx)))
                            .child(field(&p, true, Some((p.error, p.on_status)), text))
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }

        // What a narrow window leaves out of the bar: the list under "...".
        let hidden = if narrow { std::mem::take(&mut chips) } else { Vec::new() };
        if !hidden.is_empty() {
            reserve = chip_w("...");
        }
        let chip = v.power_chip();
        let power_fill = match chip.kind {
            Kind::Countdown | Kind::Armed => Some((p.attention, p.on_status)),
            Kind::Awake => Some((p.ok, p.on_status)),
            Kind::Idle | Kind::Unknown => None,
        };
        reserve += chip_w(&chip.text);
        let mut power_chip = div().flex().flex_none().items_center().gap(u(3.)).child({
            let vitals = vitals.clone();
            div()
                .id("status-power")
                .selector(|| "status-power".into())
                .flex_none()
                .on_click(move |_, _, cx| vitals.update(cx, |v, cx| v.open_popover(Popover::Power, cx)))
                .child(field(&p, true, power_fill, chip.text.clone()))
        });
        // Cancel while it counts down; Retry, armed or counting, after a
        // Cancel that did not reach the core.
        let failed = v.cancel_failed().is_some() && matches!(chip.kind, Kind::Countdown | Kind::Armed);
        if chip.kind == Kind::Countdown || failed {
            reserve += 60.;
            let vitals = vitals.clone();
            let (id, label) = if failed { ("status-power-retry", "Retry") } else { ("status-power-cancel", "Cancel") };
            power_chip = power_chip.child(
                div()
                    .id(id)
                    .selector(move || id.into())
                    .flex_none()
                    .on_click(move |_, _, cx| vitals.update(cx, |v, cx| v.disarm_power_off(cx)))
                    .child(button(&p, label)),
            );
        }
        if !hidden.is_empty() {
            chips.push(self.more_menu(&p, hidden, cx));
        }
        chips.push(power_chip.into_any_element());

        let settings = {
            let seam = seams.settings.clone();
            div()
                .id("status-settings")
                .selector(|| "status-settings".into())
                .flex_none()
                .on_click(move |_, window, cx| match &seam {
                    Some(seam) => seam(window, cx),
                    None => log::warn!("settings: the panels are not in this build yet"),
                })
                .child(button(&p, "Settings"))
        };

        // The accounts take what the rest leaves.
        let fixed = [counts.working, counts.waiting, counts.background]
            .iter()
            .zip(words)
            .map(|(n, word)| chip_w(&format!("{n} {word}")))
            .sum::<f32>()
            + reserve
            + chip_w("Settings")
            + 4. * (chips.len() as f32 + 6.);
        // The accounts' own field has its bevel and padding, and the estimate errs short.
        let room = (width - 4. - fixed - 28.).max(0.);
        let accounts_el = if !v.accounts_loaded() {
            div()
        } else if v.accounts().is_empty() {
            div().text_color(p.text_dim).child("No accounts yet - click to add one")
        } else {
            let fit = usage::fit_in(v.accounts(), room, now);
            div().flex().items_center().gap(u(12.)).overflow_hidden().children(v.accounts().iter().map(|a| glance(&p, a, fit, now)))
        };
        // A click on them is the way into the Accounts window, as the page's
        // was: sign in, limits, agents, settings.
        let accounts = div()
            .id("status-accounts")
            .selector(|| "status-accounts".into())
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .on_click(|_, window, cx| crate::panels::open(crate::panels::Panel::Accounts, window, cx))
            .child(field(&p, true, None, accounts_el).w_full());

        // A panel stands on the bar and no taller than the window above it.
        let max_h = window.viewport_size().height - height() - u(8.);
        let panel = match v.popover() {
            Some(Popover::Power) => Some(self.power_panel(&p, v, max_h, cx)),
            Some(Popover::Update) => Some(self.update_panel(&p, v, max_h, cx)),
            None => None,
        };

        div()
            .id("status-bar")
            .size_full()
            .flex()
            .items_center()
            .gap(u(4.))
            .px(u(2.))
            .bg(bar(p.surface))
            .text_color(p.text)
            .border_t_1()
            .border_color(p.frame)
            .child(working)
            .child(waiting)
            .child(background)
            .child(accounts)
            .children(chips)
            .child(settings)
            .children(panel.map(|panel| deferred(panel).with_priority(1)))
    }
}

/// A panel's frame: bevelled, lit edge so a black frame does not vanish on a
/// dark board, over what is under it. No taller than `max_h`, the room the
/// window leaves above the bar: the body scrolls where it is longer, under
/// the title and its close button.
fn panel_frame(
    p: &Palette,
    id: &'static str,
    title: &str,
    max_h: Pixels,
    close: impl Fn(&mut Window, &mut gpui::App) + 'static,
    body: Div,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .selector(move || id.into())
        .absolute()
        .bottom(height())
        .right(u(4.))
        .w(u(PANEL_W))
        .max_h(max_h)
        .flex()
        .flex_col()
        .bg(p.surface)
        .text_color(p.text)
        // Not clipped: a frame that cut its body would hide what scrolls
        // into its last pixels; its bar is rounded to match instead.
        .rounded(u(6.))
        .border_1()
        .border_color(p.frame)
        .shadow(cast())
        .occlude()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(6.))
                .px(u(6.))
                .h(u(22.))
                .bg(bar(p.title_bg))
                .rounded_t(u(5.))
                .text_color(p.title_fg)
                .font_weight(FontWeight::BOLD)
                .child(div().flex_1().child(SharedString::from(title.to_owned())))
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-close")))
                        .selector(move || format!("{id}-close"))
                        .on_click(move |_, window, cx| close(window, cx))
                        .child(button(p, "X")),
                ),
        )
        .child(div().id(SharedString::from(format!("{id}-body"))).flex_1().min_h_0().overflow_y_scroll().child(body.p(u(8.)).gap(u(6.))))
}

impl StatusBar {
    /// The "..." button of a narrow bar and, open, the list of `hidden`, the
    /// chips the window has no room for.
    fn more_menu(&self, p: &Palette, hidden: Vec<AnyElement>, cx: &Context<Self>) -> AnyElement {
        let toggle = div()
            .id("status-more")
            .selector(|| "status-more".into())
            .flex_none()
            .on_click(cx.listener(|this, _, _, cx| {
                this.more = !this.more;
                cx.notify();
            }))
            .child(button(p, "..."));
        // The chips' own clicks come first; whichever it is, the list is done.
        let list = div()
            .id("status-more-list")
            .selector(|| "status-more-list".into())
            .absolute()
            .bottom(u(22.))
            .right(u(0.))
            .flex()
            .flex_col()
            .items_start()
            .gap(u(4.))
            .p(u(4.))
            .bg(p.surface)
            .border_1()
            .border_color(p.hi)
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.more = false;
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.more = false;
                cx.notify();
            }))
            .children(hidden);
        div().relative().flex_none().child(toggle).children(self.more.then(|| deferred(list).with_priority(1))).into_any_element()
    }

    fn act(
        &self,
        f: impl Fn(&mut Vitals, &mut Context<Vitals>) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
        let vitals = self.vitals.clone();
        move |_, _, cx| vitals.update(cx, |v, cx| f(v, cx))
    }

    fn close_fn(&self) -> impl Fn(&mut Window, &mut gpui::App) + 'static {
        let vitals = self.vitals.clone();
        move |_, cx| {
            vitals.update(cx, |v, cx| {
                v.close_popover(cx);
            });
        }
    }

    /// A press outside the panel closes it, but not one on the bar itself:
    /// the chip that opened it toggles it, and another chip replaces it.
    fn away(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if e.position.y < window.viewport_size().height - height() - u(1.) {
            self.close_panel(cx);
        }
    }

    /// A line of lowercase explanation under a control.
    fn fine(p: &Palette, text: impl IntoElement) -> Div {
        div().text_color(p.text_dim).text_size(u(11.)).child(text)
    }

    fn power_panel(&self, p: &Palette, v: &Vitals, max_h: Pixels, cx: &Context<Self>) -> AnyElement {
        let state = v.power();
        let name = |id: &str| v.chat_name(id, cx);
        let arm = v.arm();
        let armed = state.armed.is_some();
        let on_cx = |label: &'static str, id: &'static str, on: bool, f: Box<dyn Fn(&mut Vitals, &mut Context<Vitals>)>| {
            div().id(id).selector(move || id.into()).flex_none().on_click(self.act(move |v, cx| f(v, cx))).child(toggle(p, on, label))
        };

        let mut body = div().flex().flex_col();
        // The keep-awake switch.
        let awake = state.keep_awake;
        body = body
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(on_cx(
                        if awake { "On" } else { "Off" },
                        "power-keep-awake",
                        awake,
                        Box::new(move |v, cx| v.set_keep_awake(!awake, cx)),
                    ))
                    .child("Keep the PC awake while sessions work"),
            )
            .child(Self::fine(p, power::KEEP_AWAKE_NOTE));
        if state.holding {
            let held = power::holders(state, name);
            body = body.child(Self::fine(
                p,
                if held.is_empty() {
                    "Keeping the PC awake now: a session that just went quiet.".to_owned()
                } else {
                    format!("Keeping the PC awake now:\n{}", held.join("\n"))
                },
            ));
        }

        // The rule.
        body = body.child(div().mt(u(6.)).font_weight(FontWeight::BOLD).child("When every session is done"));
        let mut actions = div().flex().gap(u(2.));
        for action in vitals::actions() {
            let a = Arm { action, ..arm };
            actions = actions.child(
                div()
                    .id(SharedString::from(format!("power-action-{}", action.name())))
                    .selector(move || format!("power-action-{}", action.name()))
                    .flex_none()
                    .when_clickable(!armed, |d| d.on_click(self.act(move |v, cx| v.set_arm(a, cx))))
                    .child(toggle(p, arm.action == action, action.label())),
            );
        }
        let mut quiet = div().flex().items_center().gap(u(2.)).child(div().pr(u(6.)).child("Once quiet for"));
        for (secs, label) in vitals::QUIET {
            let a = Arm { quiet_s: secs, ..arm };
            quiet = quiet.child(
                div()
                    .id(SharedString::from(format!("power-quiet-{secs}")))
                    .selector(move || format!("power-quiet-{secs}"))
                    .flex_none()
                    .when_clickable(!armed, |d| d.on_click(self.act(move |v, cx| v.set_arm(a, cx))))
                    .child(toggle(p, arm.quiet_s == secs, label)),
            );
        }
        let drain = Arm { drain: !arm.drain, ..arm };
        body = body.child(actions).child(Self::fine(p, arm.action.note())).child(quiet).child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(
                    div()
                        .id("power-drain")
                        .selector(|| "power-drain".into())
                        .flex_none()
                        .when_clickable(!armed, |d| d.on_click(self.act(move |v, cx| v.set_arm(drain, cx))))
                        .child(toggle(p, arm.drain, if arm.drain { "Drain: on" } else { "Drain: off" })),
                )
                .child("Agents start nothing new until it fires"),
        );
        if armed {
            let blockers = power::blockers(state, name);
            let stalled = power::stalled(state, name);
            body = body.child(Self::fine(
                p,
                if blockers.is_empty() {
                    format!("All quiet: it fires once it stays that way for {} min.", arm.quiet_s / 60)
                } else {
                    format!("Waiting on:\n{}", blockers.join("\n"))
                },
            ));
            if !stalled.is_empty() {
                body = body.child(Self::fine(p, format!("Counted as done:\n{}", stalled.join("\n"))));
            }
            body = body.child(
                div()
                    .id("power-disarm")
                    .selector(|| "power-disarm".into())
                    .flex_none()
                    .on_click(self.act(|v, cx| v.disarm_power_off(cx)))
                    .child(button(p, "Disarm")),
            );
        } else {
            let label = format!("Arm: {} when done", arm.action.name());
            body = body.child(
                div()
                    .id("power-arm")
                    .selector(|| "power-arm".into())
                    .flex_none()
                    .on_click(self.act(|v, cx| v.arm_power_off(cx)))
                    .child(button(p, label)),
            );
        }
        crate::motion::come_in(
            "power-panel-in",
            true,
            panel_frame(p, "power-panel", "Power", max_h, self.close_fn(), body).on_mouse_down_out(cx.listener(Self::away)),
        )
    }

    fn update_panel(&self, p: &Palette, v: &Vitals, max_h: Pixels, cx: &Context<Self>) -> AnyElement {
        let mut body = div().flex().flex_col();
        let buttons = |items: Vec<(&'static str, &'static str, Box<dyn Fn(&mut Vitals, &mut Context<Vitals>)>)>| {
            div().flex().gap(u(6.)).children(items.into_iter().map(|(id, label, f)| {
                div().id(id).selector(move || id.into()).flex_none().on_click(self.act(move |v, cx| f(v, cx))).child(button(p, label))
            }))
        };
        let close: Box<dyn Fn(&mut Vitals, &mut Context<Vitals>)> = Box::new(|v, cx| {
            v.close_popover(cx);
        });
        let title;
        match v.phase() {
            Update::Available(offer) | Update::Failed { offer: Some(offer), .. } => {
                title = format!("Update to {}?", offer.version);
                // What it says of the sessions, and the core it says it of:
                // the install goes only on that (`Vitals::install`).
                let seen = v.confirmation(offer, cx);
                if let Update::Failed { why, .. } = v.phase() {
                    body = body.child(div().font_weight(FontWeight::BOLD).child(format!("The last try failed: {why}")));
                }
                body = body
                    .child("The installer is downloaded and checked against this build's signing key, and then Luna closes itself: an installer cannot replace the exe of a running app. It starts Luna again when it is done.")
                    .child(Self::fine(p, updates::sessions_line(seen.live(), seen.keep)));
                // The sessions the yes stops, by name: the ones it is given on
                // (`Confirmation::stops`), none where they keep running.
                let stops = power::stopping(v.power(), &seen.stops(), |id| v.chat_name(id, cx));
                if !stops.is_empty() {
                    body = body.child(
                        div()
                            .id("update-sessions")
                            .selector(|| "update-sessions".into())
                            .flex()
                            .flex_col()
                            .max_h(u(140.))
                            .overflow_y_scroll()
                            .pl(u(8.))
                            .children(stops.into_iter().map(|(busy, line)| {
                                let row = div().child(SharedString::from(line));
                                if busy { row.font_weight(FontWeight::BOLD).text_color(p.text) } else { row.text_color(p.text_dim) }
                            })),
                    );
                }
                if let Some(notes) = offer.notes.as_ref().filter(|n| !n.trim().is_empty()) {
                    body = body.child(
                        div()
                            .id("update-notes")
                            .selector(|| "update-notes".into())
                            .max_h(u(140.))
                            .overflow_y_scroll()
                            .p(u(4.))
                            .bg(p.well)
                            .text_color(p.text)
                            .child(SharedString::from(notes.trim().to_owned())),
                    );
                }
                // A panel that cannot say which sessions run offers no
                // install: its click would go on a word it did not give.
                let mut choices: Vec<(&'static str, &'static str, Box<dyn Fn(&mut Vitals, &mut Context<Vitals>)>)> = Vec::new();
                if seen.known() {
                    choices.push(("update-install", "Download and install", Box::new(move |v, cx| v.install(&seen, cx))));
                }
                choices.push(("update-later", "Later", close));
                body = body.child(buttons(choices));
            }
            Update::Unsaved { offer, why, keep } => {
                title = format!("Install {}?", offer.version);
                body = body
                    .child(div().font_weight(FontWeight::BOLD).child("Luna could not write what it holds before installing."))
                    .child(Self::fine(p, why.clone()))
                    .child(Self::fine(
                        p,
                        if *keep {
                            "Anything not written is lost when the installer closes Luna: the chat list, the theme, the window's place."
                        } else {
                            "The sessions are stopped. Anything not written is lost when the installer closes Luna; Cancel resumes the chats."
                        },
                    ))
                    .child(buttons(vec![
                        ("update-retry", "Retry", Box::new(|v, cx| v.retry_install(cx))),
                        ("update-anyway", "Install anyway", Box::new(|v, cx| v.install_anyway(cx))),
                        ("update-cancel", "Cancel", Box::new(|v, cx| v.cancel_install(cx))),
                    ]));
            }
            Update::Stopping(offer) => {
                title = format!("Installing {}", offer.version);
                body = body
                    .child("Stopping the sessions before the installer runs.")
                    .child(Self::fine(p, "Call off resumes the chats and leaves the update on offer."))
                    .child(buttons(vec![
                        ("update-call-off", "Call off", Box::new(|v, cx| v.call_off_stop(cx))),
                        ("update-later", "Close", close),
                    ]));
            }
            _ => {
                title = "Update".to_owned();
                body = body.child("Nothing to install.").child(buttons(vec![("update-later", "Close", close)]));
            }
        }
        crate::motion::come_in(
            "update-panel-in",
            true,
            panel_frame(p, "update-panel", &title, max_h, self.close_fn(), body).on_mouse_down_out(cx.listener(Self::away)),
        )
    }
}

/// `when`, for a click handler that is there only sometimes.
trait WhenClickable: Sized {
    fn when_clickable(self, on: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if on { f(self) } else { self }
    }
}

impl<T: Sized> WhenClickable for T {}
