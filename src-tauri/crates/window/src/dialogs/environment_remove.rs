use super::{Dialog, DialogLayer, Layer};
use crate::kit::{self as ui, OnClick};
use crate::models::Models;
use crate::scale::u;
use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use std::rc::Rc;

type Submit = Box<dyn FnOnce(&mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Remove,
    ForgetMissingReceipt,
    ForgetOtherEngine,
}

pub(crate) struct View {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    name: String,
    volume: String,
    action: Action,
    submit: Option<Submit>,
}

pub(crate) fn open(
    name: String,
    volume: String,
    action: Action,
    submit: impl FnOnce(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        if l.open.is_some() {
            return;
        }
        let models = l.models.clone();
        let layer = cx.weak_entity();
        let view = cx.new(|_| View { models, layer, name, volume, action, submit: Some(Box::new(submit)) });
        l.show(Dialog::EnvironmentRemove(view), window, cx);
    });
}

impl View {
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        let view = cx.weak_entity();
        let forget = self.action != Action::Remove;
        let action = if forget { "Forget" } else { "Remove" };
        let explanation = match self.action {
            Action::ForgetOtherEngine => {
                "Luna will delete only the registry entry and the chat list on this PC. The container and volume may still exist on the other Docker backend. You can remove them in Docker Desktop."
            }
            Action::ForgetMissingReceipt => {
                "Luna will delete the chat list on this PC and the registry entry. On the original Docker engine, Luna will remove resources with verified receipts, including the data volume. Unverified resources may remain."
            }
            Action::Remove => {
                "Luna will stop the environment if idle and delete its containers and volume, including accounts, projects and Luna data. The chat list on this PC will also be deleted."
            }
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(12.))
            .child(format!("{action} {}?", self.name))
            .child(format!("Docker volume: {}", self.volume))
            .child(explanation)
            .child(div().font_weight(gpui::FontWeight::BOLD).child("This cannot be undone."));
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(6.))
            .p(u(8.))
            .child(ui::button("environment-cancel", &p, "Cancel", true, close.clone()))
            .child(
                ui::Button::new("environment-confirm", action)
                    .danger()
                    .on_click(move |window, cx| {
                        let _ = view.update(cx, |v, cx| v.submit(window, cx));
                    })
                    .render(&p),
            );
        let scroll = ui::scroll("environment-remove-scroll", &p, div().flex_1().min_h_0().child(body));
        ui::frame(
            &p,
            "environment-remove",
            if forget { "Forget environment" } else { "Remove environment" },
            u(490.),
            close,
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(buttons),
        )
    }
}
