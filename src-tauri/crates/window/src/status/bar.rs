//! The status bar, the full width of the window at its foot: what the chats
//! are doing, every account at a glance with its usage meters, the update,
//! the CLIs' downloads, and the power rule.
//!
//! Static: it redraws when what it shows changed, nothing else; the one
//! number that counts down (the power rule's) is the model's one-second
//! clock, which runs only while a countdown does. The accounts move into a
//! popover one pill at a time as the window narrows; the other fields
//! never shrink. A panel (the power rule, the update's confirmation) opens
//! upward from the bar, over the board, and closes on Esc or a click away.

use super::dto::CliStatus;
use super::pills::{self, CELL, Reading};
use super::power::{self, Kind};
use super::updates::{self, Tone, Update};
use super::vitals::{self, Arm, Popover, Vitals};
use crate::kit::{self, Button, Tipped, cast, face, head, scroll, toggle};
use crate::models::Models;
use crate::scale::{self, u};
use crate::selector::Selector;
use crate::state::Status;
use crate::theme::Palette;
use crate::title_bar::NARROW_BELOW;
use gpui::prelude::FluentBuilder;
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
    more: Option<More>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum More {
    Activity,
    Accounts,
}

impl StatusBar {
    pub fn new(models: Models, cx: &mut Context<Self>) -> StatusBar {
        cx.observe(&models.shell, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&models.shell, |_, _, _: &crate::TargetsChanged, cx| {
            if cx.global::<crate::Targets>().0.len() > 1 {
                cx.notify();
            }
        })
        .detach();
        let vitals = models.status.clone();
        cx.observe(&vitals, |_, _, cx| cx.notify()).detach();
        let signal = crate::library::signal::entity(cx);
        cx.observe(&signal, |_, _, cx| cx.notify()).detach();
        StatusBar { models, vitals, renders: 0, more: None }
    }

    /// Closes the panel: Esc, or a click away. True when one was open.
    pub fn close_panel(&mut self, cx: &mut Context<Self>) -> bool {
        if self.more.take().is_some() {
            cx.notify();
            return true;
        }
        self.vitals.update(cx, |v, cx| v.close_popover(cx))
    }

    /// The list of what the bar leaves out opened, as its button opens it
    /// (the shots').
    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn open_more(&mut self, cx: &mut Context<Self>) {
        self.more = Some(More::Activity);
        cx.notify();
    }

    #[cfg(any(test, feature = "shots"))]
    pub(crate) fn open_more_accounts(&mut self, cx: &mut Context<Self>) {
        self.more = Some(More::Accounts);
        cx.notify();
    }
}

/// A field of the bar: sunken for a reading, raised (glossy, lifted) for
/// what a click does, and where it is loud a capsule in `fill`, a status
/// fill with its text, under the glass.
fn field(p: &Palette, raised: bool, fill: Option<Hsla>, content: impl IntoElement) -> Div {
    match (fill, raised) {
        (Some(_), true) => kit::capsule_raised(p, fill, content),
        (Some(_), false) => kit::capsule(p, fill, content),
        (None, true) => Button::new("", content).face(p),
        (None, false) => kit::well(p, content),
    }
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
const POWER_LABEL_MAX: f32 = 240.;
const COUNT_GAP: f32 = 5.;

/// The chat counts shorten at narrow widths. Helper pills keep their labels.
fn count_words(narrow: bool) -> [&'static str; 3] {
    if narrow { ["work", "wait", "bg"] } else { ["working", "waiting", "background"] }
}

fn helper_work_label(working: usize) -> String {
    let word = if working == 1 { "helper" } else { "helpers" };
    format!("{working} {word}")
}

/// A button's padding on both sides, the widest of the chips'.
const CHIP_PAD: f32 = 20.;

/// About how wide a chip with `text` is, in pixels.
fn chip_w(text: &str) -> f32 {
    text.chars().count() as f32 * CELL + CHIP_PAD
}

impl Render for StatusBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        crate::dialogs::openers_of(crate::dialogs::STATUS, cx);
        let p = self.models.shell.read(cx).palette();
        let v = self.vitals.read(cx);
        let name = crate::target_name(&self.models.host.binding().target, cx).unwrap_or("Unavailable");
        let grouped = cx.global::<crate::Targets>().0.len() > 1;
        let mut counts = v.counts();
        counts.waiting = self.models.workspace.read(cx).waiting_count(cx);
        let now = v.now_ms();
        let seams = self.models.workspace.read(cx).seams.clone();
        let vitals = self.vitals.clone();
        let ws = self.models.workspace.clone();
        // At 100%, as every width the bar adds up is (scale.rs `width`).
        let width = scale::width(window);
        let narrow = width < NARROW_BELOW;
        let [work, wait, background] = count_words(narrow);
        let tips = kit::tips_on(window);
        let pad = if narrow { 6. } else { 10. };
        let gap = if narrow { 5. } else { 8. };

        let target_w = if grouped { (name.chars().count() as f32 * CELL + 6.).min(if narrow { 60. } else { 110. }) } else { 0. };
        let count = |n: usize, status: Status, label: String| {
            div().flex().flex_none().items_center().gap(u(COUNT_GAP)).child(kit::count_dot(&p, status, n)).child(label)
        };
        let work_label = format!("{} {work}", counts.working);
        let wait_label = format!("{} {wait}", counts.waiting);
        let idle_label = (!narrow || counts.idle > 0).then(|| format!("{} idle", counts.idle));
        let background_label = (!narrow || counts.background > 0).then(|| format!("{} {background}", counts.background));
        let working = count(counts.working, Status::Working, work_label.clone());
        let waiting = div()
            .id("status-waiting")
            .selector(|| "status-waiting".into())
            .flex_none()
            .when_clickable(counts.waiting > 0, move |d| {
                d.rounded(u(kit::R_WELL))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.raise))
                    .on_click(move |_, _, cx| ws.update(cx, |w, cx| w.next_waiting(cx)))
            })
            .tip(tips, &p, vec!["Waiting across all connected targets".into()])
            .child(count(counts.waiting, Status::Waiting, wait_label.clone()));
        // As many as the list shows, of chats that wait and of those that go on.
        let asked = self.models.workspace.read(cx).questions(cx);
        let question_label = (asked > 0).then(|| crate::workspace::question_label(asked, narrow));
        let questions = question_label.as_ref().map(|label| {
            let ws = self.models.workspace.clone();
            div()
                .id("status-questions")
                .selector(|| "status-questions".into())
                .flex_none()
                .on_click(move |_, _, cx| ws.update(cx, |w, cx| w.next_waiting(cx)))
                .tip(tips, &p, vec!["Questions chats have for you, whether they wait for the answer or go on meanwhile".into()])
                .child(kit::capsule_raised(&p, Some(p.attention), label.clone()))
        });
        let idle = idle_label.as_ref().map(|label| count(counts.idle, Status::Resting, label.clone()).selector(|| "status-idle".into()));
        let background = background_label
            .as_ref()
            .map(|label| count(counts.background, Status::Background, label.clone()).selector(|| "status-chat-background".into()));
        let helpers = v.helpers();
        let helper_work_label = helper_work_label(helpers.working);
        let (_, helper_wait_label) = helpers.labels(false);
        let (helper_working, helper_waiting) = kit::helper_pills(&p, helper_work_label.clone(), helper_wait_label.clone());
        let working_helpers = {
            let seam = seams.helpers.clone();
            div()
                .id("status-background")
                .selector(|| "status-background".into())
                .flex_none()
                // The helpers popover stands over it.
                .relative()
                .child(crate::dialogs::opener(crate::dialogs::STATUS, crate::dialogs::STATUS_OPENER))
                .on_click(move |_, window, cx| match &seam {
                    Some(seam) => seam(window, cx),
                    None => log::warn!("background helpers: their popover is not in this build yet"),
                })
                .tip(tips, &p, vec![format!("{} helpers working", helpers.working).into()])
                .child(helper_working)
        };
        const WAITING_HELPERS: &str = "status-helpers-waiting";
        let waiting_helpers = helper_waiting.map(|pill| {
            div()
                .id(WAITING_HELPERS)
                .selector(|| WAITING_HELPERS.into())
                .flex_none()
                .relative()
                .child(crate::dialogs::opener(crate::dialogs::STATUS, WAITING_HELPERS))
                .on_click(|_, window, cx| crate::dialogs::open_waiting_helpers_from(None, WAITING_HELPERS, window, cx))
                .tip(tips, &p, vec![format!("{} helpers waiting for you", helpers.waiting).into()])
                .child(pill)
        });
        // Library Review's rows waiting on This PC, beside the activity,
        // whichever pane has focus: one click opens This PC's Review. Gone
        // at zero.
        let pending = crate::library::signal::count(cx);
        let review_label = (pending > 0).then(|| format!("Review {pending}"));
        let mut review = review_label.as_ref().map(|label| {
            div()
                .id("status-review")
                .selector(|| "status-review".into())
                .flex_none()
                .on_click(|_, window, cx| crate::panels::open_review(window, cx))
                .tip(tips, &p, vec![format!("{pending} pending review item{} in Library", if pending == 1 { "" } else { "s" }).into()])
                .child(field(&p, true, None, label.clone()))
        });
        // The narrow bar can budget the dots and their gaps directly.
        let chat_count_overhead = if narrow { kit::COUNT_DOT + COUNT_GAP } else { 18. };
        let counts_w = [&work_label, &wait_label]
            .into_iter()
            .chain(idle_label.iter())
            .chain(background_label.iter())
            .map(|label| label.chars().count() as f32 * CELL + chat_count_overhead)
            .sum::<f32>()
            + chip_w(&helper_work_label)
            + helper_wait_label.as_deref().map_or(0., chip_w)
            + question_label.as_deref().map_or(0., chip_w)
            + review_label.as_deref().map_or(0., chip_w);
        let mut count_slots = 3
            + usize::from(grouped)
            + usize::from(idle.is_some())
            + usize::from(background.is_some())
            + usize::from(waiting_helpers.is_some())
            + usize::from(questions.is_some())
            + usize::from(review.is_some());

        // The update, the CLIs' downloads, the power rule, in the order of
        // how rarely they speak.
        let chip = v.power_chip();
        let full_power_width = chip_w(&chip.text).min(POWER_LABEL_MAX + CHIP_PAD);
        let failed = v.cancel_failed().is_some() && matches!(chip.kind, Kind::Countdown | Kind::Armed);
        let power_action = chip.kind == Kind::Countdown || failed;
        let power_action_w = if power_action { 60. } else { 0. };
        let overflow_w = if v.accounts().is_empty() { 0. } else { pills::overflow_width(v.accounts().len()) };
        let mut chips: Vec<AnyElement> = Vec::new();
        let mut reserve = 0.;
        if let Some((tone, text)) = updates::chip(v.phase()) {
            let fill = match tone {
                Tone::Loud => p.attention,
                Tone::Busy => p.info,
                Tone::Bad => p.error,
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
            let others = reserve + full_power_width + power_action_w;
            let clis: f32 = v.clis().iter().filter_map(|c| cli_text(c, false)).map(|t| chip_w(&t)).sum();
            // A narrow bar has them under its "…" button, in words.
            let gaps = gap * (count_slots + 5) as f32;
            !narrow && width - 2. * pad - counts_w - others - clis - gaps < ACCOUNTS_MIN
        };
        for cli in v.clis() {
            let Some(provider) = cli.provider else { continue };
            let key = vitals::provider_key(provider);
            let Some(text) = cli_text(cli, compact) else { continue };
            match cli.phase.as_str() {
                "downloading" => {
                    // The first download is the one that matters: without it a
                    // fresh install has nothing to run, so it alone is loud.
                    let fill = cli.version.is_none().then_some(p.info);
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
                            .child(field(&p, true, Some(p.error), text))
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }

        // What a narrow window leaves out of the bar: the list under "…".
        let mut base = 2. * pad + counts_w + power_action_w + target_w;
        let hide_activity = narrow || base + reserve + full_power_width + overflow_w + gap * (count_slots + chips.len() + 2) as f32 > width;
        let mut hidden = if hide_activity { std::mem::take(&mut chips) } else { Vec::new() };
        // A bar that would leave the power chip less than its shortest
        // beside Review N lists Review under "…" with the activity, worked
        // out as `fixed` is below.
        if let Some(label) = review_label.as_deref() {
            let more = !hidden.is_empty();
            let shown = if more { chip_w("…") } else { reserve };
            let gaps = (count_slots + chips.len() + usize::from(more) + 2) as f32;
            let gap = if narrow { gap.min(((width - base - shown - overflow_w - full_power_width) / gaps).max(1.)) } else { gap };
            if width - (base + shown + gap * gaps) - overflow_w - CHIP_PAD < 32. {
                base -= chip_w(label);
                count_slots -= 1;
                hidden.append(&mut chips);
                if let Some(review) = review.take() {
                    hidden.insert(0, review.into_any_element());
                }
            }
        }
        if !hidden.is_empty() {
            reserve = chip_w("…");
        }
        let activity_slots = chips.len() + usize::from(!hidden.is_empty());
        let gaps = (count_slots + activity_slots + 2) as f32;
        // On a narrow bar, give the power label room before shortening it.
        let gap = if narrow { gap.min(((width - base - reserve - overflow_w - full_power_width) / gaps).max(1.)) } else { gap };
        let fixed = base + reserve + gap * gaps;
        // Keep the full helper labels and the account overflow control in
        // reach. A long power reading can use less space and show its full
        // text on hover.
        let power_label_max = (width - fixed - overflow_w - CHIP_PAD).clamp(32., POWER_LABEL_MAX);
        let power_width = chip_w(&chip.text).min(power_label_max + CHIP_PAD);
        let power_fill = match chip.kind {
            Kind::Countdown | Kind::Armed => Some(p.attention),
            Kind::Awake => Some(p.ok),
            Kind::Idle | Kind::Unknown => None,
        };
        let mut power_chip = div().flex().flex_none().items_center().gap(u(3.)).child({
            let vitals = vitals.clone();
            div()
                .id("status-power")
                .selector(|| "status-power".into())
                .flex_none()
                .when(v.desktop_actions(), |d| d.on_click(move |_, _, cx| vitals.update(cx, |v, cx| v.open_popover(Popover::Power, cx))))
                .tip(tips && chip_w(&chip.text) > power_width, &p, vec![chip.text.clone().into()])
                .child(field(&p, true, power_fill, div().max_w(u(power_label_max)).truncate().child(chip.text.clone())))
        });
        // Cancel while it counts down; Retry, armed or counting, after a
        // Cancel that did not reach the core.
        if power_action {
            let vitals = vitals.clone();
            let (id, label) = if failed { ("status-power-retry", "Retry") } else { ("status-power-cancel", "Cancel") };
            power_chip = power_chip.child(
                div()
                    .id(id)
                    .selector(move || id.into())
                    .flex_none()
                    .on_click(move |_, _, cx| vitals.update(cx, |v, cx| v.disarm_power_off(cx)))
                    .child(face(&p, label)),
            );
        }
        if !hidden.is_empty() {
            let list = || div().flex().flex_col().items_start().gap(u(4.)).children(hidden);
            chips.push(self.more_menu(&p, More::Activity, "…".into(), list, cx));
        }
        chips.push(power_chip.into_any_element());

        // A panel stands on the bar and no taller than the window above it.
        let max_h = window.viewport_size().height - height() - u(8.);
        // Pack whole account pills into what the other controls leave.
        let room = (width - fixed - power_width).max(0.);
        let readings: Vec<_> = v.accounts().iter().map(|a| Reading::new(a, v.agents_blocked(a), now)).collect();
        let widths: Vec<_> = readings.iter().map(Reading::width).collect();
        let visible = pills::visible(&widths, room);
        let (shown, overflow) = readings.split_at(visible);
        let account_more = (!overflow.is_empty()).then(|| {
            let body =
                || {
                    let width = overflow.iter().map(Reading::width).fold(0., f32::max);
                    let list =
                        div().flex().flex_col().flex_1().min_h_0().items_start().p(u(3.)).gap(u(pills::GAP)).children(
                            overflow.iter().enumerate().map(|(i, a)| a.pill(&p, grouped.then_some(name), now, tips, visible + i)),
                        );
                    div().flex().flex_col().w(u(width + 24.)).max_h(max_h - u(16.)).child(scroll("status-accounts-scroll", &p, list))
                };
            self.more_menu(&p, More::Accounts, pills::overflow_label(overflow.len()), body, cx)
        });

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
            .gap(u(gap))
            .px(u(pad))
            // Its ground is the root's, which shades it under the bar's words.
            .text_color(p.text)
            .when(grouped, |bar| {
                bar.child(
                    div()
                        .id("status-target")
                        .selector(|| "status-target".into())
                        .w(u(target_w))
                        .flex_none()
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .tip(tips, &p, vec![format!("{name} · {}", crate::link_label(&self.models, cx)).into()])
                        .child(name.to_owned()),
                )
            })
            .child(working)
            .child(waiting)
            .children(questions)
            .children(idle)
            .children(background)
            .child(working_helpers)
            .children(waiting_helpers)
            .children(review)
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(pills::GAP))
                    .children(shown.iter().enumerate().map(|(i, a)| a.pill(&p, grouped.then_some(name), now, tips, i)))
                    .children(account_more),
            )
            .children(chips)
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
        .bg(p.board)
        .text_color(p.text)
        // Not clipped: a frame that cut its body would hide what scrolls
        // into its last pixels; its bar is rounded to match instead.
        .rounded(u(kit::R_FRAME))
        .shadow(cast(p))
        .occlude()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(8.))
                .pl(u(14.))
                .pr(u(8.))
                .h(u(34.))
                .bg(head(p))
                .rounded_t(u(kit::R_FRAME))
                .text_color(p.title_fg)
                .shadow(kit::under_bar(p))
                .font_weight(FontWeight::BOLD)
                .child(div().flex_1().child(SharedString::from(title.to_owned())))
                .child(kit::close_box(format!("{id}-close"), p, close)),
        )
        .child(scroll(SharedString::from(format!("{id}-body")), p, div().flex_1().min_h_0().child(body.p(u(8.)).gap(u(6.)))))
}

impl StatusBar {
    /// The overflow button and its list of items that the bar could not fit.
    fn more_menu(&self, p: &Palette, which: More, label: String, body: impl FnOnce() -> Div, cx: &Context<Self>) -> AnyElement {
        let (button, frame) = match which {
            More::Activity => ("status-more", "status-more-list"),
            More::Accounts => ("status-accounts-more", "status-accounts-list"),
        };
        let open = self.more == Some(which);
        let face = match which {
            More::Activity => Button::new("", label).on(open).face(p),
            More::Accounts if open => {
                let gel = kit::Gel::primary(p);
                kit::capsule_gel(gel, true, label)
            }
            More::Accounts => kit::capsule_raised(p, None, label),
        };
        let toggle = div()
            .id(button)
            .selector(move || button.into())
            .flex_none()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.more = (this.more != Some(which)).then_some(which);
                cx.notify();
            }))
            .child(face);
        let list = div()
            .id(frame)
            .selector(move || frame.into())
            .absolute()
            .bottom(u(kit::H + 4.))
            .right(u(0.))
            .flex()
            .flex_col()
            .items_start()
            .p(u(6.))
            .bg(p.board)
            .rounded(u(kit::R_FRAME))
            .shadow(cast(p))
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                if this.more == Some(which) {
                    this.more = None;
                    cx.notify();
                }
            }))
            // Activity rows carry actions. Account rows are readings.
            .when_clickable(which == More::Activity, |d| {
                d.on_click(cx.listener(|this, _, _, cx| {
                    this.more = None;
                    cx.notify();
                }))
            })
            .children(open.then(body));
        div().relative().flex_none().child(toggle).children(open.then(|| deferred(list).with_priority(1))).into_any_element()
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
            .child(Self::fine(p, power::KEEP_AWAKE_NOTE))
            .children(v.awake_failed().map(|why| kit::alert(p, kit::Tone::Trouble, power::awake_failed(why)).mt(u(4.))));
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
        // How long it waits: one joined row, as the window's other few-way
        // choices are.
        let mut waits = kit::Segmented::new().enabled(!armed);
        for (secs, label) in vitals::QUIET {
            let a = Arm { quiet_s: secs, ..arm };
            let vitals = self.vitals.clone();
            waits = waits.segment(kit::Segment {
                id: format!("power-quiet-{secs}"),
                label: label.into(),
                on: arm.quiet_s == secs,
                tip: None,
                on_click: std::rc::Rc::new(move |_, cx| vitals.update(cx, |v, cx| v.set_arm(a, cx))),
            });
        }
        let quiet = div().flex().flex_wrap().items_center().gap(u(6.)).child(div().child("Once quiet for")).child(waits.render(p, false));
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
                    .child(face(p, "Disarm")),
            );
        } else {
            let label = format!("Arm: {} when done", arm.action.name());
            body = body.child(
                div()
                    .id("power-arm")
                    .selector(|| "power-arm".into())
                    .flex_none()
                    .on_click(self.act(|v, cx| v.arm_power_off(cx)))
                    .child(face(p, label)),
            );
        }
        body = body.child(Self::fine(p, power::QUESTION_NOTE));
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
                div().id(id).selector(move || id.into()).flex_none().on_click(self.act(move |v, cx| f(v, cx))).child(face(p, label))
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
                    body = body.child(scroll(
                        "update-sessions",
                        p,
                        div().selector(|| "update-sessions".into()).flex().flex_col().max_h(u(140.)).pl(u(8.)).children(
                            stops.into_iter().map(|(busy, line)| {
                                let row = div().child(SharedString::from(line));
                                if busy { row.font_weight(FontWeight::BOLD).text_color(p.text) } else { row.text_color(p.text_dim) }
                            }),
                        ),
                    ));
                }
                if let Some(notes) = offer.notes.as_ref().filter(|n| !n.trim().is_empty()) {
                    body = body.child(scroll(
                        "update-notes",
                        p,
                        div()
                            .selector(|| "update-notes".into())
                            .max_h(u(140.))
                            .p(u(6.))
                            .rounded(u(kit::R_WELL))
                            .bg(p.well)
                            .shadow(kit::sunk_deep(p))
                            .text_color(p.text)
                            .child(SharedString::from(notes.trim().to_owned())),
                    ));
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
        let panel = panel_frame(p, "update-panel", &title, max_h, self.close_fn(), body).on_mouse_down_out(cx.listener(Self::away));
        if v.animate_update_panel() { crate::motion::come_in("update-panel-in", true, panel) } else { panel.into_any_element() }
    }
}

/// `when`, for a click handler that is there only sometimes.
trait WhenClickable: Sized {
    fn when_clickable(self, on: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if on { f(self) } else { self }
    }
}

impl<T: Sized> WhenClickable for T {}

#[cfg(test)]
mod tests {
    use super::helper_work_label;

    #[test]
    fn helper_pill_uses_singular_for_one() {
        assert_eq!(helper_work_label(0), "0 helpers");
        assert_eq!(helper_work_label(1), "1 helper");
        assert_eq!(helper_work_label(2), "2 helpers");
    }
}
