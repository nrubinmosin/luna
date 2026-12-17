use super::{Dialog, DialogLayer, Layer};
use crate::kit::{self as ui, OnClick};
use crate::models::Models;
use crate::scale::u;
use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, WeakEntity, Window, div};
use std::rc::Rc;

type Submit = Box<dyn FnOnce(bool, &mut App)>;

pub(crate) enum Action {
    Stop,
    Remove,
    Update { refresh: bool },
    Forget { resources: Vec<String>, engine: ForgetEngine },
}

pub(crate) enum ForgetEngine {
    Current,
    Other,
    Unavailable,
}

pub(crate) struct View {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    name: String,
    volume: String,
    action: Action,
    discard: bool,
    submit: Option<Submit>,
}

pub(crate) fn open(
    name: String,
    volume: String,
    action: Action,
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
        let view = cx.new(|_| View { models, layer, name, volume, action, discard: false, submit: Some(Box::new(submit)) });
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
        let (action, title) = match &self.action {
            Action::Stop => ("Stop", "Stop environment"),
            Action::Remove => ("Remove", "Remove environment"),
            Action::Update { refresh: true } => ("Refresh", "Refresh environment"),
            Action::Update { refresh: false } => ("Update", "Update environment"),
            Action::Forget { .. } => ("Forget", "Forget environment"),
        };
        let removal = matches!(self.action, Action::Remove);
        let forget = matches!(self.action, Action::Forget { .. });
        let explanation = match &self.action {
            Action::Stop => "Luna will stop this environment if it is idle. You can start it again from Settings or the sidebar.",
            Action::Update { .. } => {
                "Luna will replace the environment container if it is idle. Its accounts and projects stay in their volumes."
            }
            Action::Forget { .. } => "Luna will delete only the registration and chat list on this PC.",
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
            .child(explanation)
            .children((!forget).then_some("Open terminals in this environment, and anything started in them, will be closed."))
            .children((forget || removal).then(|| div().font_weight(gpui::FontWeight::BOLD).child("This cannot be undone.")));
        if let Action::Forget { resources, engine } = &self.action {
            let note = match engine {
                ForgetEngine::Current => {
                    "Docker containers and volumes, including any accounts and projects they contain, stay in Docker Desktop."
                }
                ForgetEngine::Other => {
                    "These resources may remain on the previous Docker engine. Luna cannot check whether anything is running there."
                }
                ForgetEngine::Unavailable => {
                    "Luna has no volume creation receipt. Docker is unavailable, so Luna cannot check whether these resources exist or are running."
                }
            };
            body = body.child(note).child("Docker resource names").children(resources.iter().cloned());
        } else if removal {
            let weak = view.clone();
            body = body.child(format!("Docker data volume {}", self.volume)).child(ui::check(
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
                let button = ui::Button::new("environment-confirm", if self.discard { "Discard and remove" } else { action });
                let button = if removal || forget { button.danger() } else { button.gel() };
                button
                    .on_click(move |window, cx| {
                        let _ = view.update(cx, |v, cx| v.submit(window, cx));
                    })
                    .render(&p)
            }));
        let scroll = ui::scroll("environment-remove-scroll", &p, div().flex_1().min_h_0().child(body));
        ui::frame(
            &p,
            "environment-remove",
            title,
            u(490.),
            close,
            div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(buttons),
        )
    }
}
