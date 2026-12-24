//! The selection lives only in this Accounts panel. Each target has its
//! own panel entity, so even a late callback can only see its own models.
use super::*;
use crate::environments::{WayIn, start_environment, way_in};
use crate::kit::Tipped;
use crate::{Targets, dto::LinkState, identity::Target, panels::Open};
use gpui::App;

pub(super) fn connected(models: &Models, cx: &App) -> bool {
    models.core.read(cx).link().state == LinkState::Up
        && models.host.attachment_current()
        && crate::target_models(&models.host.binding().target, cx).is_some_and(|m| m.workspace == models.workspace)
}

impl AccountsPanel {
    pub(super) fn native(&self) -> bool {
        self.models.host.binding().target == Target::ThisPc
    }

    pub(super) fn cancel_login(&mut self, cx: &mut App) {
        if let Some((login, _)) = self.login.take() {
            login.update(cx, |v, cx| v.end(cx));
        }
    }

    /// The coordinator can change without replacing a healthy reader.
    /// Keep its live login, but invalidate all old questions and fields.
    pub(crate) fn reconcile(&mut self, cx: &mut Context<Self>) {
        let up = connected(&self.models, cx);
        if up && self.displayed_on.as_ref().is_some_and(|a| a.ensure_current().is_ok()) {
            return;
        }
        if !up || self.displayed_on.as_ref().is_none_or(|a| !a.same_reader(&Attachment::capture(&self.models.host))) {
            self.cancel_login(cx);
        }
        self.displayed_on = None;
        self.paste_offer = None;
        self.renaming = None;
        self.deleting = None;
        self.choice = None;
        self.accounts = None;
        self.menu = None;
        self.root_request += 1;
        self.creating = false;
        self.changing_root = false;
        self.mutating_account = false;
        if up {
            self.load_initial(cx);
        }
        cx.notify();
    }

    fn choose(&mut self, models: Models, window: &mut Window, cx: &mut Context<Self>) {
        if self.belongs_to(&models) || !connected(&models, cx) || self.editor.is_some() || self.paste.is_some() {
            return;
        }
        let Some(layer) = self.layer.upgrade() else { return };
        if !matches!(&layer.read(cx).open, Some(Open::Accounts(panel)) if panel == &cx.entity()) {
            return;
        }
        self.cancel_login(cx);
        self.displayed_on = None;
        self.choice = None;
        self.renaming = None;
        self.deleting = None;
        self._subs.clear();
        let next = cx.new(|cx| Self::new(models, self.layer.clone(), window, cx));
        next.read(cx).focus.clone().focus(window, cx);
        layer.update(cx, |l, cx| {
            l.open = Some(Open::Accounts(next));
            cx.notify();
        });
    }

    pub(super) fn target_row(&self, p: &Palette, tips: bool, cx: &Context<Self>) -> Option<Div> {
        let targets = &cx.global::<Targets>().0;
        if targets.len() == 1 && self.belongs_to(&targets[0].1) {
            return None;
        }
        let mut row =
            div().flex().flex_none().items_center().flex_wrap().gap(u(6.)).child(div().font_weight(FontWeight::BOLD).child("Target"));
        for (i, (name, models)) in targets.iter().enumerate() {
            let selected = self.belongs_to(models);
            let enabled = connected(models, cx);
            let label = crate::link_label(models, cx);
            let reason = models.core.read(cx).link().error.as_deref().filter(|_| !enabled);
            let text = if let Some(why) = reason { format!("{name} · {label} — {why}") } else { format!("{name} · {label}") };
            let pick = models.clone();
            let title = div().max_w(u(340.)).truncate().child(text.clone());
            row = row.child(
                Button::new(format!("accounts-target-{i}"), title)
                    .on(selected)
                    .enabled(enabled)
                    .on_click_rc(self.act(cx, move |v, window, cx| v.choose(pick.clone(), window, cx)))
                    .render(p)
                    .tip(tips, p, vec![text.into()]),
            );
            if !selected {
                row = row.children(self.way_in(&format!("accounts-target-{i}"), name, models, p, cx));
            }
        }
        Some(row)
    }

    /// Start for a stopped environment, its page for one in trouble.
    fn way_in(&self, id: &str, name: &str, models: &Models, p: &Palette, cx: &Context<Self>) -> Option<gpui::Stateful<Div>> {
        if !matches!(models.host.binding().target, Target::Docker(_)) {
            return None;
        }
        Some(match way_in(models, cx)? {
            WayIn::Start => {
                let models = models.clone();
                let start: OnClick = Rc::new(move |_, cx| start_environment(models.clone(), cx, |_| true));
                ui::link(format!("{id}-start"), p, format!("Start {name}"), true, start)
            }
            WayIn::Open => self.open_page(&format!("{id}-open"), name, p, cx),
        })
    }

    /// The environment's page, over which this panel's questions come first.
    pub(super) fn open_page(&self, id: &str, name: &str, p: &Palette, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let to = name.to_owned();
        let open = self.act(cx, move |_, window, cx| {
            let to = to.clone();
            window.defer(cx, move |window, cx| crate::panels::open_environment(Some(to), window, cx));
        });
        ui::link(id, p, format!("Open {name}"), true, open)
    }

    /// The page of an environment that is not up: why, and what helps.
    pub(super) fn offline_row(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let why = self.offline(cx)?;
        let name = crate::target_name(&self.models.host.binding().target, cx);
        let way = name.and_then(|name| self.way_in("accounts-place", name, &self.models, p, cx));
        Some(div().flex().flex_wrap().items_center().gap(u(10.)).child(ui::note(p, why)).children(way))
    }

    pub(super) fn offline(&self, cx: &App) -> Option<String> {
        let target = self.models.host.binding().target;
        let Some(name) = crate::target_name(&target, cx) else { return Some("This environment was removed.".into()) };
        if connected(&self.models, cx) && self.displayed_on.is_some() {
            return None;
        }
        let link = self.models.core.read(cx).link();
        let why = match link.state {
            LinkState::Stopped => "Stopped. Its accounts show once it runs.",
            _ => link.error.as_deref().unwrap_or(crate::link_label(&self.models, cx)),
        };
        Some(format!("{name} · {why}"))
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn pick_target(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, models)) = cx.global::<Targets>().0.iter().find(|(n, _)| n == name) {
            self.choose(models.clone(), window, cx);
        }
    }
}
