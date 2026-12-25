//! One version of a hook: all that decides what runs, and the digest that a
//! yes is given to.

use super::*;
use luna_window::account_hooks::{CLAUDE_EVENTS, CODEX_EVENTS, MAX_TEXT};

/// What the digest is a hash of, by its layout. A change here asks about every
/// hook again.
const FORMAT: u32 = 1;
/// Beside the script in a version's folder, and in the hook's folder of the
/// Library.
pub(super) const HOOK_FILE: &str = "hook.json";
/// More than a `hook.json` can be, its texts being bounded.
pub(super) const HOOK_FILE_MAX: u64 = 64 * 1024;

/// Luna's own flags for an interpreter. In the digest: with others in a later
/// release, the hook goes on with its old ones until a new yes.
fn flags(interpreter: Interpreter) -> &'static [&'static str] {
    match interpreter {
        Interpreter::Pwsh | Interpreter::Powershell => &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"],
        _ => &[],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Version {
    pub form: Form,
    pub flags: Vec<String>,
}

/// Everything of a hook but the script's text.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Header {
    format: u32,
    event: String,
    matcher: String,
    timeout: Option<u32>,
    interpreter: Interpreter,
    flags: Vec<String>,
    pub script: String,
}

/// The same as a person writes or reads it in the Library folder.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Kept {
    event: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    matcher: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeout: Option<u32>,
    interpreter: Interpreter,
    pub script: String,
}

impl Kept {
    pub fn of(form: &Form) -> Self {
        let Form { event, matcher, timeout, interpreter, script, .. } = form.clone();
        Self { event, matcher, timeout, interpreter, script }
    }

    pub fn bytes(&self) -> Vec<u8> {
        pretty(self)
    }

    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let kept: Self = serde_json::from_slice(bytes).map_err(|e| format!("{HOOK_FILE}: {e}"))?;
        check_script_name(&kept.script).map(|()| kept)
    }

    pub fn with(self, text: Vec<u8>) -> Result<Form, String> {
        let Self { event, matcher, timeout, interpreter, script } = self;
        let form = Form { event, matcher, timeout, interpreter, script, text: script_text(text)? };
        check(&form).map(|()| form)
    }
}

impl Version {
    /// The form as this Luna would run it, checked.
    pub fn new(form: Form) -> Result<Self, String> {
        check(&form)?;
        let flags = flags(form.interpreter).iter().map(|f| f.to_string()).collect();
        Ok(Self { form, flags })
    }

    pub fn outdated(&self) -> bool {
        self.flags != flags(self.form.interpreter)
    }

    fn header(&self) -> Header {
        let Form { event, matcher, timeout, interpreter, script, .. } = self.form.clone();
        Header { format: FORMAT, event, matcher, timeout, interpreter, flags: self.flags.clone(), script }
    }

    /// Of a JSON record with these keys in this order, the script's text last.
    pub fn digest(&self) -> String {
        #[derive(Serialize)]
        struct Record<'a> {
            #[serde(flatten)]
            header: Header,
            text: &'a str,
        }
        let record = serde_json::to_vec(&Record { header: self.header(), text: &self.form.text }).expect("a hook is plain JSON");
        format!("{:x}", Sha256::digest(record))
    }

    pub fn stored(&self) -> Vec<u8> {
        pretty(&self.header())
    }

    /// A version's `hook.json`. Of another format than this Luna's it is not one
    /// it can vouch for.
    pub fn header_of(bytes: &[u8]) -> Result<Header, String> {
        let header: Header = serde_json::from_slice(bytes).map_err(|e| format!("{HOOK_FILE}: {e}"))?;
        match header.format {
            FORMAT => Ok(header),
            other => Err(format!("{HOOK_FILE} has the format {other}")),
        }
    }

    pub fn read(header: Header, text: Vec<u8>) -> Result<Self, String> {
        let Header { event, matcher, timeout, interpreter, flags, script, .. } = header;
        let form = Form { event, matcher, timeout, interpreter, script, text: script_text(text)? };
        check(&form)?;
        Ok(Self { form, flags })
    }
}

fn pretty(value: &impl Serialize) -> Vec<u8> {
    let mut out = serde_json::to_vec_pretty(value).expect("a hook is plain JSON");
    out.push(b'\n');
    out
}

/// A script as it is shown, hashed and saved: these bytes, and no others.
pub(super) fn script_text(bytes: Vec<u8>) -> Result<String, String> {
    if bytes.len() > MAX_SCRIPT {
        return Err(format!("A script is at most {} KiB.", MAX_SCRIPT / 1024));
    }
    String::from_utf8(bytes).map_err(|_| "The script is not UTF-8 text.".into())
}

fn check(form: &Form) -> Result<(), String> {
    if !CLAUDE_EVENTS.contains(&form.event.as_str()) && !CODEX_EVENTS.contains(&form.event.as_str()) {
        return Err("Choose one of the events.".into());
    }
    if form.matcher.chars().count() > MAX_TEXT || form.matcher.contains(char::is_control) {
        return Err(format!("A matcher is one line of at most {MAX_TEXT} characters."));
    }
    if form.timeout == Some(0) {
        return Err("Enter the timeout in whole seconds, or leave it empty.".into());
    }
    check_script_name(&form.script)?;
    // Any other name ends with an error of PowerShell's own, which refuses
    // nothing: a guard that looks as if it ran.
    let ps1 = Path::new(&form.script).extension().is_some_and(|end| end.eq_ignore_ascii_case("ps1"));
    if matches!(form.interpreter, Interpreter::Pwsh | Interpreter::Powershell) && !ps1 {
        return Err("PowerShell runs only a script whose name ends in .ps1.".into());
    }
    if form.text.len() > MAX_SCRIPT {
        return Err(format!("A script is at most {} KiB.", MAX_SCRIPT / 1024));
    }
    if form.text.trim().is_empty() {
        return Err("The script is empty.".into());
    }
    if form.text.contains('\0') {
        return Err("The script is not text.".into());
    }
    Ok(())
}

/// A name that is the same file on every system and one word in every shell.
pub(super) fn check_script_name(name: &str) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if name.is_empty() || name.len() > 64 || !name.chars().all(plain) {
        return Err("A script's name is 1 to 64 letters, digits, dots, hyphens and underscores.".into());
    }
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) || name.ends_with('.') {
        return Err("A script's name starts with a letter or a digit and does not end in a dot.".into());
    }
    if name.eq_ignore_ascii_case(HOOK_FILE) || check_skill_name(name).is_err() {
        return Err(format!("A script cannot be called {name}."));
    }
    Ok(())
}

/// A file's name made one that a script can have.
pub(super) fn fit_script_name(name: &str) -> String {
    let fit: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') { c } else { '-' }).collect();
    let (stem, end) = fit.rsplit_once('.').unwrap_or((&fit, ""));
    let stem = stem.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let end: String = end.chars().take(10).collect();
    let stem: String = stem.chars().take(50).collect();
    let fit = if end.is_empty() { stem } else { format!("{stem}.{end}") };
    if check_script_name(&fit).is_ok() {
        fit
    } else {
        format!("hook-{}", fit.trim_matches('.')).trim_end_matches('-').to_owned()
    }
}
