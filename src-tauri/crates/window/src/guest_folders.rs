//! A folder picker for a Linux core. Names stay as guest strings: never
//! turn a guest pathname into a native PathBuf or ask the desktop to open it.

use crate::host::{Attachment, cmd};
use crate::kit::{self as ui, OnClick};
use crate::models::Models;
use crate::panels::ask;
use crate::scale::u;
use crate::selector::Selector;
use gpui::{App, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window, div};
use gpui_component::input::{Input, InputState};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::rc::Rc;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Page {
    path: String,
    parent: Option<String>,
    entries: Vec<String>,
    next: Option<String>,
}

fn name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && !s.contains('/') && s != "." && s != ".." && !s.chars().any(char::is_control)
}

fn absolute(s: &str) -> bool {
    s.starts_with('/') && s.len() <= 4096 && !s.chars().any(char::is_control) && s.split('/').all(|part| part != "." && part != "..")
}

impl Page {
    fn checked(self) -> Result<Self, String> {
        if absolute(&self.path)
            && self.parent.as_deref().is_none_or(absolute)
            && self.entries.len() <= 128
            && self.entries.iter().all(|n| name(n))
            && self.entries.windows(2).all(|pair| pair[0] < pair[1])
            && self.next.as_ref().is_none_or(|n| self.entries.last() == Some(n))
            && serde_json::to_vec(&self).is_ok_and(|v| v.len() <= 32 * 1024)
        {
            Ok(self)
        } else {
            Err("Invalid environment folder page".into())
        }
    }
}

pub(crate) struct Picked(pub String);
impl gpui::EventEmitter<Picked> for Browser {}

pub(crate) struct Browser {
    models: Models,
    target: Attachment,
    field: Entity<InputState>,
    page: Option<Page>,
    error: Option<String>,
    ask: u64,
    waiting: bool,
}

impl Browser {
    pub fn new(models: Models, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let target = Attachment::capture(&models.host);
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("/absolute/path").default_value(initial.to_owned()));
        let mut picker = Self { models, target, field, page: None, error: None, ask: 0, waiting: false };
        picker.browse(initial.to_owned(), None, cx);
        picker
    }

    pub(crate) fn focus_path(&self, window: &mut Window, cx: &mut App) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    fn browse(&mut self, path: String, cursor: Option<String>, cx: &mut Context<Self>) {
        if self.target.ensure_current().is_err() {
            return;
        }
        self.ask += 1;
        self.waiting = true;
        self.error = None;
        cx.notify();
        let (host, ask_id) = (self.target.clone(), self.ask);
        cx.spawn(async move |this, cx| {
            let reply = ask::<Page>(&host, cmd::FOLDER_CHILDREN, json!({"path": path, "cursor": cursor})).await.and_then(Page::checked);
            let _ = this.update(cx, |v, cx| {
                if host.ensure_current().is_err() || v.ask != ask_id {
                    return;
                }
                v.waiting = false;
                match reply {
                    Ok(p) => v.page = Some(p),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose(&mut self, path: String, cx: &mut Context<Self>) {
        if self.target.ensure_current().is_err() {
            return;
        }
        if absolute(&path) {
            cx.emit(Picked(path));
        } else {
            self.error = Some("Enter an absolute Linux folder path without . or .. parts.".into());
            cx.notify();
        }
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |_, cx| {
            let _ = this.update(cx, |v, cx| f(v, cx));
        })
    }
}

impl Render for Browser {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let mut box_ = div().flex().flex_col().gap(u(4.)).selector(|| "guest-folders".into());
        box_ = box_.child(
            div()
                .flex()
                .gap(u(4.))
                .items_center()
                .child(ui::field(&p, Input::new(&self.field).appearance(false)).flex_1().min_w_0())
                .child(ui::button(
                    "guest-folder-go",
                    &p,
                    "Go",
                    !self.waiting,
                    self.act(cx, |v, cx| {
                        v.browse(v.field.read(cx).value().to_string(), None, cx);
                    }),
                ))
                .child(ui::button(
                    "guest-folder-use",
                    &p,
                    "Use path",
                    true,
                    self.act(cx, |v, cx| {
                        v.choose(v.field.read(cx).value().to_string(), cx);
                    }),
                )),
        );
        if let Some(page) = &self.page {
            let alt = |path: String, cursor: Option<String>| self.act(cx, move |v, cx| v.browse(path.clone(), cursor.clone(), cx));
            let current = page.path.clone();
            let mut rows = div().flex().flex_col().max_h(u(112.));
            for name in &page.entries {
                let path = self.target.session_paths().child(&page.path, name);
                let browse = alt(path.clone(), None);
                let use_path = self.act(cx, move |v, cx| v.choose(path.clone(), cx));
                rows = rows.child(
                    ui::list::row(&p, false)
                        .id(gpui::SharedString::from(format!("guest-dir-{name}")))
                        .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                        .child(ui::button("guest-dir-browse", &p, "Open", !self.waiting, browse))
                        .child(ui::button("guest-dir-select", &p, "Use", true, use_path)),
                );
            }
            box_ = box_
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(4.))
                        .child(ui::path_text(&p, current.clone()).flex_1())
                        .child(ui::button(
                            "guest-folder-current",
                            &p,
                            "Use this folder",
                            true,
                            self.act(cx, move |v, cx| v.choose(current.clone(), cx)),
                        ))
                        .children(
                            page.parent
                                .as_ref()
                                .map(|parent| ui::button("guest-folder-up", &p, "Up", !self.waiting, alt(parent.clone(), None))),
                        )
                        .children(page.next.as_ref().map(|next| {
                            ui::button("guest-folder-next", &p, "More", !self.waiting, alt(page.path.clone(), Some(next.clone())))
                        })),
                )
                .child(ui::scroll("guest-folders-list", &p, rows));
        }
        box_.children(self.error.as_ref().map(|e| ui::note(&p, e.clone())))
    }
}
