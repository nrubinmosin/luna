//! A folder picker for a Linux core. Names stay as guest strings: never
//! turn a guest pathname into a native PathBuf or ask the desktop to open it.

use crate::host::{Attachment, cmd};
use crate::kit::{self as ui, OnClick, Tipped};
use crate::models::Models;
use crate::panels::ask;
use crate::scale::u;
use crate::selector::Selector;
use gpui::{App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window, div};
use gpui_component::input::InputState;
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
    id: Option<String>,
}

fn name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && !s.contains('/') && s != "." && s != ".." && !s.chars().any(char::is_control)
}

pub(crate) fn absolute(s: &str) -> bool {
    s.starts_with('/') && s.len() <= 4096 && !s.chars().any(char::is_control) && s.split('/').all(|part| part != "." && part != "..")
}

fn in_projects(path: &str) -> bool {
    let projects = crate::SessionPaths::PROJECTS;
    path == projects || path.strip_prefix(projects).is_some_and(|tail| tail.starts_with('/'))
}

#[cfg(test)]
#[test]
fn placement_picker_stays_inside_projects() {
    assert!(in_projects("/home/agent/projects"));
    assert!(in_projects("/home/agent/projects/Shop"));
    assert!(!in_projects("/"));
    assert!(!in_projects("/home/agent/projects-other"));
}

impl Page {
    fn checked(self) -> Result<Self, String> {
        if absolute(&self.path)
            && self.parent.as_deref().is_none_or(absolute)
            && self.entries.len() <= 128
            && self.entries.iter().all(|n| name(n))
            && self.entries.windows(2).all(|pair| pair[0] < pair[1])
            && self.next.as_ref().is_none_or(|n| self.entries.last() == Some(n))
            && self.id.as_ref().is_none_or(|id| !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control))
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
    new_name: Option<Entity<InputState>>,
    page: Option<Page>,
    error: Option<String>,
    ask: u64,
    waiting: bool,
    creating: bool,
    allow_create: bool,
}

impl Browser {
    pub fn new(models: Models, initial: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let target = Attachment::capture(&models.host);
        let label = target.session_paths().abbreviate(initial).into_owned();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("~/projects").default_value(label));
        let mut picker = Self {
            models,
            target,
            field,
            new_name: None,
            page: None,
            error: None,
            ask: 0,
            waiting: false,
            creating: false,
            allow_create: true,
        };
        picker.browse(initial.to_owned(), None, cx);
        picker
    }

    pub(crate) fn existing(mut self) -> Self {
        self.allow_create = false;
        self
    }

    pub(crate) fn focus_path(&self, window: &mut Window, cx: &mut App) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    fn browse(&mut self, path: String, cursor: Option<String>, cx: &mut Context<Self>) {
        if self.target.ensure_current().is_err() || self.creating {
            return;
        }
        let path = self.target.session_paths().expand(&path).into_owned();
        if !path.is_empty() && !absolute(&path) {
            self.error = Some("Enter an absolute Linux folder path without . or .. parts, or begin it with ~/.".into());
            cx.notify();
            return;
        }
        if !self.allow_create && !path.is_empty() && !in_projects(&path) {
            self.error = Some("Choose a folder in ~/projects.".into());
            cx.notify();
            return;
        }
        self.ask += 1;
        self.waiting = true;
        self.error = None;
        self.new_name = None;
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
                    Ok(p) if v.allow_create || in_projects(&p.path) => v.page = Some(p),
                    Ok(_) => v.error = Some("Choose a folder in ~/projects.".into()),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose(&mut self, path: String, cx: &mut Context<Self>) {
        if self.target.ensure_current().is_err() || self.creating {
            return;
        }
        let path = self.target.session_paths().expand(&path).into_owned();
        if !self.allow_create && !in_projects(&path) {
            self.error = Some("Choose a folder in ~/projects.".into());
            cx.notify();
        } else if absolute(&path) {
            cx.emit(Picked(path));
        } else {
            self.error = Some("Enter an absolute Linux folder path without . or .. parts, or begin it with ~/.".into());
            cx.notify();
        }
    }

    fn project_page(&self) -> Option<(&str, &str)> {
        if !self.allow_create {
            return None;
        }
        let page = self.page.as_ref()?;
        if in_projects(&page.path) { Some((page.path.as_str(), page.id.as_deref()?)) } else { None }
    }

    pub(crate) fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.waiting || self.creating || self.project_page().is_none() {
            return;
        }
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        field.update(cx, |f, cx| f.focus(window, cx));
        self.new_name = Some(field);
        self.error = None;
        cx.notify();
    }

    #[cfg(any(test, luna_test, feature = "shots"))]
    pub(crate) fn drive_create(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.new_name {
            field.update(cx, |field, cx| field.set_value(name.to_owned(), window, cx));
            self.create(cx);
        }
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.waiting || self.creating || self.target.ensure_current().is_err() {
            return;
        }
        let (Some((parent, id)), Some(field)) = (self.project_page(), &self.new_name) else { return };
        let name = field.read(cx).value().to_string();
        let args = json!({"parent": parent, "parent_id": id, "name": name});
        let path = self.target.session_paths().child(parent, &name);
        let host = self.target.clone();
        self.creating = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let reply = ask::<()>(&host, cmd::PROJECT_FOLDER_CREATE, args).await;
            let _ = this.update(cx, |v, cx| {
                if host.ensure_current().is_err() {
                    return;
                }
                v.creating = false;
                match reply {
                    Ok(()) => v.choose(path, cx),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Enter in one of the fields: the folder named is made, or the path
    /// typed gone to. False where the keyboard is in neither.
    pub(crate) fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let on = |field: &Entity<InputState>, cx: &App| field.focus_handle(cx).contains_focused(window, cx);
        if self.new_name.as_ref().is_some_and(|name| on(name, cx)) {
            self.create(cx);
        } else if on(&self.field, cx) {
            self.browse(self.field.read(cx).value().to_string(), None, cx);
        } else {
            return false;
        }
        true
    }

    fn act(&self, cx: &Context<Self>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> OnClick {
        let this = cx.weak_entity();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |v, cx| f(v, window, cx));
        })
    }
}

/// A button of the browser's, a stop of the keyboard's while it takes a click.
fn button(id: &str, p: &crate::theme::Palette, label: &'static str, enabled: bool, click: OnClick) -> gpui::Stateful<gpui::Div> {
    let button = ui::button(id, p, label, enabled, click);
    if enabled { button.tab_index(0) } else { button }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.models.shell.read(cx).palette();
        let paths = self.target.session_paths();
        let idle = !self.waiting && !self.creating;
        let tips = ui::tips_on(window);
        let mut box_ = div().flex().flex_col().gap(u(4.)).selector(|| "guest-folders".into());
        if let Some(name) = &self.new_name {
            box_ = box_.child(
                div()
                    .flex()
                    .gap(u(4.))
                    .items_center()
                    .child(ui::field(&p, name, true).flex_1().min_w_0().selector(|| "guest-folder-name".into()))
                    .child(button("guest-folder-create", &p, "Create folder", idle, self.act(cx, |v, _, cx| v.create(cx))))
                    .child(button(
                        "guest-folder-cancel",
                        &p,
                        "Back to browsing",
                        idle,
                        self.act(cx, |v, _, cx| {
                            v.new_name = None;
                            v.error = None;
                            cx.notify();
                        }),
                    )),
            );
        } else if self.project_page().is_some() {
            box_ = box_.child(div().flex().justify_end().child(button(
                "guest-folder-new",
                &p,
                "New folder",
                idle,
                self.act(cx, Self::new_folder),
            )));
        }
        box_ = box_.child(
            div()
                .flex()
                .gap(u(4.))
                .items_center()
                .child(ui::field(&p, &self.field, true).flex_1().min_w_0())
                .child(button(
                    "guest-folder-go",
                    &p,
                    "Go",
                    idle,
                    self.act(cx, |v, _, cx| {
                        v.browse(v.field.read(cx).value().to_string(), None, cx);
                    }),
                ))
                .child(button(
                    "guest-folder-use",
                    &p,
                    "Use path",
                    idle,
                    self.act(cx, |v, _, cx| {
                        v.choose(v.field.read(cx).value().to_string(), cx);
                    }),
                )),
        );
        if let Some(page) = &self.page {
            let alt = |path: String, cursor: Option<String>| {
                self.act(cx, move |v, window, cx| {
                    if cursor.is_none() {
                        let label = v.target.session_paths().abbreviate(&path).into_owned();
                        v.field.update(cx, |f, cx| f.set_value(label, window, cx));
                    }
                    v.browse(path.clone(), cursor.clone(), cx);
                })
            };
            let current = page.path.clone();
            let mut rows = div().flex().flex_col().max_h(u(112.));
            for name in &page.entries {
                let path = self.target.session_paths().child(&page.path, name);
                let browse = alt(path.clone(), None);
                let tip = paths.full_display(&path).into_owned().into();
                let use_path = self.act(cx, move |v, _, cx| v.choose(path.clone(), cx));
                rows = rows.child(
                    ui::list::row(&p, false)
                        .id(gpui::SharedString::from(format!("guest-dir-{name}")))
                        .tip(tips, &p, vec![tip])
                        .child(div().flex_1().min_w_0().truncate().child(paths.full_display(name).into_owned()))
                        .child(button("guest-dir-browse", &p, "Open", idle, browse))
                        .child(button("guest-dir-select", &p, "Use", idle, use_path)),
                );
            }
            box_ = box_
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(4.))
                        .child(ui::target_path(&p, paths, &current).flex_1().id("guest-folder-path").tip(
                            tips,
                            &p,
                            vec![paths.full_display(&current).into_owned().into()],
                        ))
                        .child(button(
                            "guest-folder-current",
                            &p,
                            "Use this folder",
                            idle,
                            self.act(cx, move |v, _, cx| v.choose(current.clone(), cx)),
                        ))
                        .children(
                            page.parent
                                .as_ref()
                                .filter(|parent| self.allow_create || in_projects(parent))
                                .map(|parent| button("guest-folder-up", &p, "Up", idle, alt(parent.clone(), None))),
                        )
                        .children(
                            page.next
                                .as_ref()
                                .map(|next| button("guest-folder-next", &p, "More", idle, alt(page.path.clone(), Some(next.clone())))),
                        ),
                )
                .child(ui::scroll("guest-folders-list", &p, rows));
        }
        box_.children(self.error.as_ref().map(|e| {
            ui::note(&p, paths.display_message(e).into_owned()).id("guest-folder-error").selector(|| "guest-folder-error".into()).tip(
                tips,
                &p,
                vec![paths.full_display(e).into_owned().into()],
            )
        }))
    }
}
