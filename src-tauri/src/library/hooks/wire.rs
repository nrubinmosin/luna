//! What This PC and an environment say to each other of the Library's hooks:
//! a list of what is ticked there, each script in a message of its own, and
//! back one word from a fixed list for each hook on each account. Both check
//! what they get: whoever works in the environment owns all that is in it.

use super::*;
use std::time::Duration;

/// Bytes of one message, either way.
pub(crate) const HOOKS_WIRE: usize = 512 * 1024;
/// How long This PC waits for the answer to one. Past it the connection is cut.
pub(crate) const HOOKS_ANSWER: Duration = Duration::from_secs(12);
/// Bytes of the list in what a start is given, of its own: a full Library
/// beside it stops no start. The longest list fits (`valid`).
pub(crate) const HOOKS_SHARE: usize = 256 * 1024;
/// Hooks ticked for one environment, and accounts for one hook.
pub(super) const MAX_LISTED: usize = 64;
pub(super) const MAX_TICKED: usize = 32;
const MAX_THERE: usize = 128;

/// The hooks ticked for an environment, each in the version approved now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct HookList(pub(super) Vec<Listed>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Listed {
    pub name: String,
    /// `Item::id`.
    pub id: String,
    pub digest: String,
    pub accounts: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Offer {
    List(HookList),
    /// A version, as its folder has it.
    Script {
        digest: String,
        header: String,
        text: String,
    },
}

/// How an environment stands to the list that it was last given.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Report {
    /// The accounts it has.
    pub accounts: BTreeSet<String>,
    /// The listed versions that it has no whole copy of.
    pub missing: BTreeSet<String>,
    /// By `Item::id` and account: each that is listed, and each that has
    /// something left of one that is not.
    pub hooks: BTreeMap<String, BTreeMap<String, Code>>,
}

/// `claude/<name>` or `codex/<name>`, with a name that an account can have.
fn is_account(key: &str) -> bool {
    let name = key.split_once('/').filter(|(of, _)| [Provider::Claude, Provider::Codex].iter().any(|p| p.as_str() == *of));
    name.is_some_and(|(_, name)| name.len() <= 64 && crate::accounts::validate_name(name).is_ok())
}

#[cfg(any(test, target_os = "linux"))]
fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl HookList {
    pub(super) fn of(index: &Index, environment: &str) -> Self {
        let ticked = index.hooks.iter().filter_map(|(name, item)| {
            let accounts = item.environments.get(environment).filter(|on| !on.is_empty())?;
            Some(Listed { name: name.clone(), id: item.id.clone(), digest: item.digest.clone(), accounts: accounts.clone() })
        });
        Self(ticked.take(MAX_LISTED).collect())
    }

    /// By `Item::id`.
    pub(super) fn get(&self, id: &str) -> Option<&Listed> {
        self.0.iter().find(|listed| listed.id == id)
    }

    #[cfg(any(test, target_os = "linux"))]
    pub(super) fn valid(&self) -> bool {
        let each = |of: fn(&Listed) -> &String| self.0.iter().map(of).collect::<BTreeSet<_>>().len() == self.0.len();
        let fits = |listed: &Listed| {
            check_name(&listed.name).is_ok()
                && check_skill_name(&listed.name).is_ok()
                && is_id(&listed.id)
                && is_digest(&listed.digest)
                && listed.accounts.len() <= MAX_TICKED
                && listed.accounts.iter().all(|key| is_account(key))
        };
        // A version is one hook's alone (`Index::free`).
        self.0.len() <= MAX_LISTED && each(|l| &l.name) && each(|l| &l.id) && each(|l| &l.digest) && self.0.iter().all(fits)
    }
}

impl Offer {
    pub fn script(digest: &str, version: &Version) -> Self {
        let header = String::from_utf8(version.stored()).expect("a hook is plain JSON");
        Self::Script { digest: digest.into(), header, text: version.form.text.clone() }
    }

    pub fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("an offer is plain JSON")
    }
}

impl Report {
    /// What an environment answered to `list`. Of hooks that This PC never
    /// sent it (`known`) nothing is taken in.
    pub fn read(bytes: &[u8], list: &HookList, known: impl Fn(&str) -> bool) -> Option<Self> {
        let mut report: Self = serde_json::from_slice(bytes).ok()?;
        let listed = |digest: &String| list.0.iter().any(|listed| listed.digest == *digest);
        if report.accounts.len() > MAX_THERE || !report.accounts.iter().all(|key| is_account(key)) || !report.missing.iter().all(listed) {
            return None;
        }
        report.hooks.retain(|id, _| list.get(id).is_some() || known(id));
        let fits = |on: &BTreeMap<String, Code>| on.len() <= MAX_THERE && on.keys().all(|key| is_account(key));
        report.hooks.values().all(fits).then_some(report)
    }
}
