//! The Luna and CLI IDs offered by chat menus and copied to the desktop.

use crate::kit::MenuItem;
use crate::models::Models;
use crate::state::{Chat, Place};
use gpui::{AppContext, Context};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChatId {
    Luna,
    Session,
}

impl ChatId {
    pub(crate) fn item(self) -> (&'static str, &'static str) {
        match self {
            Self::Luna => ("copy-luna-id", "Copy Luna ID"),
            Self::Session => ("copy-session-id", "Copy session ID"),
        }
    }

    fn value(self, chat: &Chat) -> Option<&str> {
        match self {
            Self::Luna => Some(&chat.id),
            Self::Session => chat.session_id.as_deref(),
        }
    }

    pub(crate) fn decorate(self, item: MenuItem, chat: &Chat, tips: bool, show_hint: bool) -> MenuItem {
        let Some(id) = self.value(chat) else { return item.enabled(false) };
        let hint = show_hint.then(|| {
            let mut chars = id.chars();
            let mut hint: String = chars.by_ref().take(6).collect();
            if chars.next().is_some() {
                hint.push('…');
            }
            hint.into()
        });
        item.hint(hint).truncate(tips, vec![id.to_owned().into()])
    }

    pub(crate) fn copy<T: 'static>(self, owner: &Models, place: &Place, cx: &Context<T>) {
        let Some(id) = owner.workspace.read(cx).state.find(place.id()).and_then(|chat| self.value(chat)) else { return };
        let written = owner.host.write_clipboard_text(id.to_owned());
        cx.background_spawn(async move {
            if let Err(e) = written.await {
                log::warn!("{}: {e}", self.item().1);
            }
        })
        .detach();
    }
}
