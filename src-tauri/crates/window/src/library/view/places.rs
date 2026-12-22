//! Placement reads each connected environment through its own attachment.
//! The Library editor and the shared settings use the native model.

use super::*;
use crate::dto::LinkState;
use crate::guest_folders::{Browser, Picked};
use crate::identity::Target;
use std::collections::HashMap;

#[derive(Clone)]
pub(super) struct Place {
    pub scope: Attachment,
    pub library: Entity<Library>,
}

impl Place {
    pub fn guest(&self) -> bool {
        matches!(self.scope.target(), Target::Docker(_))
    }

    fn same(&self, other: &Self) -> bool {
        self.scope.same(&other.scope) && self.library == other.library
    }
}

pub(super) struct GuestPlace {
    pub(super) place: Place,
    /// It took a delivery while it was busy, and is read again after.
    stale: bool,
    _observe: Subscription,
}

pub(super) struct FolderBrowser {
    place: Place,
    browser: Entity<Browser>,
    _picked: Subscription,
}

pub(super) type GuestPlaces = HashMap<Target, GuestPlace>;

impl LibraryPanel {
    pub(super) fn reconcile_places(&mut self, cx: &mut Context<Self>) {
        let current: Vec<_> = cx
            .try_global::<crate::Targets>()
            .into_iter()
            .flat_map(|t| t.0.iter())
            .filter(|(_, m)| m.core.read(cx).link().state == LinkState::Up && matches!(m.host.binding().target, Target::Docker(_)))
            .map(|(_, m)| Attachment::capture(&m.host))
            .filter(|scope| scope.ensure_current().is_ok())
            .collect();
        self.guest_places.retain(|_, entry| current.iter().any(|scope| scope.same(&entry.place.scope)));
        for scope in current {
            let target = scope.target().clone();
            self.guest_places.entry(target).or_insert_with(|| {
                let library = cx.new(|cx| {
                    let mut library = Library::new(scope.clone());
                    library.load_folders(cx).detach();
                    library
                });
                let target = scope.target().clone();
                let observe = cx.observe(&library, move |v, _, cx| {
                    if v.guest_places.get(&target).is_some_and(|guest| guest.stale) {
                        v.read_guest(&target, cx);
                    }
                    cx.notify();
                });
                GuestPlace { place: Place { scope, library }, stale: false, _observe: observe }
            });
        }
        if self.placement_guest.as_ref().is_some_and(|place| !self.knows_place(place)) {
            // The preview stays on the environment and says how it stands.
            self.select_native_folder(None, cx);
            self.show_overview = false;
        }
        // An environment taken away for good is none to look at.
        if self.preview_target.as_ref().is_some_and(|target| crate::target_name(target, cx).is_none()) {
            self.preview_target = None;
        }
        if self.folder_browser.as_ref().is_some_and(|browser| !self.knows_place(&browser.place)) {
            self.folder_browser = None;
        }
        cx.notify();
    }

    pub(super) fn native_place(&self) -> Place {
        Place { scope: self.scope_host.clone(), library: self.library.clone() }
    }

    pub(super) fn placement_place(&self) -> Place {
        self.placement_guest.clone().filter(|place| self.knows_place(place)).unwrap_or_else(|| self.native_place())
    }

    pub(super) fn guest_place(&self, target: &Target) -> Option<&Place> {
        self.guest_places.get(target).map(|p| &p.place).filter(|p| p.scope.ensure_current().is_ok())
    }

    fn knows_place(&self, place: &Place) -> bool {
        if place.guest() { self.guest_place(place.scope.target()).is_some_and(|p| p.same(place)) } else { self.on_scope(&place.scope) }
    }

    pub(super) fn on_placement(&self, place: &Place) -> bool {
        self.knows_place(place) && place.same(&self.placement_place())
    }

    pub(super) fn select_native_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        self.select_placement(self.native_place(), folder, cx);
    }

    pub(super) fn select_placement(&mut self, place: Place, folder: Option<String>, cx: &mut Context<Self>) {
        let guest = place.guest() && folder.is_some();
        if guest && !self.knows_place(&place) {
            return;
        }
        let previous = self.placement_guest.clone().unwrap_or_else(|| self.native_place());
        if !previous.same(&place) {
            self.scope = Scope::All;
            self.preview_account = None;
        }
        if folder.is_some() {
            self.preview_target = guest.then(|| place.scope.target().clone());
        }
        self.placement_guest = guest.then_some(place);
        self.folder = folder;
        self.close_menu(cx);
    }

    /// What each connected environment gives its sessions, read again.
    pub(super) fn read_guests(&self, cx: &mut Context<Self>) {
        for guest in self.guest_places.values() {
            guest.place.library.update(cx, |l, cx| l.load_folders(cx).detach());
        }
    }

    /// An environment told that a newer revision of the shared settings and
    /// the Library reached it: only now does it answer by them.
    pub(super) fn delivered(&mut self, id: &str, cx: &mut Context<Self>) {
        let target = self.guest_places.keys().find(|target| matches!(target, Target::Docker(at) if at.as_str() == id)).cloned();
        if let Some(target) = target {
            self.read_guest(&target, cx);
        }
    }

    fn read_guest(&mut self, target: &Target, cx: &mut Context<Self>) {
        let Some(guest) = self.guest_places.get_mut(target) else { return };
        // An answer already on its way may be from before.
        guest.stale = guest.place.library.read(cx).busy();
        if !guest.stale && guest.place.scope.ensure_current().is_ok() {
            guest.place.library.clone().update(cx, |l, cx| l.load_folders(cx).detach());
        }
    }

    pub(super) fn preview_at(&mut self, target: Option<Target>, cx: &mut Context<Self>) {
        if self.preview_target != target {
            self.preview_account = None;
        }
        // Its own answer, as it stands now.
        if let Some(place) = target.as_ref().and_then(|target| self.guest_place(target)).filter(|p| !p.library.read(cx).busy()) {
            place.library.clone().update(cx, |l, cx| l.load_folders(cx).detach());
        }
        self.preview_target = target;
        self.close_menu(cx);
    }

    pub(super) fn browse_guest_folder(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if !self.knows_place(&place) || place.library.read(cx).busy() {
            return;
        }
        let Some(models) = crate::target_models(place.scope.target(), cx) else { return };
        let browser = cx.new(|cx| Browser::new(models, "", window, cx).existing());
        browser.update(cx, |b, cx| b.focus_path(window, cx));
        let bound = place.clone();
        let picked = cx.subscribe(&browser, move |v, browser, picked: &Picked, cx| {
            if !v.folder_browser.as_ref().is_some_and(|active| active.browser == browser) || !v.knows_place(&bound) {
                return;
            }
            v.folder_browser = None;
            let task = bound.library.update(cx, |l, cx| l.add_folder(picked.0.clone(), cx));
            let bound = bound.clone();
            let shown = v.placement_place();
            let prior = v.folder.clone();
            cx.spawn(async move |this, cx| {
                let Some(path) = task.await else { return };
                let _ = this.update(cx, |v, cx| {
                    if v.tab == Tab::Placement && v.on_placement(&shown) && v.folder == prior {
                        v.select_placement(bound, Some(path), cx);
                    }
                });
            })
            .detach();
            cx.notify();
        });
        self.folder_browser = Some(FolderBrowser { place, browser, _picked: picked });
        self.close_menu(cx);
    }

    pub(super) fn folder_browser_sheet(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let browser = self.folder_browser.as_ref()?;
        let name = crate::target_name(browser.place.scope.target(), cx).unwrap_or("Environment");
        let close = self.act(cx, |v, _, cx| {
            v.folder_browser = None;
            cx.notify();
        });
        Some(self.sheet("lib-guest-folder", &format!("Add folder in {name}"), div().p(u(10.)).child(browser.browser.clone()), close, p))
    }
}

#[cfg(any(test, luna_test, feature = "shots"))]
impl LibraryPanel {
    /// The Runs on link of the file picked, as Placement's does.
    pub(crate) fn drive_runs_on(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(sel) = self.selected.clone() else { return false };
        self.guard(Next::RunsOn(sel), window, cx);
        true
    }

    /// Placement and its preview at their ends, for a shot of what is there.
    pub(crate) fn drive_placement_end(&mut self, cx: &mut Context<Self>) -> bool {
        self.placement_scroll.scroll_to_bottom();
        self.preview_scroll.scroll_to_bottom();
        cx.notify();
        true
    }

    /// Session preview's Place, by the environment's name or `pc`.
    pub(crate) fn drive_preview_place(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let target = cx
            .try_global::<crate::Targets>()
            .and_then(|targets| targets.0.iter().find(|(label, _)| label == name).map(|(_, m)| m.host.binding().target));
        if target.is_none() && name != "pc" {
            return false;
        }
        self.preview_at(target, cx);
        self.preview_open = true;
        true
    }

    pub(crate) fn drive_guest_place(&mut self, name: &str, path: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let place = cx.try_global::<crate::Targets>().and_then(|targets| {
            let (_, models) = targets.0.iter().find(|(label, _)| label == name)?;
            self.guest_place(&models.host.binding().target).cloned()
        });
        let Some(place) = place.filter(|p| p.library.read(cx).overview.is_some()) else { return false };
        if let Some(path) = path {
            if !place.library.read(cx).overview.as_ref().is_some_and(|o| o.folders.iter().any(|f| f.path == path)) {
                return false;
            }
            self.select_placement(place, Some(path.into()), cx);
        } else {
            self.browse_guest_folder(place, window, cx);
        }
        true
    }
}
