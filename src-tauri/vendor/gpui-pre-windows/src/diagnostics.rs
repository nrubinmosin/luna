// luna patch (7): report synchronous Draw and Present to Luna.
//! Luna's optional breadcrumbs around synchronous DirectX calls.

use std::sync::OnceLock;

type Observer = fn(bool, bool);
static OBSERVER: OnceLock<Observer> = OnceLock::new();

pub fn observe_draws(observer: Observer) {
    let _ = OBSERVER.set(observer);
}

pub(crate) struct Draw {
    present: bool,
    observer: Option<&'static Observer>,
}

impl Draw {
    pub(crate) fn enter(present: bool) -> Self {
        let observer = OBSERVER.get();
        if let Some(observer) = observer {
            observer(present, true);
        }
        Self { present, observer }
    }
}

impl Drop for Draw {
    fn drop(&mut self) {
        if let Some(observer) = self.observer {
            observer(self.present, false);
        }
    }
}
