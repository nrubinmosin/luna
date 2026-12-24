//! Explicit Start outside the panel. Only the native coordinator can start
//! a container and its core. The guest link will attach independently.
use super::Environments;
use crate::{
    dto::LinkState,
    host::Attachment,
    identity::Target,
    models::Models,
    panels::{ask, cmd},
};
use gpui::App;
use serde_json::json;

pub(crate) fn start_environment(guest: Models, cx: &mut App, wanted: impl FnOnce(&App) -> bool + 'static) {
    // A rendered Start can outlive its registration or its enabled state.
    // No path calls back into the initiating view while it is updating.
    let target = guest.host.binding().target;
    let Target::Docker(id) = &target else { return };
    if crate::target_models(&target, cx).is_none_or(|m| m.workspace != guest.workspace)
        || !guest.host.attachment_current()
        || guest.core.read(cx).link().state != LinkState::Stopped
        || guest.workspace.read(cx).environment_start.pending()
    {
        return;
    }
    let Some(native) = crate::target_models(&Target::ThisPc, cx) else { return };
    if native.core.read(cx).environment_pending(id.as_str(), crate::target_name(&target, cx)).is_some() {
        return;
    }
    let refusal = if native.core.read(cx).link().state != LinkState::Up || !native.host.attachment_current() {
        Some("Wait for This PC to reconnect.".to_owned())
    } else {
        native.workspace.read(cx).unfrozen().and_then(|_| guest.workspace.read(cx).unfrozen()).err()
    };
    if let Some(why) = refusal {
        guest.workspace.update(cx, |w, cx| w.finish_start(Some(why), cx));
        return;
    }
    let id = id.clone();
    let coordinator = Attachment::capture(&native.host);
    let (ready, saved) = futures::channel::oneshot::channel();
    guest.workspace.update(cx, |w, cx| {
        w.save_for_maintenance(
            cmd::ENVIRONMENT_START,
            move |result, _| {
                let _ = ready.send(result);
            },
            cx,
        )
    });
    // Finish the write fence even if the initiating dialog goes away.
    cx.spawn(async move |cx| {
        let result: Result<bool, String> = async {
            saved.await.map_err(|_| "The workspace closed.")??;
            let rows = ask::<Environments>(&coordinator, cmd::ENVIRONMENT_LIST, json!({"checkStatus":true,"id":id.as_str()})).await?;
            if let Some(why) = rows.registry_error {
                return Err(why);
            }
            let args = rows
                .environments
                .iter()
                .find(|r| r.id == id.as_str())
                .and_then(|row| row.lifecycle(rows.revision, cmd::ENVIRONMENT_START))
                .filter(|_| guest.host.attachment_current() && rows.available)
                .ok_or("It has changed meanwhile. Look at it in Environments.")?;
            if !cx.update(|cx| wanted(cx) && crate::target_models(&target, cx).is_some_and(|m| m.workspace == guest.workspace)) {
                return Ok(false);
            }
            ask::<Environments>(&coordinator, cmd::ENVIRONMENT_START, args).await?;
            Ok(true)
        }
        .await;
        cx.update(|cx| {
            if guest.host.attachment_current() {
                guest.workspace.update(cx, |w, cx| {
                    match result {
                        Ok(false) => w.environment_start = crate::workspace::EnvironmentStart::Idle,
                        Ok(true) => w.finish_start(None, cx),
                        Err(why) => w.finish_start(Some(why), cx),
                    }
                    w.thaw(cx);
                });
            }
        });
    })
    .detach();
}
