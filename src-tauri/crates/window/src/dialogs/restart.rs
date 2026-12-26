//! What is asked before the banner's Restart the core where a power rule is
//! armed, or may be: the restart ends it, and nothing brings it back. Enter
//! does not answer it.
use super::{Dialog, DialogLayer, Layer};
use crate::kit::{self as ui, OnClick};
use crate::models::Models;
use crate::scale::u;
use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use std::rc::Rc;

pub(crate) struct View {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    /// The link's state the question is about.
    revision: u64,
}

/// Asks about the core as the link has it now, unless another dialog is up.
pub(crate) fn ask(window: &mut Window, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        if l.open.is_some() {
            return;
        }
        let models = crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap_or_else(|| l.models.clone());
        let revision = models.core.read(cx).link().revision;
        let layer = cx.weak_entity();
        let view = cx.new(|cx| {
            cx.observe(&models.core, |_, _, cx| cx.notify()).detach();
            cx.observe(&models.status, |_, _, cx| cx.notify()).detach();
            View { models, layer, revision }
        });
        l.show(Dialog::Restart(view), window, cx);
    });
}

impl View {
    /// What it says, and whether there is a restart to say yes to.
    pub(super) fn says(&self, cx: &App) -> (String, bool) {
        if let Some(why) = self.models.no_restart(self.revision, cx) {
            return (why.into(), false);
        }
        let rule = self.models.rule_canceled(cx);
        (rule.unwrap_or_else(|| "No shutdown of the PC is armed.".into()), true)
    }

    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.says(cx).1 {
            return;
        }
        let _ = self.layer.update(cx, |l, cx| l.close(window, cx));
        self.models.restart_core_at(self.revision, cx);
    }
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let layer = self.layer.clone();
        let close: OnClick = Rc::new(move |window, cx| {
            let _ = layer.update(cx, |l, cx| l.close(window, cx));
        });
        let (says, can) = self.says(cx);
        let view = cx.weak_entity();
        let yes = can.then(|| {
            let press = move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |v, cx| v.submit(window, cx));
            };
            ui::Button::new("restart-yes", "Restart").danger().on_click(press).render(&p)
        });
        let foot = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(8.))
            .px(u(12.))
            .py(u(8.))
            .child(ui::button("restart-no", &p, if can { "Cancel" } else { "Close" }, true, close.clone()))
            .children(yes);
        let scroll = ui::scroll("restart-scroll", &p, div().flex_1().min_h_0().child(div().p(u(12.)).child(says)));
        let whole = div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(foot);
        ui::frame(&p, "restart-ask", "Restart the core?", u(440.), close, whole)
    }
}
