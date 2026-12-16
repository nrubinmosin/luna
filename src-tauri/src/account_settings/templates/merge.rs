//! The receipt lives with the account so a rename or a guest restart
//! cannot turn a parent deletion into a deletion of guest-only settings.
//! Store field ownership and entry hashes, never any local configuration.
use super::{digest, hook_event, is_digest, marker, scalar, Provider};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashSet};

type Object = Map<String, Value>;

// The first hash identifies the source entry even after a mapping
// disappears. The second matches the bytes we actually put on the guest.
// Only entries we inserted belong to the parent. An identical rule
// already on the guest (especially a deny) must survive its deletion.
#[derive(Default)]
struct Entries {
    remove: HashSet<String>,
    local: HashSet<String>,
    next: Vec<Value>,
}

impl Entries {
    fn new<'a>(previous: &[Value], incoming: impl Iterator<Item = &'a Value>) -> Self {
        let skipped: HashSet<_> = incoming.filter_map(marker).collect();
        let mut entries = Self::default();
        for pair in previous {
            if pair[0].as_str().is_some_and(|s| skipped.contains(s)) {
                entries.next.push(pair.clone());
            } else if let Some(key) = pair[1].as_str() {
                entries.remove.insert(key.into());
            }
        }
        entries
    }

    fn retain(&mut self, key: String) -> bool {
        if self.remove.remove(&key) {
            return false;
        }
        self.local.insert(key);
        true
    }

    fn insert(&mut self, source: Option<&str>, key: String) -> bool {
        if self.local.insert(key.clone()) {
            self.next.push(json!([source.unwrap_or(&key), key]));
            true
        } else {
            false
        }
    }
}

fn merge_list(local: &mut Vec<Value>, previous: &[Value], incoming: &[Value]) -> Vec<Value> {
    let mut entries = Entries::new(previous, incoming.iter());
    local.retain(|v| entries.retain(digest(v)));
    for v in incoming {
        if v.is_null() || marker(v).is_some() {
            continue;
        }
        let value = v.get("path").or_else(|| super::visible(v)).unwrap_or(v);
        if entries.insert(v["source"].as_str(), digest(value)) {
            local.push(value.clone());
        }
    }
    entries.next
}

// Keep guest groups intact, then append handlers in parent order.
// Moving a group or deleting a sibling doesn't transfer its ownership.
fn hooks(local: &mut Vec<Value>, previous: &[Value], incoming: &[Value]) -> Result<Vec<Value>, ()> {
    let mut entries = Entries::new(previous, incoming.iter().flat_map(|rule| rule["hooks"].as_array().into_iter().flatten()));
    local.retain_mut(|rule| {
        if rule.as_object().is_none_or(|m| m.keys().any(|k| k != "matcher" && k != "hooks")) {
            return true;
        }
        let matcher = rule["matcher"].clone();
        let Some(list) = rule.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
        if list.is_empty() {
            return true;
        }
        list.retain(|handler| entries.retain(digest(&json!([matcher, handler]))));
        !list.is_empty()
    });
    for rule in incoming {
        let mut group = rule.clone();
        let list = group["hooks"].as_array_mut().ok_or(())?;
        list.retain_mut(|v| {
            if v.is_null() || marker(v).is_some() {
                return false;
            }
            let value = super::visible(v).unwrap_or(v);
            let take = entries.insert(v["source"].as_str(), digest(&json!([rule["matcher"], value])));
            *v = value.clone();
            take
        });
        if !list.is_empty() {
            local.push(group);
        }
    }
    Ok(entries.next)
}

fn nested(group: &str, k: &str) -> bool {
    group.is_empty() && matches!(k, "permissions" | "hooks" | "sandbox_workspace_write" | "attribution")
}

fn list_field(group: &str, k: &str) -> bool {
    group == "hooks" || matches!(k, "allow" | "deny" | "ask" | "writable_roots" | "additionalDirectories")
}

pub(super) fn valid(provider: Provider, group: &str, value: &Value) -> bool {
    value.as_object().is_some_and(|fields| {
        fields.iter().all(|(k, v)| {
            allowed(provider, group, k)
                && if nested(group, k) {
                    valid(provider, k, v)
                } else if list_field(group, k) {
                    v.as_array().is_some_and(|a| {
                        a.iter().all(|pair| {
                            pair.as_array().is_some_and(|p| p.len() == 2 && p.iter().all(|hash| hash.as_str().is_some_and(is_digest)))
                        })
                    })
                } else {
                    v.as_str().is_some_and(is_digest)
                }
        })
    })
}

fn allowed(provider: Provider, group: &str, field: &str) -> bool {
    match (provider, group) {
        (_, "") => {
            scalar(provider, field)
                || match provider {
                    Provider::Claude => matches!(field, "plansDirectory" | "statusLine" | "permissions" | "attribution" | "hooks"),
                    Provider::Codex => matches!(field, "log_dir" | "notify" | "sandbox_workspace_write" | "hooks"),
                }
        }
        (_, "hooks") => hook_event(provider, field),
        (Provider::Claude, "permissions") => matches!(field, "defaultMode" | "allow" | "deny" | "ask" | "additionalDirectories"),
        (Provider::Claude, "attribution") => matches!(field, "commit" | "pr"),
        (Provider::Codex, "sandbox_workspace_write") => {
            matches!(field, "writable_roots" | "network_access" | "exclude_tmpdir_env_var" | "exclude_slash_tmp")
        }
        _ => false,
    }
}

pub(super) fn merge(provider: Provider, group: &str, local: &mut Object, previous: &Value, incoming: &Value) -> Result<Value, ()> {
    let empty = Object::new();
    let old = previous.as_object().unwrap_or(&empty);
    let new = incoming.as_object().unwrap_or(&empty);
    let mut next = Object::new();
    for k in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        if !allowed(provider, group, k) {
            return Err(());
        }
        if new.get(k).is_some_and(Value::is_null) {
            if let Some(v) = old.get(k) {
                next.insert(k.clone(), v.clone());
            }
            continue;
        }
        if nested(group, k) {
            let mut item = local.remove(k).unwrap_or_else(|| json!({}));
            let receipt = merge(provider, k, item.as_object_mut().ok_or(())?, &previous[k], &incoming[k])?;
            if !item.as_object().is_none_or(Object::is_empty) {
                local.insert(k.clone(), item);
            }
            if !receipt.as_object().is_none_or(Object::is_empty) {
                next.insert(k.clone(), receipt);
            }
        } else if list_field(group, k) {
            let mut item = local.remove(k).unwrap_or_else(|| json!([]));
            let list = item.as_array_mut().ok_or(())?;
            let prior = previous[k].as_array().map(Vec::as_slice).unwrap_or_default();
            let requested = incoming[k].as_array().map(Vec::as_slice).unwrap_or_default();
            let receipt = if group == "hooks" { hooks(list, prior, requested)? } else { merge_list(list, prior, requested) };
            if !list.is_empty() {
                local.insert(k.clone(), item);
            }
            if !receipt.is_empty() {
                next.insert(k.clone(), Value::Array(receipt));
            }
        } else {
            // A guest edit breaks ownership, even if the next parent
            // revision supplies a different value for the same key.
            if let Some(current) = local.get(k) {
                if old.get(k).and_then(Value::as_str) != Some(digest(current).as_str()) {
                    continue;
                }
            }
            if let Some(v) = new.get(k) {
                local.insert(k.clone(), v.clone());
                next.insert(k.clone(), Value::String(digest(v)));
            } else {
                local.remove(k);
            }
        }
    }
    Ok(Value::Object(next))
}
