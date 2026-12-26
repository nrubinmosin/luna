//! A tool call's arguments held to the tool's own schema before it runs.

use super::tools::{tools, tools_as};
use serde_json::Value;

/// What a caller that still passes an argument of the worktrees Luna used to manage is to do
/// instead.
fn worktree_instead(key: &str) -> Option<&'static str> {
    match key {
        "worktree" => {
            Some("for isolation create one yourself with `git worktree add`, pass it as `folder`, and remove it when you are done")
        }
        "dropWorktree" => Some("one you made for a helper is yours to remove, with `git worktree remove`, once its work is merged or kept"),
        _ => None,
    }
}

/// Arguments that do not fit: what the caller is `told`, which may quote what it
/// gave, and what is `logged`, which names the arguments alone: words of a
/// prompt may stand where another value belongs, or as a key.
#[derive(Debug)]
pub(super) struct Misfit {
    pub told: String,
    pub logged: String,
}

impl From<String> for Misfit {
    fn from(said: String) -> Misfit {
        Misfit { logged: said.clone(), told: said }
    }
}

/// A call's arguments held to its tool's schema (`tools`) before anything runs:
/// an object, of keys the tool has, each of the type it says (an `integer` a
/// whole number from 0, an `enum` one of its values), the `required` ones
/// there and not empty. A key it does not know is refused rather than passed
/// over, naming those it does: `read_only` for `readOnly` would otherwise
/// spawn a helper that writes, and `interrupt: "true"` would be no interrupt.
/// A null is a key left out. Not for an unknown tool, which `run` refuses by
/// name. The check is the whole schema's, whoever calls; what an error names
/// is what the caller is offered (`persons`: a person's chat; else a lead, whose
/// schemas have no `scope`), and an argument it is not offered is to be left
/// out, whatever it holds.
pub(super) fn arguments_fit(name: &str, a: &Value, persons: bool) -> Result<(), Misfit> {
    let schema_of = |list: Value| list.as_array().and_then(|t| t.iter().find(|t| t["name"] == name)).map(|t| t["inputSchema"].clone());
    let Some(schema) = schema_of(tools()) else {
        return Ok(());
    };
    // A tool it is not offered at all is refused by the dispatch, after this.
    let own = schema_of(tools_as(persons)).unwrap_or_else(|| schema.clone());
    let empty = serde_json::Map::new();
    let props = schema["properties"].as_object().unwrap_or(&empty);
    let offered = own["properties"].as_object().unwrap_or(&empty);
    let given = match a {
        Value::Null => &empty,
        Value::Object(o) => o,
        _ => return Err(format!("{name} takes its arguments as an object").into()),
    };
    let known: Vec<&str> = offered.keys().map(String::as_str).collect();
    for (key, v) in given.iter().filter(|(_, v)| !v.is_null()) {
        let Some(spec) = props.get(key) else {
            // Luna made and removed worktrees for a helper before 0.20: say what to do now.
            if let Some(instead) = worktree_instead(key) {
                return Err(format!("{name} has no argument `{key}`: Luna does not create or remove worktrees; {instead}").into());
            }
            // `read_only`, `ReadOnly`, `read-only`: the one meant, by its spelling.
            let loose = |k: &str| k.replace(['_', '-'], "").to_lowercase();
            let meant = known.iter().find(|k| loose(k) == loose(key)).map(|k| format!(" (did you mean `{k}`?)")).unwrap_or_default();
            let takes = if known.is_empty() { "no arguments".to_string() } else { known.join(", ") };
            return Err(Misfit {
                told: format!("{name} has no argument `{key}`{meant}; it takes: {takes}"),
                logged: format!("an argument it does not have{meant}"),
            });
        };
        // Said by the schema it is offered: a lead hears no topic or value it lacks.
        fits(key, spec, v).map_err(|e| match offered.get(key) {
            Some(own) => fits(key, own, v).err().unwrap_or(e),
            None => format!("`{key}` is for a person's chats: leave it out").into(),
        })?;
    }
    let present = |k: &str| given.get(k).is_some_and(|v| !v.is_null() && v.as_str() != Some(""));
    for key in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !present(key) {
            return Err(format!("{key} is required").into());
        }
    }
    // `luna_session_wait` and `luna_session_delete` name theirs by one or the other.
    if props.contains_key("id") && props.contains_key("ids") && !present("id") && given.get("ids").is_none_or(Value::is_null) {
        return Err("id or ids is required".to_string().into());
    }
    Ok(())
}

/// Whether `v` is what `spec` (a property of a tool's schema) says `key` takes.
fn fits(key: &str, spec: &Value, v: &Value) -> Result<(), Misfit> {
    if let Some(any) = spec["anyOf"].as_array() {
        if any.iter().any(|one| fits(key, one, v).is_ok()) {
            return Ok(());
        }
        return Err(format!("`{key}` takes {}", any.iter().map(kind_of).collect::<Vec<_>>().join(" or ")).into());
    }
    let ok = match spec["type"].as_str() {
        Some("string") => v.is_string(),
        Some("boolean") => v.is_boolean(),
        Some("integer") => v.is_u64(),
        Some("object") => v.is_object(),
        Some("array") => v.as_array().is_some_and(|items| items.iter().all(|x| fits(key, &spec["items"], x).is_ok())),
        _ => true,
    };
    if !ok {
        return Err(format!("`{key}` takes {}", kind_of(spec)).into());
    }
    if let (Some(allowed), Some(given)) = (spec["enum"].as_array(), v.as_str()) {
        if !allowed.iter().any(|x| x == given) {
            let names: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
            return Err(Misfit {
                told: format!("unknown {key} {given:?}; use {}", names.join(", ")),
                logged: format!("`{key}` is none of the values it takes"),
            });
        }
    }
    Ok(())
}

/// What a schema's type is, as an error says it.
fn kind_of(spec: &Value) -> String {
    match spec["type"].as_str() {
        Some("string") => "a string".into(),
        Some("boolean") => "true or false".into(),
        Some("integer") => "a whole number, 0 or more".into(),
        Some("object") => "an object".into(),
        Some("array") if spec["items"]["type"] == "string" => match spec["items"]["enum"].as_array() {
            Some(allowed) => {
                format!("a list of these values ({})", allowed.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
            }
            None => "a list of strings".into(),
        },
        Some("array") => "a list".into(),
        _ => "a value".into(),
    }
}
