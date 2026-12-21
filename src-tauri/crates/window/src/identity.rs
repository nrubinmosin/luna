//! Host-chosen addresses shared by the core transport and the window.
//! Only the registry ID goes on the wire. A message cannot choose its link.

use serde::{Deserialize, Serialize};

// The longest owned volume has a `-projects` suffix and fits one Docker path component.
pub const MAX_ENVIRONMENT_NAME: usize = 255 - "-projects".len();
pub const GUEST_NOT_CONNECTED: &str = "the environment core is not connected";

#[derive(Clone, Hash, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EnvironmentId(String);

impl EnvironmentId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for EnvironmentId {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        if s.len() != 32 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("invalid Docker environment ID".into());
        }
        Ok(Self(s))
    }
}

impl From<EnvironmentId> for String {
    fn from(id: EnvironmentId) -> Self {
        id.0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Target {
    #[default]
    ThisPc,
    Docker(EnvironmentId),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Qualified<K>(pub Target, pub K);

/// The incarnation is absent before hello. The connection number is
/// local to its attachment and cannot be compared across targets.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Binding {
    pub target: Target,
    pub generation: u64,
    /// The native authority for a guest link. It can change while the
    /// inspected guest connection and its panes stay alive.
    pub coordinator: Option<(String, u64)>,
    pub incarnation: Option<String>,
    pub revision: Option<u64>,
}

impl Binding {
    pub fn qualify<K>(&self, id: K) -> Qualified<K> {
        Qualified(self.target.clone(), id)
    }

    pub fn same_target(&self, other: &Self) -> bool {
        self.target == other.target && self.generation == other.generation
    }

    pub fn same_reader(&self, other: &Self) -> bool {
        self.same_target(other) && self.incarnation == other.incarnation && self.revision == other.revision
    }
}
