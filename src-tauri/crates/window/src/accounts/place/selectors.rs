//! Renaming the local folder and moving shared rules are separate choices.
use super::*;
use crate::{Targets, accounts::AccountRename, dto::LinkState, identity::Target};

pub(super) struct Question {
    request: AccountRename,
    revision: String,
    text: String,
    can_move: bool,
}

fn desktop(cx: &App) -> Result<Attachment, String> {
    let m = crate::target_models(&Target::ThisPc, cx)
        .filter(|m| m.core.read(cx).link().state == LinkState::Up)
        .ok_or("Wait for This PC to reconnect to check shared settings.")?;
    m.workspace.read(cx).unfrozen()?;
    Ok(Attachment::capture(&m.host))
}

#[derive(Default)]
struct Matches {
    old: Vec<String>,
    new: Vec<String>,
    unknown: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Registry {
    registry_error: Option<String>,
    environments: Vec<Registration>,
    #[serde(default)]
    pending_maintenance: Vec<String>,
}

#[derive(serde::Deserialize)]
struct Registration {
    id: String,
    name: String,
    status: String,
}

/// A registration can be missing from the workspace list while busy or
/// archived. Include it without starting anything or probing Docker.
async fn matches_on(request: &AccountRename, cx: &mut gpui::AsyncApp) -> Matches {
    use crate::dialogs::helpers::bounded;
    let mut found = Matches::default();
    let mut skip = std::collections::HashSet::new();
    if cx.update(|cx| crate::target_models(&Target::ThisPc, cx).is_some_and(|m| m.host.offers_environments())) {
        let listing = ask::<Registry>(&request.native, cmd::ENVIRONMENT_LIST, json!({}));
        match bounded(cx, listing).await {
            Ok(list) if list.registry_error.is_none() => {
                for row in list.environments {
                    let target = cx.update(|cx| {
                        cx.global::<Targets>().0.iter().find_map(|(name, m)| {
                            matches!(m.host.binding().target, Target::Docker(id) if id.as_str() == row.id).then(|| name.clone())
                        })
                    });
                    if target.is_none() || list.pending_maintenance.contains(&row.id) || row.status == "Archived" {
                        let name = target
                            .unwrap_or_else(|| if row.status == "Checking" { row.name } else { format!("{} ({})", row.name, row.status) });
                        found.unknown.push(name);
                        skip.insert(row.id);
                    }
                }
            }
            _ => found.unknown.push("environment registry unavailable".into()),
        }
    }
    let targets = cx.update(|cx| {
        cx.global::<Targets>()
            .0
            .iter()
            .filter_map(|(name, models)| {
                if matches!(models.host.binding().target, Target::Docker(id) if skip.contains(id.as_str())) {
                    return None;
                }
                let up = models.core.read(cx).link().state == LinkState::Up && models.workspace.read(cx).unfrozen().is_ok();
                Some((name.clone(), Attachment::capture(&models.host), up))
            })
            .collect::<Vec<_>>()
    });
    let clock = &*cx;
    for (name, rows) in futures::future::join_all(targets.into_iter().map(|(name, scope, up)| async move {
        let rows =
            if up { bounded(clock, ask::<Vec<crate::workspace::Account>>(&scope, cmd::LIST_ACCOUNTS, json!({}))).await.ok() } else { None };
        (name, rows)
    }))
    .await
    {
        let Some(rows) = rows else {
            found.unknown.push(name);
            continue;
        };
        let has = |key: &str| rows.iter().any(|a| a.provider == request.provider && a.name == key);
        if has(&request.from) {
            found.old.push(name.clone());
        }
        if has(&request.to) {
            found.new.push(name);
        }
    }
    found
}

fn describe(request: &AccountRename, provider: Provider, matches: Matches, found: &crate::accounts::SelectorReview, cx: &App) -> String {
    let here = crate::target_name(request.scope.target(), cx).unwrap_or("Unavailable");
    let (old, new) = (format!("{}/{}", provider.key(), request.from), format!("{}/{}", provider.key(), request.to));
    // The core's word for an account agents may not use.
    let rules = |items: &[String]| {
        items.iter().map(|rule| if rule == "agent block" { "kept from helpers" } else { rule.as_str() }).collect::<Vec<_>>().join(", ")
    };
    let places = |name: &str, places: &[String]| match places {
        [] => format!("No place Luna could check has a {name}."),
        places => format!("{name} is on {}.", places.join(", ")),
    };
    let mut text = format!("The account's folder on {here} is renamed. Luna also keeps some things by the name alone, for every place.\n");
    text.push_str(&format!("\n{}", places(&old, &matches.old)));
    if !found.from.is_empty() {
        text.push_str(&format!(" By that name: {}.", rules(&found.from)));
    }
    text.push_str(&format!("\n{}", places(&new, &matches.new)));
    if !found.to.is_empty() {
        text.push_str(&format!(" By that name: {}. The renamed account gets them.", rules(&found.to)));
    }
    if !matches.unknown.is_empty() {
        text.push_str(&format!("\nCould not check: {}.", matches.unknown.join(", ")));
    }
    if !found.from.is_empty() {
        text.push_str(&format!(
            "\n\nGive them to the new name, in every place that has an account of that name, or leave them with {old}: \
             the renamed account then no longer gets them."
        ));
    }
    text
}

impl Place {
    pub(super) fn rename_on(&mut self, scope: Attachment, a: &Account, to: &str, id: &Identity, cx: &mut Context<Self>) {
        if self.changing_root || self.mutating_account || self.choice.is_some() || !self.still_displayed_on(&scope) {
            return;
        }
        let native = match desktop(cx) {
            Ok(scope) => scope,
            Err(why) => {
                self.error = Some(why);
                cx.notify();
                return;
            }
        };
        let request =
            AccountRename { scope, native, provider: a.provider.into(), from: a.name.clone(), to: to.into(), identity: id.clone() };
        let check = request.review();
        self.mutating_account = true;
        let provider = a.provider;
        cx.spawn(async move |this, cx| {
            let result = check.await;
            let matches = if matches!(result, Ok(Some(_))) { matches_on(&request, cx).await } else { Matches::default() };
            let _ = this.update(cx, |v, cx| {
                if !v.still_displayed_on(&request.scope) {
                    return;
                }
                v.mutating_account = false;
                let of = Some(Sel::Account(v.target(), provider, request.from.clone()));
                match result {
                    Ok(Some(rules)) => {
                        if !desktop(cx).is_ok_and(|s| s.same(&request.native)) {
                            v.tell(of, Err(Attachment::CHANGED.into()), cx);
                            cx.notify();
                            return;
                        }
                        let text = describe(&request, provider, matches, &rules, cx);
                        let can_move = !rules.from.is_empty();
                        v.choice = Some(Rc::new(Question { request, revision: rules.revision, text, can_move }));
                    }
                    Ok(None) => v.submit(request, None, cx),
                    Err(why) => v.tell(of, Err(why), cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit(&mut self, request: AccountRename, choice: Option<(String, bool)>, cx: &mut Context<Self>) {
        let provider = Provider::ALL.into_iter().find(|p| request.provider == (*p).into());
        let of = provider.map(|provider| Sel::Account(self.target(), provider, request.from.clone()));
        if !self.still_displayed_on(&request.scope) || !desktop(cx).is_ok_and(|s| s.same(&request.native)) {
            self.tell(of, Err(Attachment::CHANGED.into()), cx);
            cx.notify();
            return;
        }
        let moved = provider.map(|provider| Moved::Renamed { provider, from: request.from.clone(), to: request.to.clone() });
        let answer = self.models.workspace.update(cx, |w, cx| w.rename_account_on_attachment(request, choice, cx));
        self.mutation(answer, of, moved, cx);
    }

    fn answer_selectors(&mut self, q: &Rc<Question>, action: Option<bool>, cx: &mut Context<Self>) {
        if !self.choice.as_ref().is_some_and(|active| Rc::ptr_eq(active, q)) {
            return;
        }
        self.choice = None;
        if let Some(moving) = action.filter(|moving| !moving || q.can_move) {
            self.submit(q.request.clone(), Some((q.revision.clone(), moving)), cx);
        }
        cx.notify();
    }

    pub(super) fn selector_question(&self, q: &Rc<Question>, p: &Palette) -> Div {
        let action = |answer| {
            let question = q.clone();
            self.act(move |v, _, cx| v.answer_selectors(&question, answer, cx))
        };
        let button = |button: Button, answer| button.on_click_rc(action(answer)).render(p).focusable().tab_stop(true);
        let go = if q.can_move { "Give them to the new name" } else { "Rename" };
        let buttons = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(u(6.))
            .child(button(Button::new("selectors-cancel", "Cancel"), None))
            .children(q.can_move.then(|| button(Button::new("selectors-keep", "Leave them with the old one"), Some(false))))
            .child(button(Button::new("selectors-move", go).gel(), Some(q.can_move)));
        let title = format!("Rename to {}", q.request.to);
        let body = div().flex().flex_col().min_h_0().child(div().id("selectors-text").overflow_y_scroll().min_h_0().child(q.text.clone()));
        ui::sheet(p, "selectors", title, u(510.), action(None), body, buttons)
    }

    #[cfg(test)]
    pub(crate) fn rules_question(&self) -> Option<&str> {
        self.choice.as_ref().map(|q| q.text.as_str())
    }

    #[cfg(test)]
    pub(crate) fn decide_rules(&mut self, moving: bool, cx: &mut Context<Self>) {
        if let Some(q) = self.choice.clone() {
            self.answer_selectors(&q, Some(moving), cx);
        }
    }
}
