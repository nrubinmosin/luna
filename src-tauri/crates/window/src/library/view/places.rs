//! The environments the library is shown for: each that is up is read
//! through its own attachment, and each that is not is named with why. The
//! files, and the accounts chosen for them, are This PC's.

use super::super::hooks::Owner;
use super::*;
use crate::dto::LinkState;
use crate::identity::Target;
use crate::models::LaidOut;

pub(super) const STOPPED: &str = "is stopped";
pub(super) const SILENT: &str = "did not answer";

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
    place: Place,
    /// It took a delivery, or was laid out, while it was busy, and is read
    /// again after.
    stale: bool,
    _subs: [Subscription; 2],
}

pub(super) type GuestPlaces = HashMap<Target, GuestPlace>;

/// The registered environments, by name.
fn guests(cx: &App) -> Vec<&(String, Models)> {
    let all = cx.try_global::<crate::Targets>().into_iter().flat_map(|t| t.0.iter());
    let mut guests: Vec<_> = all.filter(|(_, m)| matches!(m.host.binding().target, Target::Docker(_))).collect();
    guests.sort_by(|(a, _), (b, _)| a.cmp(b));
    guests
}

pub(super) fn target_of(name: &str, cx: &App) -> Option<Target> {
    guests(cx).into_iter().find(|(n, _)| n == name).map(|(_, m)| m.host.binding().target)
}

impl LibraryPanel {
    pub(super) fn reconcile_places(&mut self, cx: &mut Context<Self>) {
        let current: Vec<_> = guests(cx)
            .into_iter()
            .filter(|(_, m)| m.core.read(cx).link().state == LinkState::Up)
            .map(|(_, m)| (Attachment::capture(&m.host), m.core.clone()))
            .filter(|(scope, _)| scope.ensure_current().is_ok())
            .collect();
        self.guest_places.retain(|_, entry| current.iter().any(|(scope, _)| scope.same(&entry.place.scope)));
        for (scope, core) in current {
            let target = scope.target().clone();
            self.guest_places.entry(target).or_insert_with(|| {
                let library = cx.new(|cx| {
                    let mut library = Library::new(scope.clone());
                    library.load_folders(cx).detach();
                    library
                });
                let target = scope.target().clone();
                let laid_out = target.clone();
                let laid_out = cx.subscribe(&core, move |v, _, _: &LaidOut, cx| v.read_guest(&laid_out, cx));
                let observe = cx.observe(&library, move |v, _, cx| {
                    v.stale();
                    if v.guest_places.get(&target).is_some_and(|guest| guest.stale) {
                        v.read_guest(&target, cx);
                    }
                    v.reconcile_hooks(cx);
                    cx.notify();
                });
                GuestPlace { place: Place { scope, library }, stale: false, _subs: [observe, laid_out] }
            });
        }
        // An environment taken away for good is none to look at.
        if self.checked.target.as_ref().is_some_and(|target| crate::target_name(target, cx).is_none()) {
            self.checked.target = None;
            self.checked.folder = None;
        }
        if self.folder_browser.as_ref().is_some_and(|browser| !self.knows_place(&browser.place)) {
            self.folder_browser = None;
        }
        self.stale();
        self.reconcile_hooks(cx);
        cx.notify();
    }

    fn guest_place(&self, target: &Target) -> Option<&Place> {
        self.guest_places.get(target).map(|p| &p.place).filter(|p| p.scope.ensure_current().is_ok())
    }

    /// Where an environment's folders are read and changed, by its name;
    /// None: This PC's.
    pub(super) fn place(&self, env: Option<&str>, cx: &App) -> Option<Place> {
        match env {
            None => Some(Place { scope: self.scope_host.clone(), library: self.library.clone() }),
            Some(name) => self.guest_place(&target_of(name, cx)?).cloned(),
        }
    }

    pub(super) fn knows_place(&self, place: &Place) -> bool {
        match place.guest() {
            true => self.guest_place(place.scope.target()).is_some_and(|p| p.same(place)),
            false => self.on_scope(&place.scope),
        }
    }

    /// Each environment that answered, by its name.
    pub(super) fn read_envs(&self, pc: &Overview, cx: &App) -> Vec<Env> {
        let read = |(name, models): &(String, Models)| {
            let place = self.guest_place(&models.host.binding().target)?;
            let library = place.library.read(cx);
            let o = library.overview.clone().filter(|_| library.folder_load_error.is_none())?;
            Some(Env { name: name.clone(), o: o.placed_by(pc) })
        };
        guests(cx).into_iter().filter(|(_, m)| self.standing(m, cx).is_none()).filter_map(read).collect()
    }

    pub(super) fn unread(&self, cx: &App) -> Vec<Unread> {
        let of = |(name, models): &(String, Models)| {
            Some(Unread { name: name.clone(), why: self.standing(models, cx)?, models: models.clone() })
        };
        guests(cx).into_iter().filter_map(of).collect()
    }

    /// Why an environment cannot be asked, if it cannot: what completes its
    /// name in a sentence.
    fn standing(&self, models: &Models, cx: &App) -> Option<&'static str> {
        let library = self.guest_place(&models.host.binding().target).map(|place| place.library.read(cx));
        match models.core.read(cx).link().state {
            LinkState::Up => match library {
                Some(l) if l.folder_load_error.as_deref() == Some("the core has no command library_folder_overview") => {
                    Some("needs an update")
                }
                Some(l) if l.folder_load_error.is_some() => Some(SILENT),
                Some(l) if l.overview.is_some() => None,
                _ => Some("is being read"),
            },
            LinkState::Starting => Some("is connecting"),
            LinkState::Stopped => Some(STOPPED),
            LinkState::Mismatch => Some("needs an update"),
            LinkState::Down | LinkState::Elevated => Some("is not connected"),
        }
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

    pub(super) fn read_guest(&mut self, target: &Target, cx: &mut Context<Self>) {
        let Some(guest) = self.guest_places.get_mut(target) else { return };
        // An answer already on its way may be from before.
        guest.stale = guest.place.library.read(cx).busy();
        if !guest.stale && guest.place.scope.ensure_current().is_ok() {
            guest.place.library.clone().update(cx, |l, cx| l.load_folders(cx).detach());
        }
    }

    /// The accounts whose hooks are read: This PC's, then those of each
    /// environment that answers.
    pub(super) fn reconcile_hooks(&mut self, cx: &mut Context<Self>) {
        let Some(pc) = self.library.read(cx).overview.as_ref() else { return };
        let mut wanted: Vec<_> =
            pc.accounts.iter().map(|a| Owner { scope: self.scope_host.clone(), env: None, account: a.clone() }).collect();
        for (name, models) in guests(cx) {
            let Some(place) = self.guest_place(&models.host.binding().target) else { continue };
            let accounts = place.library.read(cx).overview.iter().flat_map(|o| o.accounts.clone());
            wanted.extend(accounts.map(|a| Owner { scope: place.scope.clone(), env: Some(name.clone()), account: a }));
        }
        self.hooks.update(cx, |h, cx| h.reconcile(wanted, cx));
    }
}
