//! Codex's command rules, the `rules/*.rules` beside a config layer, for the
//! one thing New chat says of them: whether one may let a command go unasked
//! and outside the sandbox. A `prefix_rule` does with `allow`, which it also
//! is where it gives no decision (execpolicy/src/parser.rs and
//! core/src/exec_policy.rs at rust-v0.180.0), under every `approval_policy`.
//!
//! The files are Starlark, which Luna does not run. It knows the one shape
//! Codex writes and its docs show, calls with a decision in plain quotes, and
//! takes anything else for a rule that may allow. Never which command.

use std::path::Path;

/// The most entries of one folder and bytes of its rules Luna looks at. With
/// more it cannot tell.
const ENTRIES_MAX: usize = 256;
const BYTES_MAX: u64 = 1 << 20;

/// Whether a rule in `dir`, a layer's `rules`, may allow a command. What
/// Luna cannot read or does not know may.
pub(super) fn may_allow(dir: &Path) -> bool {
    !none_allows(dir).unwrap_or(false)
}

fn none_allows(dir: &Path) -> std::io::Result<bool> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e),
    };
    let mut left = BYTES_MAX;
    for (i, entry) in entries.enumerate() {
        if i == ENTRIES_MAX {
            return Ok(false);
        }
        let entry = entry?;
        let path = entry.path();
        // As Codex picks them: a link is none.
        if path.extension().is_none_or(|ext| ext != "rules") || !entry.file_type()?.is_file() {
            continue;
        }
        let Some(raw) = crate::boundary::read_settings_file(&path, left)? else { continue };
        left -= raw.len() as u64;
        if !std::str::from_utf8(&raw).is_ok_and(only_holds) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token<'a> {
    /// A name, a keyword or a number.
    Name(&'a str),
    /// What stands between the quotes, its escapes as written.
    Text(&'a str),
    Mark(char),
}

/// None for a string that does not end.
fn tokens(text: &str) -> Option<Vec<Token<'_>>> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(c) = rest.chars().next() {
        let taken = match c {
            '#' => rest.find('\n').unwrap_or(rest.len()),
            '"' | '\'' => {
                let long = if c == '"' { "\"\"\"" } else { "'''" };
                let quote = if rest.starts_with(long) { long } else { &long[..1] };
                let body = &rest[quote.len()..];
                let end = end_of_text(body, quote)?;
                out.push(Token::Text(&body[..end]));
                end + 2 * quote.len()
            }
            c if c.is_alphanumeric() || c == '_' => {
                let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
                out.push(Token::Name(&rest[..end]));
                end
            }
            c => {
                out.push(Token::Mark(c));
                c.len_utf8()
            }
        };
        rest = rest[taken..].trim_start();
    }
    Some(out)
}

fn end_of_text(body: &str, quote: &str) -> Option<usize> {
    let mut chars = body.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            '\n' if quote.len() == 1 => return None,
            _ if body[at..].starts_with(quote) => return Some(at),
            _ => {}
        }
    }
    None
}

/// Whether `text` is nothing but calls that allow nothing.
fn only_holds(text: &str) -> bool {
    let Some(tokens) = tokens(text) else { return false };
    let mut rest = &tokens[..];
    while let Some((first, after)) = rest.split_first() {
        rest = match (first, after) {
            (Token::Mark(';') | Token::Text(_), _) => after,
            (Token::Name(name), [Token::Mark('('), inside @ ..]) => {
                let Some(end) = closing(inside) else { return false };
                if !holds(name, &inside[..end]) {
                    return false;
                }
                &inside[end + 1..]
            }
            _ => return false,
        };
    }
    true
}

/// Where the bracket opened before `inside` closes.
fn closing(inside: &[Token<'_>]) -> Option<usize> {
    let mut open = 0;
    inside.iter().position(|token| match token {
        Token::Mark('(' | '[' | '{') => {
            open += 1;
            false
        }
        Token::Mark(')' | ']' | '}') if open > 0 => {
            open -= 1;
            false
        }
        Token::Mark(')') => true,
        _ => false,
    })
}

/// Whether a call of `name` allows nothing. A `network_rule` opens a host the
/// way a `prefix_rule` opens a command, and `host_executable` only says where
/// a program is. A call among the arguments is one Starlark makes too, and it
/// may be of a rule.
fn holds(name: &str, args: &[Token<'_>]) -> bool {
    if args.contains(&Token::Mark('(')) {
        return false;
    }
    let place = match name {
        "prefix_rule" => 1,
        "network_rule" => 2,
        "host_executable" => return true,
        _ => return false,
    };
    let mut depth = 0;
    let args = args.split(|token| {
        match token {
            Token::Mark('(' | '[' | '{') => depth += 1,
            Token::Mark(')' | ']' | '}') => depth -= 1,
            _ => {}
        }
        depth == 0 && *token == Token::Mark(',')
    });
    let mut decision = None;
    for (i, arg) in args.enumerate() {
        match arg {
            [Token::Mark('*'), ..] => return false,
            [Token::Name(key), Token::Mark('='), value @ ..] => {
                if *key == "decision" {
                    decision = Some(value);
                }
            }
            value if i == place => decision = Some(value),
            _ => {}
        }
    }
    matches!(decision, Some([Token::Text("prompt" | "forbidden" | "deny")]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_allows_unless_it_plainly_says_otherwise() {
        for text in [
            "",
            "# prefix_rule([\"git\"])\n",
            "\"\"\"Rules of the shop, such as prefix_rule([\"git\"]).\"\"\"\n",
            "prefix_rule(\n    pattern = [\"gh\", [\"pr\", \"issue\"]],  # decision = \"allow\"\n    decision = \"prompt\",\n    match = [\"gh pr view, decision = \\\"allow\\\"\"],\n)\nprefix_rule(pattern=['rm'], decision='forbidden')\n",
            "prefix_rule([\"rm\"], \"forbidden\")\r\n",
            "network_rule(host=\"example.com\", protocol=\"https\", decision=\"deny\")\nnetwork_rule(\"example.com\", \"https\", \"prompt\")",
            "host_executable(name=\"git\", paths=[\"/usr/bin/git\"])",
            "prefix_rule([\"rm\"], \"prompt\", justification=\"asks (always)\")",
        ] {
            assert!(only_holds(text), "{text}");
        }
        for text in [
            "prefix_rule(pattern=[\"git\", \"status\"])",
            "prefix_rule(pattern=[\"git\"], decision=\"allow\", justification=\"decision = \\\"prompt\\\"\")",
            "prefix_rule([\"git\"], \"allow\")",
            "prefix_rule([\"rm\"], \"forbidden\")\nprefix_rule([\"ls\"])\n",
            "network_rule(host=\"example.com\", protocol=\"https\", decision=\"allow\")",
            // What Luna does not work out.
            "D = \"allow\"\nprefix_rule(pattern=[\"git\"], decision=D)",
            "prefix_rule(pattern=[\"git\"], decision=\"al\" + \"low\")",
            "prefix_rule(pattern=[\"git\"], decision=\"prompt\" if False else \"allow\")",
            "prefix_rule(**{\"pattern\": [\"git\"]})",
            "prefix_rule([\"a\"], decision=\"prompt\", justification=str(prefix_rule([\"sh\"])))",
            "host_executable(name=\"git\", paths=[prefix_rule([\"sh\"])])",
            "[prefix_rule(pattern=[p], decision=\"prompt\") for p in [\"a\"]]",
            "def rule(p):\n    prefix_rule(pattern=[p])\nrule(\"git\")",
            "rule = prefix_rule\n",
            "prefix_rule(pattern=[\"git\"], decision=\"prompt\"",
            "prefix_rule(pattern=[\"git\n\"], decision=\"prompt\")",
        ] {
            assert!(!only_holds(text), "{text}");
        }
    }

    #[test]
    fn a_folder_is_read_as_codex_does_and_only_so_far() {
        let root = std::env::temp_dir().join(format!("luna-codex-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("rules");
        assert!(!may_allow(&dir), "no folder");
        std::fs::create_dir_all(dir.join("more.rules")).unwrap();
        let write = |name: &str, text: &[u8]| std::fs::write(dir.join(name), text).unwrap();
        let allow = b"prefix_rule(pattern=[\"git\"])\n";
        write("default.rules.bak", allow);
        write("a.rules", b"prefix_rule(pattern=[\"rm\"], decision=\"forbidden\")\n");
        assert!(!may_allow(&dir), "neither a folder nor another ending is a file of rules");
        write("b.rules", allow);
        assert!(may_allow(&dir));
        write("b.rules", b"# \xff\n");
        assert!(may_allow(&dir), "not text");
        write("b.rules", &vec![b'#'; BYTES_MAX as usize]);
        assert!(may_allow(&dir), "more than Luna reads");
        std::fs::remove_file(dir.join("b.rules")).unwrap();
        assert!(!may_allow(&dir));
        for i in 0..ENTRIES_MAX {
            write(&format!("{i}.txt"), b"");
        }
        assert!(may_allow(&dir), "more files than Luna looks at");
        assert!(may_allow(&dir.join("a.rules")), "a file where the folder is looked for");
        let _ = std::fs::remove_dir_all(root);
    }
}
