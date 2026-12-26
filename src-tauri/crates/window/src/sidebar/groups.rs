//! A group always owns the same catalog, including while its link is down.
use super::*;

pub(super) const OFFLINE: &str = "This action needs a connection to this target.";

pub(super) fn connected(models: &Models, cx: &App) -> bool {
    models.host.attachment_current() && models.core.read(cx).link().state == LinkState::Up
}

pub(super) fn key(target: &Target, suffix: String) -> String {
    match target {
        Target::ThisPc => suffix,
        Target::Docker(id) => format!("env-{}-{suffix}", id.as_str()),
    }
}

pub(super) struct Group {
    pub name: String,
    pub target: Target,
    pub models: Models,
    pub folders: Vec<(Folder, Vec<Chat>)>,
    /// The listed number of each chat that has one.
    pub numbers: HashMap<String, usize>,
    pub folded: bool,
    focused: bool,
}

impl Group {
    pub(super) fn all(board: usize, cx: &App) -> Vec<Self> {
        let focused = crate::focused_models(cx);
        cx.global::<crate::Targets>()
            .0
            .iter()
            .map(|(name, models)| {
                let state = &models.workspace.read(cx).state;
                let focused = focused.as_ref().is_some_and(|m| m.workspace == models.workspace);
                Group {
                    name: name.clone(),
                    target: models.host.binding().target,
                    models: models.clone(),
                    folders: state
                        .folders_of_board(board)
                        .into_iter()
                        .map(|(f, chats)| (f.clone(), chats.into_iter().cloned().collect()))
                        .collect(),
                    numbers: if focused { state.numbered(board).into_iter().zip(1..).collect() } else { HashMap::new() },
                    folded: state.sidebar.folded,
                    focused,
                }
            })
            .collect()
    }
}

impl Sidebar {
    pub(crate) fn start_click(guest: Models) -> crate::kit::OnClick {
        Rc::new(move |_, cx| crate::environments::start_environment(guest.clone(), cx, |_| true))
    }

    pub(super) fn group_header(&self, p: &Palette, group: &Group, cx: &mut Context<Self>) -> AnyElement {
        let target = &group.target;
        let models = &group.models;
        let core = models.core.read(cx);
        let link = core.link();
        let start = &models.workspace.read(cx).environment_start;
        let pending = start.pending();
        let status = core.expected_shutdown.unwrap_or_else(|| if pending { "Starting…" } else { crate::link_label(models, cx) });
        let reason = match start {
            _ if core.expected_shutdown.is_some() || link.state == LinkState::Starting => None,
            crate::workspace::EnvironmentStart::Failed(why) => Some(format!("Start failed. {why}")),
            _ if !pending && !matches!(link.state, LinkState::Up | LinkState::Stopped | LinkState::Starting) => link.error.clone(),
            _ => None,
        };
        let ws = models.workspace.clone();
        let fold = key(target, "group-fold".into());
        let title = key(target, "group-title".into());
        let owner = models.clone();
        let can_start = connected(&self.models, cx) && !ws.read(cx).frozen() && !self.workspace().read(cx).frozen();
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(4.))
            .h(u(26.))
            .px(u(4.))
            .bg(if group.focused { p.raise } else { p.well })
            .rounded(u(4.))
            .child(
                div()
                    .id(SharedString::from(fold.clone()))
                    .selector(move || fold)
                    .cursor_pointer()
                    .flex_none()
                    .px(u(4.))
                    .child(if group.folded { "▸" } else { "▾" })
                    .on_click(move |_, _, cx| {
                        ws.update(cx, |w, cx| {
                            if !w.frozen() && w.loaded_yet() {
                                w.state.sidebar.folded = !w.state.sidebar.folded;
                                w.changed(cx);
                            }
                        })
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(title.clone()))
                    .selector(move || title)
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .tip(self.tips, p, vec![group.name.clone().into()])
                    .on_click(move |_, window, cx| crate::focus_target(owner.clone(), None, window, cx))
                    .child(group.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(u(11.))
                    .text_color(if connected(models, cx) { p.text_dim } else { p.text })
                    .when(pending, |d| {
                        let id = key(target, "group-starting".into());
                        d.selector(move || id)
                    })
                    .child(status),
            )
            .when(
                core.expected_shutdown.is_none() && !pending && link.state == LinkState::Stopped && matches!(target, Target::Docker(_)),
                |d| {
                    let owner = models.clone();
                    let id = key(target, "group-start".into());
                    d.child(Button::new(id, "Start").small().enabled(can_start).on_click_rc(Self::start_click(owner)).render(p).tip(
                        self.tips,
                        p,
                        vec![if can_start { "Start this environment" } else { "Wait for This PC and maintenance to finish." }.into()],
                    ))
                },
            );
        // In trouble, or its start failed: its page has what helps.
        let start_failed = matches!(start, crate::workspace::EnvironmentStart::Failed(_));
        let trouble = start_failed || !matches!(link.state, LinkState::Up | LinkState::Starting | LinkState::Stopped);
        let open = (matches!(target, Target::Docker(_)) && core.expected_shutdown.is_none() && !pending && trouble).then(|| {
            let name = group.name.clone();
            let open: crate::kit::OnClick = Rc::new(move |window, cx| {
                let name = name.clone();
                window.defer(cx, move |window, cx| crate::panels::open_environment(Some(name), window, cx));
            });
            crate::kit::link(key(target, "group-open".into()), p, "Open in Environments", true, open)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .mx(u(2.))
            // The scroll extent starts at the first child's bounds. Keep
            // the header gap inside those bounds so the last row fits.
            .pt(u(4.))
            .child(head)
            .children(reason.map(|text| div().px(u(5.)).py(u(2.)).text_size(u(12.)).text_color(p.text_dim).child(text)))
            .children(open.map(|link| div().flex().px(u(8.)).pb(u(2.)).text_size(u(12.)).child(link)))
            .into_any_element()
    }
}
