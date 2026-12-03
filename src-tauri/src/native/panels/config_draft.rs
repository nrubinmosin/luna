//! The last unsaved CLI settings edit, kept privately beside Luna's other state.

use super::{answer, args, Writer};
use crate::boundary::SETTINGS_MAX;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const FILE: &str = "account-settings-draft.json";
// JSON can escape a byte of the settings text to six bytes.
const MAX: u64 = 6 * SETTINGS_MAX + 64 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Draft {
    account_id: String,
    text: String,
    revision: Option<String>,
}

impl Draft {
    fn validate(&self) -> Result<(), String> {
        if self.text.len() as u64 > SETTINGS_MAX {
            return Err("The account settings draft is larger than 4 MiB".into());
        }
        if self.account_id.len() > 8192 || self.revision.as_ref().is_some_and(|s| s.len() > 256) {
            return Err("Invalid account settings draft identity or revision".into());
        }
        Ok(())
    }

    fn token(&self) -> Result<String, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Ok(format!("{:x}", Sha256::digest(bytes)))
    }
}

fn path() -> PathBuf {
    crate::paths::data_dir().join(FILE)
}

fn read() -> Result<Option<Draft>, String> {
    read_at(&path())
}

fn read_at(path: &Path) -> Result<Option<Draft>, String> {
    let bytes = crate::secret::read_private(path, MAX).map_err(|e| format!("Cannot read the account settings draft: {e}"))?;
    let Some(bytes) = bytes else { return Ok(None) };
    let draft: Draft = serde_json::from_slice(&bytes).map_err(|_| "Cannot read the stored account settings draft")?;
    draft.validate()?;
    Ok(Some(draft))
}

type Stored = Result<Option<Draft>, String>;

fn state() -> std::sync::MutexGuard<'static, Option<Stored>> {
    static STATE: Mutex<Option<Stored>> = Mutex::new(None);
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn get(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Args {
        account_id: String,
    }
    let Args { account_id } = args(a)?;
    answer(matching(state().get_or_insert_with(read), &account_id)?)
}

pub(super) fn review() -> Result<Value, String> {
    let mut state = state();
    let kept = state.get_or_insert_with(read).as_ref().map_err(Clone::clone)?;
    match kept {
        Some(draft) => Ok(serde_json::json!({ "text": draft.text, "token": draft.token()? })),
        None => Ok(Value::Null),
    }
}

fn discard_reviewed(kept: &mut Stored, token: &str) -> Result<(), String> {
    let Some(draft) = kept.as_ref().map_err(Clone::clone)? else { return Ok(()) };
    if draft.token()? != token {
        return Err("The kept draft changed. Review it again before discarding it.".into());
    }
    *kept = Ok(None);
    Ok(())
}

pub(super) fn discard(token: String) -> Result<(), String> {
    let mut state = state();
    discard_reviewed(state.get_or_insert_with(read), &token)?;
    writer().put(None);
    Ok(())
}

fn matching<'a>(kept: &'a Stored, id: &str) -> Result<Option<&'a Draft>, String> {
    Ok(kept.as_ref().map_err(Clone::clone)?.as_ref().filter(|draft| draft.account_id == id))
}

pub(super) fn set(a: Value) -> Result<Value, String> {
    #[derive(Deserialize)]
    struct Args {
        draft: Option<Draft>,
        forget: Option<String>,
    }
    let Args { draft, forget } = args(a)?;
    if let Some(draft) = draft {
        draft.validate()?;
        let mut state = state();
        let kept = state.get_or_insert_with(read);
        may_keep(kept, &draft.account_id)?;
        *kept = Ok(Some(draft.clone()));
        writer().put(Some(draft));
    } else if let Some(id) = forget {
        forget_key(&id);
    }
    Ok(Value::Null)
}

fn may_keep(kept: &Stored, id: &str) -> Result<(), String> {
    if kept.as_ref().map_err(Clone::clone)?.as_ref().is_some_and(|draft| draft.account_id != id) {
        return Err(
            "Another account has an unsaved draft. Review that draft to copy or discard it. Your edits are still in this editor.".into()
        );
    }
    Ok(())
}

fn forget_from(kept: &mut Stored, id: &str) -> bool {
    let forgotten = matching(kept, id).map_or(true, |draft| draft.is_some());
    if forgotten {
        *kept = Ok(None);
    }
    forgotten
}

fn forget_key(id: &str) {
    let mut state = state();
    if forget_from(state.get_or_insert_with(read), id) {
        writer().put(None);
    }
}

pub(super) fn forget_account(provider: crate::provider::Provider, path: &str, id: &str) {
    forget_key(&account_key(provider, path, id));
}

fn account_key(provider: crate::provider::Provider, path: &str, id: &str) -> String {
    format!("{}:{id}:{path}", provider.as_str())
}

pub(super) fn clear() {
    let mut state = state();
    *state = Some(Ok(None));
    writer().put(None);
}

fn write(draft: &Option<Draft>) -> Result<(), String> {
    let result = if let Some(draft) = draft {
        let bytes = serde_json::to_vec(draft).map_err(|e| e.to_string())?;
        crate::secret::write_private(&path(), &bytes)
    } else {
        match std::fs::remove_file(path()) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            result => result,
        }
    };
    result.map_err(|e| format!("Cannot keep the account settings draft: {e}"))
}

fn writer() -> &'static Arc<Writer<Option<Draft>>> {
    static WRITER: OnceLock<Arc<Writer<Option<Draft>>>> = OnceLock::new();
    WRITER.get_or_init(|| Writer::new("account settings draft", write))
}

pub(in crate::native) fn flush(timeout: std::time::Duration) -> Result<(), String> {
    writer().flush(timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Provider;

    fn draft(id: String) -> Draft {
        Draft { account_id: id, text: "{}".into(), revision: Some("revision".into()) }
    }

    #[test]
    fn config_draft_bounds_apply_to_text_identity_and_revision() {
        let valid = draft("a".into());
        assert!(valid.validate().is_ok());
        assert!(Draft { text: "x".repeat(SETTINGS_MAX as usize + 1), ..valid.clone() }.validate().is_err());
        assert!(draft("x".repeat(8193)).validate().is_err());
        assert!(Draft { revision: Some("x".repeat(257)), ..valid }.validate().is_err());
    }

    #[test]
    fn config_draft_stays_with_its_account_across_other_account_changes() {
        let kept = account_key(Provider::Claude, "accounts/anthropic/work", "01");
        let mut stored = Ok(Some(draft(kept.clone())));
        // The key supplied by a successful rename or delete, even when
        // someone made a new folder at the draft's old name.
        for other in
            [account_key(Provider::Claude, "accounts/anthropic/home", "02"), account_key(Provider::Claude, "accounts/anthropic/work", "03")]
        {
            assert!(matching(&stored, &other).unwrap().is_none());
            assert!(may_keep(&stored, &other).is_err());
            assert!(!forget_from(&mut stored, &other));
            assert_eq!(matching(&stored, &kept).unwrap().unwrap().text, "{}");
        }
        assert!(may_keep(&stored, &kept).is_ok());
        assert!(forget_from(&mut stored, &kept));
        assert!(matching(&stored, &kept).unwrap().is_none());
        let mut unreadable = Err("unreadable".into());
        assert!(forget_from(&mut unreadable, &kept));
        assert!(may_keep(&unreadable, &kept).is_ok());
    }

    #[test]
    fn config_draft_discard_requires_the_reviewed_contents() {
        let old = draft("claude:01:accounts/anthropic/moved".into());
        let old_token = old.token().unwrap();
        let mut kept = Ok(Some(old));
        assert!(may_keep(&kept, "another account").is_err());
        kept.as_mut().unwrap().as_mut().unwrap().text = "{\"changed\":true}".into();
        assert!(discard_reviewed(&mut kept, &old_token).is_err());
        let token = kept.as_ref().unwrap().as_ref().unwrap().token().unwrap();
        discard_reviewed(&mut kept, &token).unwrap();
        assert!(may_keep(&kept, "another account").is_ok());
    }

    #[test]
    fn config_draft_refuses_nonprivate_links_and_oversized_files() {
        let dir = std::env::temp_dir().join(format!("luna-config-draft-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let bytes = serde_json::to_vec(&draft("a".into())).unwrap();
        crate::secret::write_private(&path, &bytes).unwrap();
        assert!(read_at(&path).unwrap().is_some());

        let link = dir.join("other-name.json");
        std::fs::hard_link(&path, &link).unwrap();
        assert!(read_at(&path).is_err());
        std::fs::remove_file(link).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        #[cfg(windows)]
        assert!(std::process::Command::new("icacls")
            .arg(&path)
            .args(["/grant", "*S-1-1-0:(R)"])
            .output()
            .is_ok_and(|o| o.status.success()));
        assert!(read_at(&path).is_err());
        let big = serde_json::to_vec(&Draft { text: "x".repeat(SETTINGS_MAX as usize + 1), ..draft("a".into()) }).unwrap();
        crate::secret::write_private(&path, &big).unwrap();
        assert!(read_at(&path).err().unwrap().contains("larger than"));
        crate::secret::write_private(&path, &vec![b'x'; MAX as usize + 1]).unwrap();
        assert!(read_at(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
