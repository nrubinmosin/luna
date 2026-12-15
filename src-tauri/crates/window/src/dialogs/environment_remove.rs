use super::{Dialog, DialogLayer, Layer};
use crate::kit::{self as ui, OnClick};
use crate::models::Models;
use crate::scale::u;
use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use std::rc::Rc;

type Submit = Box<dyn FnOnce(bool, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Remove,
    Recreate,
    ForgetMissingReceipt,
    ForgetOtherEngine,
}

pub(crate) struct View {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    name: String,
    volume: String,
    action: Action,
    blockers: Option<String>,
    review: Option<String>,
    discard: bool,
    submit: Option<Submit>,
}

pub(crate) fn open(
    name: String,
    volume: String,
    action: Action,
    (blockers, review): (Option<String>, Option<String>),
    submit: impl FnOnce(bool, &mut App) + 'static,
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
        let view = cx.new(|_| View {
            models,
            layer,
            name,
            volume,
            action,
            discard: false,
            submit: if action == Action::Recreate && blockers.is_some() { None } else { Some(Box::new(submit)) },
            blockers,
            review,
        });
        l.show(Dialog::EnvironmentRemove(view), window, cx);
    });
}

impl View {
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(submit) = self.submit.take() else { return };
        let _ = self.layer.update(cx, |l, cx| l.close(window, cx));
        submit(self.discard, cx);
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
        let forget = !matches!(self.action, Action::Remove | Action::Recreate);
        let action = if self.action == Action::Recreate {
            "Recreate"
        } else if forget {
            "Forget"
        } else {
            "Remove"
        };
        let explanation = match self.action {
            Action::ForgetOtherEngine => {
                "Luna will delete only the registry entry and the chat list on this PC. The container and volume may still exist on the other Docker backend. You can remove them in Docker Desktop."
            }
            Action::ForgetMissingReceipt => {
                "Luna will delete the chat list on this PC and the registry entry. On the original Docker engine, Luna will remove resources with verified receipts, including the data volume. Unverified resources may remain."
            }
            Action::Recreate => {
                "Luna copies projects, home and accounts, including sign-ins and CLI history. Runtime sockets and FIFOs are skipped. Hard links across trees become separate files. The guest library, Luna settings, chats and helper records stay in the archive. Keep the old volume and PC chat list until you no longer need them."
            }
            Action::Remove if self.discard => {
                "Luna will skip the final Library export. Removing the volumes permanently discards unsaved edits, accounts, projects and Luna data. Luna also deletes the containers and local chat list."
            }
            Action::Remove => {
                "Luna will stop this environment if idle and save pending Library edits for review on This PC. If it cannot, removal stops unless you choose Discard. Removal deletes the containers, volumes including accounts and projects, and the local chat list."
            }
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(u(8.))
            .p(u(12.))
            .child(format!("{action} {}?", self.name))
            .child(format!("Docker volume: {}", self.volume))
            .child(if self.action == Action::Recreate { self.blockers.as_deref().unwrap_or(explanation) } else { explanation }.to_owned())
            .children(self.review.clone())
            .child(div().font_weight(gpui::FontWeight::BOLD).child(if self.action == Action::Recreate {
                "The old environment cannot start again."
            } else {
                "This cannot be undone."
            }));
        if self.action == Action::Remove {
            let weak = view.clone();
            body = body.child(ui::check(
                "environment-discard",
                &p,
                "Discard unsaved Library edits",
                self.discard,
                true,
                Rc::new(move |_, cx| {
                    let _ = weak.update(cx, |v, cx| {
                        v.discard = !v.discard;
                        cx.notify();
                    });
                }),
            ));
        }
        let buttons = div()
            .flex()
            .flex_none()
            .justify_end()
            .gap(u(6.))
            .p(u(8.))
            .child(ui::button("environment-cancel", &p, "Cancel", true, close.clone()))
            .children(self.submit.as_ref().map(|_| {
                ui::Button::new("environment-confirm", if self.discard { "Discard and remove" } else { action })
                    .danger()
                    .on_click(move |window, cx| {
                        let _ = view.update(cx, |v, cx| v.submit(window, cx));
                    })
                    .render(&p)
            }));
        let scroll = ui::scroll("environment-remove-scroll", &p, div().flex_1().min_h_0().child(body));
        ui::frame(
            &p,
            "environment-remove",
            if self.action == Action::Recreate {
                "Recreate environment"
            } else if forget {
                "Forget environment"
            } else {
                "Remove environment"
            },
            u(490.),
            close,
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(buttons),
        )
    }
}
