//! A chat ID has meaning only within its catalog. Keep native places as
//! strings so older readers skip guest objects instead of opening a
//! same-named local session. No text from a chat can select a target.
use super::{Board, Peek, WindowState};
use crate::identity::{EnvironmentId, Target};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Place {
    Local(String),
    Guest { environment: EnvironmentId, chat: String },
}

impl From<&str> for Place {
    fn from(id: &str) -> Self {
        Self::Local(id.to_owned())
    }
}
impl From<&String> for Place {
    fn from(id: &String) -> Self {
        Self::Local(id.clone())
    }
}
impl From<String> for Place {
    fn from(id: String) -> Self {
        Self::Local(id)
    }
}
impl From<&Place> for Place {
    fn from(p: &Place) -> Self {
        p.clone()
    }
}

impl Place {
    pub fn new(target: &Target, id: &str) -> Self {
        match target {
            Target::ThisPc => id.into(),
            Target::Docker(environment) => Self::Guest { environment: environment.clone(), chat: id.into() },
        }
    }
    pub fn id(&self) -> &str {
        match self {
            Self::Local(id) | Self::Guest { chat: id, .. } => id,
        }
    }
    pub fn local(&self) -> Option<&str> {
        match self {
            Self::Local(id) => Some(id),
            Self::Guest { .. } => None,
        }
    }
    pub fn target(&self) -> Target {
        match self {
            Self::Local(_) => Target::ThisPc,
            Self::Guest { environment, .. } => Target::Docker(environment.clone()),
        }
    }
}

impl WindowState {
    /// Merge once, after both catalogs have loaded. Keep the original
    /// guest layouts in their catalog as a rollback copy. Conflicts take
    /// a free slot in that layout or stay available in the chat list.
    pub(crate) fn merge(&mut self, environment: &EnvironmentId, guest: &Self) -> bool {
        let target = Target::Docker(environment.clone());
        // Migration is once per environment. Validation is once per
        // successful read, even for places from later window saves.
        let pruned = self.clear_places(|p| p.target() == target && guest.find(p.id()).is_none());
        if self.merged.contains(environment) {
            return pruned;
        }
        let adopt =
            self.folders.is_empty() && self.board == 0 && self.boards.iter().all(|b| *b == Board::blank(1)) && !guest.folders.is_empty();
        let active = self.seat(self.active_pane).cloned();
        let peek = self.peeked_chat().cloned();
        for (dst, src) in self.boards.iter_mut().zip(&guest.boards) {
            let blank = *dst == Board::blank(1);
            let mut live = dst.seated();
            for chat in src.seated().iter().filter_map(Place::local) {
                let p = Place::new(&target, chat);
                if !live.contains(&p) {
                    live.push(p);
                }
            }
            if blank {
                dst.layout = src.layout;
            }
            for (n, slots) in dst.slots.iter_mut().enumerate() {
                let from = &src.slots[n];
                if n > 0 && slots.iter().all(Option::is_none) && dst.splits[n - 1] == super::Splits::default() {
                    dst.splits[n - 1] = src.splits[n - 1];
                }
                // Give exact positions priority over displaced seats.
                for displaced in [false, true] {
                    for (i, old) in from.iter().take(n + 1).enumerate() {
                        let Some(id) = old.as_ref().and_then(Place::local) else { continue };
                        let p = Place::new(&target, id);
                        if slots.contains(&Some(p.clone())) {
                            continue;
                        }
                        if slots[i].is_none() {
                            slots[i] = Some(p);
                        } else if displaced && let Some(slot) = slots[..=n].iter_mut().find(|s| s.is_none()) {
                            *slot = Some(p);
                        }
                    }
                }
            }
            // Prefer a layout that shows both live sets if it can do so
            // without displacing a remembered chat.
            if !blank && !live.is_empty() && live.len() <= 4 {
                let size = dst.layout().max(live.len());
                let slots = &mut dst.slots[size - 1][..size];
                let missing: Vec<_> = live.into_iter().filter(|p| !slots.iter().flatten().any(|q| q == p)).collect();
                if missing.len() <= slots.iter().filter(|s| s.is_none()).count() {
                    for (slot, place) in slots.iter_mut().filter(|s| s.is_none()).zip(missing) {
                        *slot = Some(place);
                    }
                    dst.layout = size as u8;
                }
            }
        }
        if adopt {
            self.board = guest.board;
            self.active_pane = guest.active_pane;
            self.auto_tile = guest.auto_tile;
        } else if let Some(i) = active.and_then(|p| self.pane_of(p)) {
            self.active_pane = i;
        }
        if let Some(place) = peek {
            self.peek = Some(self.pane_of(&place).map_or(Peek::Chat(place), Peek::Pane));
        }
        self.merged.push(environment.clone());
        true
    }

    /// A complete registry also covers places loaded after a removal
    /// and places whose migration marker could not be read.
    pub(crate) fn retain_registered(&mut self, registered: &[EnvironmentId]) -> bool {
        let missing: std::collections::HashSet<_> = self
            .merged
            .iter()
            .chain(self.new_chat.last_environment.as_ref())
            .chain(self.boards.iter().flat_map(|b| b.slots.iter().flatten().flatten()).filter_map(|place| match place {
                Place::Guest { environment, .. } => Some(environment),
                _ => None,
            }))
            .filter(|id| !registered.contains(id))
            .cloned()
            .collect();
        for id in &missing {
            self.forget_target(&Target::Docker(id.clone()));
        }
        !missing.is_empty()
    }

    /// Removal leaves the other targets' panes, sizes and focus alone.
    pub(crate) fn forget_target(&mut self, target: &Target) -> bool {
        let Target::Docker(id) = target else { return false };
        let before = self.merged.len();
        self.merged.retain(|e| e != id);
        let mut changed = before != self.merged.len();
        if self.new_chat.last_environment.as_ref() == Some(id) {
            self.new_chat.last_environment = None;
            changed = true;
        }
        if matches!(&self.peek, Some(Peek::Vacant(t)) if t == target) {
            self.peek = None;
            changed = true;
        }
        self.clear_places(|p| p.target() == *target) || changed
    }

    fn clear_places(&mut self, remove: impl Fn(&Place) -> bool) -> bool {
        let mut changed = false;
        if self.peeked_chat().is_some_and(&remove) {
            self.peek = None;
            changed = true;
        }
        for slot in self.boards.iter_mut().flat_map(|b| b.slots.iter_mut().flatten()) {
            if slot.as_ref().is_some_and(&remove) {
                *slot = None;
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Split, Splits};
    use serde_json::json;

    fn old(layout: usize) -> WindowState {
        let mut v = serde_json::to_value(crate::demo::chats_state(layout, true)).unwrap();
        v.as_object_mut().unwrap().remove("activePane");
        v["active"] = json!(if layout == 1 { "c-parser" } else { "c-codex" });
        let (s, lost) = WindowState::read(&v).unwrap();
        assert!(!lost.any());
        s
    }

    #[test]
    fn legacy_layouts_survive_migration_and_old_readers_ignore_guest_slots() {
        let mut native = old(1);
        let mut guest = old(1);
        let env = EnvironmentId::try_from("a".repeat(32)).unwrap();
        let other = EnvironmentId::try_from("b".repeat(32)).unwrap();
        let target = Target::Docker(env.clone());
        native.set_split(0, 2, Split::Col, 0.65);
        guest.set_split(1, 4, Split::RowL, 0.37);
        guest.boards[1].slots[3][2] = Some("c-codex".into());
        let rollback = guest.clone();
        assert!(native.merge(&env, &guest));
        assert_eq!(native.layout(), 2);
        assert_eq!(native.home_chat(), Some(&Place::from("c-parser")));
        assert_eq!(native.seat(1), Some(&Place::new(&target, "c-parser")));
        assert_eq!(native.current().splits().col, 0.65);
        assert_eq!(native.boards[1].splits[2].row_l, 0.37);
        assert_eq!(native.boards[1].slots[3][2], Some(Place::new(&target, "c-codex")));
        assert_eq!(guest, rollback);
        native.active_pane = 1;
        let v: serde_json::Value = serde_json::from_str(&native.to_text()).unwrap();
        // v0.27.1 read_board takes only as_str() in each position.
        assert_eq!(v["boards"][0]["slots"][1][0].as_str(), Some("c-parser"));
        assert!(v["boards"][0]["slots"][1][1].as_str().is_none());
        let (mut again, lost) = WindowState::read(&v).unwrap();
        assert!(!lost.any());
        assert_eq!(again, native);
        assert!(!again.merge(&env, &guest));
        assert!(again.merge(&other, &guest));
        assert_eq!(again.layout(), 3);
        assert_eq!(again.home_chat(), Some(&Place::new(&target, "c-parser")));
        again.merged.clear();
        assert!(again.retain_registered(std::slice::from_ref(&other)));
        assert!(!again.retain_registered(std::slice::from_ref(&other)));
        assert_eq!(again.layout(), 3);
        assert!(again.seat(1).is_none());
        assert_eq!(again.seat(2).unwrap().target(), Target::Docker(other));
        assert_eq!(again.seat(0).unwrap().target(), Target::ThisPc);
    }

    #[test]
    fn blank_window_inherits_guest_focus_and_full_layouts_keep_conflicts_listed() {
        let mut native = WindowState::default();
        let env = EnvironmentId::try_from("b".repeat(32)).unwrap();
        let mut guest = old(4);
        guest.set_split(0, 4, Split::RowR, 0.6);
        assert!(native.merge(&env, &guest));
        assert_eq!(native.active_pane, 1);
        assert_eq!(native.home_chat().unwrap().id(), "c-codex");
        assert_eq!(native.current().splits(), Splits::default().with(Split::RowR, 0.6));
        let before = native.boards.clone();
        let other = EnvironmentId::try_from("c".repeat(32)).unwrap();
        let mut more = old(4);
        more.boards[0].slots[0][0] = Some("c-site".into());
        assert!(native.merge(&other, &more));
        assert_eq!(native.current().live(), before[0].live());
        assert!(more.find("c-parser").is_some());
        assert_eq!(more.current().live()[0], Some("c-parser".into()));
        native.clear_board(0);
        let (mut back, _) = WindowState::read(&serde_json::from_str(&native.to_text()).unwrap()).unwrap();
        assert!(!back.merge(&other, &more));
        assert!(back.shown().is_empty());
    }

    #[test]
    fn damaged_slots_do_not_discard_neighbors_or_route_a_guest_as_local() {
        let mut v = serde_json::to_value(old(2)).unwrap();
        v["boards"][0]["slots"][1][1] = json!({"environment":"bad","chat":"c-parser"});
        let (s, lost) = WindowState::read(&v).unwrap();
        assert!(lost.boards);
        assert!(s.seat(1).is_none());
        assert_eq!(s.seat(0).unwrap().id(), "c-parser");
        assert!(s.find("c-codex").is_some());
        assert!(WindowState::read(&json!("unreadable")).is_none());
        let env = EnvironmentId::try_from("a".repeat(32)).unwrap();
        let mut guest = old(2);
        guest.boards[0].slots[1][1] = Some(Place::new(&Target::Docker(EnvironmentId::try_from("f".repeat(32)).unwrap()), "c-parser"));
        let mut native = WindowState::default();
        native.merge(&env, &guest);
        assert!(native.seat(1).is_none());
        assert_eq!(native.seat(0).unwrap().target(), Target::Docker(env));
    }
}
