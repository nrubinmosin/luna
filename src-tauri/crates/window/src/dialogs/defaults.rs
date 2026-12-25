//! What is asked before Luna starts with its defaults, its settings file
//! gone: that lifts every limit the person set. Enter does not answer it.
use super::{Dialog, DialogLayer, Layer};
use crate::kit::{self as ui, OnClick};
use crate::models::Models;
use crate::scale::u;
use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use std::rc::Rc;

const SAYS: [&str; 3] = [
    "Every account is then open to agents, also those you had closed to them. The number of helpers, the skills and all else you had set \
     are as in a new Luna.",
    "The chats on the board start, and helpers with work waiting go on.",
    "To keep what you had set, put the file back instead and choose Try again.",
];
const BACK: &str = "The settings file is there again, so Luna goes by it. There is nothing to choose here.";
/// There again, and it still does not read: `banner.rs` says why, with the
/// ways to put it right.
const UNREADABLE: &str = "The settings file is there again, but Luna still cannot read it, so nothing starts. Close this: the message \
                          behind it says why, and has Open the file and Try again.";

pub(crate) struct View {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    submit: Option<Box<dyn FnOnce(&mut App)>>,
}

/// Asks, unless another dialog is up.
pub(crate) fn ask(submit: impl FnOnce(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        if l.open.is_some() {
            return;
        }
        let models = crate::target_models(&crate::identity::Target::ThisPc, cx).unwrap_or_else(|| l.models.clone());
        let layer = cx.weak_entity();
        let view = cx.new(|cx| {
            cx.observe(&models.core, |_, _, cx| cx.notify()).detach();
            View { models, layer, submit: Some(Box::new(submit)) }
        });
        l.show(Dialog::Defaults(view), window, cx);
    });
}

impl View {
    /// Whether the file is still gone: only then do the defaults take its place.
    fn gone(&self, cx: &App) -> bool {
        self.models.core.read(cx).settings_unread().is_some_and(|unread| unread.gone)
    }

    pub(super) fn says(&self, cx: &App) -> &'static [&'static str] {
        match self.models.core.read(cx).settings_unread() {
            Some(unread) if unread.gone => &SAYS,
            Some(_) => &[UNREADABLE],
            None => &[BACK],
        }
    }

    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.gone(cx) {
            return;
        }
        let Some(submit) = self.submit.take() else { return };
        let _ = self.layer.update(cx, |l, cx| l.close(window, cx));
        submit(cx);
    }
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let layer = self.layer.clone();
        let close: OnClick = Rc::new(move |window, cx| {
            let _ = layer.update(cx, |l, cx| l.close(window, cx));
        });
        let says = self.says(cx);
        let gone = self.gone(cx);
        let body = div().flex().flex_col().gap(u(8.)).p(u(12.)).children(says.iter().map(|line| div().child(*line)));
        let view = cx.weak_entity();
        let yes = gone.then(|| {
            let press = move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |v, cx| v.submit(window, cx));
            };
            ui::Button::new("defaults-yes", "Start with the defaults").danger().on_click(press).render(&p)
        });
        let foot = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(8.))
            .px(u(12.))
            .py(u(8.))
            .child(ui::button("defaults-no", &p, if gone { "Cancel" } else { "Close" }, true, close.clone()))
            .children(yes);
        let scroll = ui::scroll("defaults-scroll", &p, div().flex_1().min_h_0().child(body));
        let whole = div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(foot);
        ui::frame(&p, "defaults-ask", "Start with the defaults?", u(490.), close, whole)
    }
}
