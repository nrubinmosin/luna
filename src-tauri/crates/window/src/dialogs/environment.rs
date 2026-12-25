//! What is asked about an environment: before it is stopped, updated,
//! removed or taken off the list, and the name of a new one. Enter answers
//! none of the first four.
use super::{Dialog, DialogLayer, Layer};
use crate::kit::{self as ui, OnClick, Tone};
use crate::models::Models;
use crate::scale::u;
use crate::selector::Selector;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled, Subscription, WeakEntity, Window,
    div,
};
use gpui_component::input::{InputEvent, InputState};
use std::rc::Rc;

/// What an environment is, for who has none yet or makes another.
pub(crate) const WHAT: &str = "An environment is a separate Linux in Docker, with its own projects, accounts and tools. By itself it does not see the files of This PC.";
pub(crate) const FIRST: &str = "The first one downloads a large image. That can take some minutes.";

type Submit = Box<dyn FnOnce(bool, &mut App)>;
/// Makes one of this name, or says why not.
type Make = Rc<dyn Fn(&str, &mut App) -> Result<(), String>>;

pub(crate) enum Question {
    Stop,
    Update,
    /// `again`: a removal that broke off is finished.
    Remove {
        volume: String,
        again: bool,
    },
    Forget {
        resources: Vec<String>,
        engine: Engine,
    },
}

/// The Docker engine what is left stays in.
pub(crate) enum Engine {
    Current,
    Other,
    Unavailable,
}

impl Question {
    fn title(&self, name: &str) -> String {
        match self {
            Question::Stop => format!("Stop {name}?"),
            Question::Update => format!("Update {name}?"),
            Question::Remove { .. } => format!("Remove {name}?"),
            Question::Forget { .. } => format!("Take {name} off the list?"),
        }
    }

    fn yes(&self) -> &'static str {
        match self {
            Question::Stop => "Stop",
            Question::Update => "Update",
            Question::Remove { .. } => "Remove",
            Question::Forget { .. } => "Forget it",
        }
    }

    fn for_good(&self) -> bool {
        matches!(self, Question::Remove { .. } | Question::Forget { .. })
    }
}

pub(crate) struct View {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    name: String,
    question: Question,
    drop_edits: bool,
    submit: Option<Submit>,
}

/// Asks, unless another dialog is up; `submit` is told whether the
/// environment's unsaved Library edits are let go of.
pub(crate) fn ask(name: String, question: Question, submit: impl FnOnce(bool, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        if l.open.is_some() {
            return;
        }
        let models = l.models.clone();
        let layer = cx.weak_entity();
        let view = cx.new(|_| View { models, layer, name, question, drop_edits: false, submit: Some(Box::new(submit)) });
        l.show(Dialog::Environment(view), window, cx);
    });
}

fn closing(layer: &WeakEntity<DialogLayer>) -> OnClick {
    let layer = layer.clone();
    Rc::new(move |window, cx| {
        let _ = layer.update(cx, |l, cx| l.close(window, cx));
    })
}

fn foot(p: &crate::theme::Palette, close: OnClick, yes: Option<AnyElement>) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .gap(u(8.))
        .px(u(12.))
        .py(u(8.))
        .child(ui::button("environment-cancel", p, "Cancel", true, close))
        .children(yes)
}

impl View {
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(submit) = self.submit.take() else { return };
        let _ = self.layer.update(cx, |l, cx| l.close(window, cx));
        submit(self.drop_edits, cx);
    }

    pub(super) fn says(&self) -> Vec<String> {
        let only_idle =
            |what: &str| format!("Luna {what} it only while no chat is open in it, even an idle one, and no helper is at work.");
        match &self.question {
            Question::Stop => {
                vec!["Its terminals close, with all that was started in them. Nothing in it is deleted.".into(), only_idle("stops")]
            }
            Question::Update => vec![
                "Luna replaces its container. Its accounts, projects and folders stay.".into(),
                "Tools you installed outside its home folder are gone after that.".into(),
                format!("Its terminals close. {}", only_idle("updates")),
            ],
            Question::Remove { volume, again } => {
                let edits = if self.drop_edits {
                    "Library edits made in it that are not saved yet are lost with it."
                } else {
                    "Its Library edits are first saved for your review. If that fails, the removal stops."
                };
                let mut says = vec![
                    "This deletes its projects, its accounts and all it holds, and its list of chats on This PC.".into(),
                    format!("Docker volume: {volume}. {edits}"),
                ];
                if !again {
                    says.push(format!("Its terminals close. {}", only_idle("removes")));
                }
                says
            }
            Question::Forget { resources, engine } => {
                let stays = match engine {
                    Engine::Current => "What it has in Docker stays there, with any accounts and projects in it:",
                    Engine::Other => "What it has may still be in the other Docker engine. Luna cannot tell whether anything runs there:",
                    Engine::Unavailable => "Docker does not answer, so Luna cannot tell whether this exists or runs there:",
                };
                let mut says = vec![format!("Luna forgets it and its list of chats. {stays}")];
                says.extend(resources.iter().cloned());
                says.push("Luna cannot take it back in.".into());
                says
            }
        }
    }
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let close = closing(&self.layer);
        let view = cx.weak_entity();
        let mut body = div().flex().flex_col().gap(u(8.)).p(u(12.)).children(self.says().into_iter().map(|line| div().child(line)));
        if self.question.for_good() {
            body = body.child(div().font_weight(FontWeight::BOLD).child("It cannot be undone."));
        }
        if matches!(self.question, Question::Remove { .. }) {
            let weak = view.clone();
            let flip: OnClick = Rc::new(move |_, cx| {
                let _ = weak.update(cx, |v, cx| {
                    v.drop_edits = !v.drop_edits;
                    cx.notify();
                });
            });
            body =
                body.child(ui::check("environment-discard", &p, "Remove it without saving its Library edits", self.drop_edits, true, flip));
        }
        let yes = self.submit.is_some().then(|| {
            let button = ui::Button::new("environment-confirm", self.question.yes());
            let button = if self.question.for_good() { button.danger() } else { button.gel() };
            let press = move |window: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |v, cx| v.submit(window, cx));
            };
            button.on_click(press).render(&p).into_any_element()
        });
        let scroll = ui::scroll("environment-ask-scroll", &p, div().flex_1().min_h_0().child(body));
        let whole = div().flex().flex_col().flex_1().min_h_0().child(scroll).child(ui::fade(&p)).child(foot(&p, close.clone(), yes));
        ui::frame(&p, "environment-ask", self.question.title(&self.name), u(490.), close, whole)
    }
}

/// The name of a new environment.
pub(crate) struct New {
    models: Models,
    layer: WeakEntity<DialogLayer>,
    name: Entity<InputState>,
    problem: Option<String>,
    make: Make,
    _sub: Subscription,
}

/// Asks for a new environment's name; `make` makes it, or says why not.
pub(crate) fn new(make: Make, window: &mut Window, cx: &mut App) {
    let Some(layer) = cx.try_global::<Layer>().and_then(|l| l.0.upgrade()) else { return };
    layer.update(cx, |l, cx| {
        if l.open.is_some() {
            return;
        }
        let models = l.models.clone();
        let layer = cx.weak_entity();
        let name = name_field(window, cx);
        let view = cx.new(|cx| {
            let sub = cx.subscribe_in(&name, window, |v: &mut New, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => v.submit(window, cx),
                InputEvent::Change => {
                    v.problem = None;
                    cx.notify();
                }
                _ => {}
            });
            New { models, layer, name: name.clone(), problem: None, make, _sub: sub }
        });
        l.show(Dialog::NewEnvironment(view), window, cx);
        name.update(cx, |field, cx| field.focus(window, cx));
    });
}

pub(crate) fn name_field(window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder("Such as dev-box"))
}

impl New {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        match (self.make.clone())(&name, cx) {
            Ok(()) => {
                let _ = self.layer.update(cx, |l, cx| l.close(window, cx));
            }
            Err(why) => {
                self.problem = Some(why);
                // Create has the focus after a click: back to the name.
                self.name.update(cx, |field, cx| field.focus(window, cx));
                cx.notify();
            }
        }
    }
}

impl Render for New {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let close = closing(&self.layer);
        let view = cx.weak_entity();
        let create: OnClick = Rc::new(move |window, cx| {
            let _ = view.update(cx, |v, cx| v.submit(window, cx));
        });
        let field = div()
            .flex()
            .items_center()
            .gap(u(10.))
            .child(div().flex_none().font_weight(FontWeight::BOLD).child("Name"))
            .child(ui::field(&p, &self.name, true).flex_1().selector(|| "environment-new-name".into()));
        let problem = self.problem.clone().map(|why| ui::alert(&p, Tone::Trouble, why).selector(|| "environment-new-problem".into()));
        let body =
            div().flex().flex_col().gap(u(8.)).p(u(12.)).child(div().text_color(p.text_dim).child(WHAT)).child(field).children(problem);
        let yes = ui::primary("environment-create", &p, "Create", true, create).into_any_element();
        let whole = div().flex().flex_col().flex_1().min_h_0().child(body).child(ui::fade(&p)).child(foot(&p, close.clone(), Some(yes)));
        ui::frame(&p, "environment-new", "New environment", u(460.), close, whole)
    }
}
