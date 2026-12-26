//! How a pass over the receipts asks the engine about single objects.
use crate::{Error, Result};
use std::sync::Mutex;

/// Each question is a request of its own, so one pass asks only so many.
pub const QUESTIONS: usize = 64;

/// The last object asked about. The next pass goes on behind it, so that
/// objects which fail or stay in doubt cannot keep the others waiting.
pub struct Cursor<K>(Mutex<Option<K>>);
impl<K> Default for Cursor<K> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}
impl<K: Ord + Clone> Cursor<K> {
    /// Which of `doubtful`, given in order, are `gone`. An object the engine
    /// has no clear answer for is passed over. A lost connection says nothing
    /// about the object and ends the pass.
    pub fn ask<'a>(&self, doubtful: &[&'a K], gone: impl Fn(&K) -> Result<bool>) -> (Vec<&'a K>, Result<()>) {
        let mut last = self.0.lock().unwrap();
        let (asked, ahead) = doubtful.split_at(doubtful.partition_point(|key| last.as_ref().is_some_and(|last| *key <= last)));
        let mut found = Vec::new();
        let mut outcome = Ok(());
        for key in ahead.iter().chain(asked).copied().take(QUESTIONS) {
            *last = Some(key.clone());
            match gone(key) {
                Ok(true) => found.push(key),
                Ok(false) => (),
                Err(e) => {
                    let lost = matches!(e, Error::Io(_));
                    outcome = Err(e);
                    if lost {
                        break;
                    }
                }
            }
        }
        (found, outcome)
    }
}
