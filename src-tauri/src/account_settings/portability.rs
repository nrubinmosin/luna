use serde_json::Value;
fn boundary(b: u8) -> bool {
    !b.is_ascii_alphanumeric() && b != b'_'
}

fn windows(text: &str) -> bool {
    text.contains("\\\\")
        || text.starts_with('\\')
        || text
            .as_bytes()
            .windows(3)
            .enumerate()
            .any(|(i, w)| w[0].is_ascii_alphabetic() && matches!(&w[1..], b":/" | b":\\") && (i == 0 || boundary(text.as_bytes()[i - 1])))
}

// A slash at the start of an argument or inside a permission like
// Edit(//e/...) is rooted. The slashes after a URL scheme are not.
fn host_path(text: &str) -> bool {
    windows(text)
        || text.match_indices('/').any(|(i, _)| {
            i == 0
                || (!["\"$CLAUDE_PROJECT_DIR\"", "\"${CLAUDE_PROJECT_DIR}\""].iter().any(|prefix| text[..i].ends_with(prefix))
                    && matches!(
                        text.as_bytes()[i - 1],
                        b' ' | b'\t' | b'\n' | b'(' | b'=' | b'"' | b'\'' | b'<' | b'>' | b';' | b'|' | b'&' | b'[' | b'{' | b','
                    ))
        })
}

pub(super) fn reason(path: &[String], value: &Value, from_windows: bool, to_windows: bool) -> Option<&'static str> {
    if from_windows == to_windows {
        return None;
    }
    if !to_windows && path.iter().any(|key| key == "windows") {
        return Some("Windows sandbox table");
    }
    strings(value, &|text| {
        let lower = text.to_ascii_lowercase();
        if !to_windows {
            if lower.contains("powershell") || lower.contains("pwsh") {
                return Some("PowerShell");
            }
            if [".exe", ".cmd", ".bat", ".ps1", "%userprofile%"].iter().any(|hint| lower.contains(hint)) {
                return Some("Windows executable or shell variable");
            }
            if windows(text) || text.contains('\\') {
                return Some("Windows path");
            }
            if host_path(text) {
                return Some("Absolute path from the source machine");
            }
        } else if host_path(text) && !windows(text) {
            return Some("Linux or other Unix path");
        }
        None
    })
}

pub(super) fn strings<T>(value: &Value, check: &impl Fn(&str) -> Option<T>) -> Option<T> {
    match value {
        Value::String(s) => check(s),
        Value::Array(values) => values.iter().find_map(|value| strings(value, check)),
        Value::Object(map) => map.iter().find_map(|(key, value)| check(key).or_else(|| strings(value, check))),
        _ => None,
    }
}
