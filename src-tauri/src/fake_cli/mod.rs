//! A test executable acting as the provider CLI, without a login or a model.

mod helper;
mod interactive;
#[cfg(test)]
mod tests;
mod transcript;
pub(crate) mod verify;

use crate::provider::Provider;
use serde::Deserialize;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const MARKER: &str = "luna-test-fake-cli.json";
const PROVISION: &str = "luna-test-fake-root";
const PROVISION_TEXT: &[u8] = b"luna disposable fake accounts v1\n";
const RECEIPTS: &str = "luna-test-fake-accounts";
pub(crate) const OFFLINE_REFUSAL: &str = "offline fake CLI mode requires a harness-provisioned disposable account";
const MODEL: &str = "luna-fake";
const ANSWER: &str = "LUNA-FAKE-REPLY";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    provider: Provider,
    scenario: Scenario,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Scenario {
    Smoke,
}

/// The request alone keeps managed updates off. A broken provision must
/// never make an explicitly offline process contact a vendor.
pub(super) fn offline_requested() -> bool {
    std::env::var("LUNA_FAKE_CLI").as_deref() == Ok("1")
}

pub(super) fn prefix(provider: Provider, account: &str) -> std::result::Result<Option<&'static [&'static str]>, String> {
    select(provider, account, offline_requested(), accounts())
}

fn select(
    provider: Provider,
    account: &str,
    offline: bool,
    scope: Result<Scope>,
) -> std::result::Result<Option<&'static [&'static str]>, String> {
    let invalid = |why: &dyn std::fmt::Display| format!("fake CLI provision refused: {why}");
    match scope {
        Ok(Scope::Ready(root)) => prefix_in(&root, account, provider, offline),
        Ok(Scope::Absent(why)) if offline => Err(invalid(&why)),
        Ok(Scope::Absent(_)) => Ok(None),
        Err(e) => Err(invalid(&e)),
    }
}

fn prefix_in(
    root: &Path,
    account: &str,
    provider: Provider,
    offline: bool,
) -> std::result::Result<Option<&'static [&'static str]>, String> {
    if marker(root, account, provider)?.is_none() {
        return if offline { Err(OFFLINE_REFUSAL.into()) } else { Ok(None) };
    }
    Ok(Some(match provider {
        Provider::Claude => &["fake-cli", "claude"],
        Provider::Codex => &["fake-cli", "codex"],
    }))
}

fn marker(root: &Path, account: &str, provider: Provider) -> std::result::Result<Option<Marker>, String> {
    let path = Path::new(account);
    if !path
        .parent()
        .and_then(Path::parent)
        .is_some_and(|p| crate::paths::path_key(&p.to_string_lossy()) == crate::paths::path_key(&root.to_string_lossy()))
    {
        return Ok(None);
    }
    // Unlike the ordinary account registry the fake never allows a linked root.
    for dir in root.parent().into_iter().chain([root]) {
        real_dir(dir).map_err(|e| format!("fake CLI accounts: {e}"))?;
    }
    let path = crate::boundary::account_in(account, root)?;
    let parent = path.parent().expect("checked account has a provider folder");
    for dir in [parent, &path] {
        real_dir(dir).map_err(|e| format!("fake CLI account: {e}"))?;
    }
    let file = path.join(MARKER);
    match fs::symlink_metadata(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(m) if m.is_file() && !crate::boundary::is_link(&m) => {}
        _ => return Err(format!("{MARKER} is not a regular file")),
    }
    let bytes = read_plain(&file, 1024).map_err(|e| format!("cannot read {MARKER}: {e}"))?;
    let parsed: Marker = serde_json::from_slice(&bytes).map_err(|_| format!("invalid {MARKER}"))?;
    if parsed.provider != provider || !parent.ends_with(provider.accounts_dir()) {
        return Err(format!("{MARKER} does not match the account's provider"));
    }
    // Test even a provisioned account on every launch, before the fake
    // opens any account content. A credential link or unreadable entry
    // is also a refusal. Never read or remove credentials here.
    for credential in [".credentials.json", "auth.json"] {
        match fs::symlink_metadata(path.join(credential)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(format!("fake CLI requires no credential file ({credential})")),
        }
    }
    check_receipt(root, provider, &path).map_err(|e| format!("fake CLI account was not provisioned by the harness: {e}"))?;
    match parsed.scenario {
        Scenario::Smoke => Ok(Some(parsed)),
    }
}

fn receipt_dir(root: &Path) -> &Path {
    root.parent().expect("checked accounts root is beside the executable")
}

fn account_id(account: &Path) -> Result<String> {
    Ok(crate::held::Dir::open_itself(account)?.id()?)
}

fn check_receipt(root: &Path, provider: Provider, account: &Path) -> Result<()> {
    let receipts = receipt_dir(root).join(RECEIPTS);
    real_dir(&receipts)?;
    let dir = receipts.join(provider.accounts_dir());
    real_dir(&dir)?;
    let receipt = dir.join(account.file_name().ok_or("no fake account name")?);
    if read_plain(&receipt, 128)? != account_id(account)?.as_bytes() {
        return Err("fake account directory identity changed".into());
    }
    Ok(())
}

fn provision_account(root: &Path, provider: Provider, name: &str) -> Result<PathBuf> {
    crate::accounts::validate_name(name)?;
    // No adoption of an existing account, even if it is empty.
    let dir = create_below(root, &[provider.accounts_dir()])?;
    let account = dir.join(name);
    fs::create_dir(&account).map_err(|e| format!("cannot create a new fake account: {e}"))?;
    let receipts = create_below(receipt_dir(root), &[RECEIPTS, provider.accounts_dir()])?;
    crate::secret::create_private(&receipts.join(name))?.write_all(account_id(&account)?.as_bytes())?;
    json_line(&mut crate::secret::create_private(&account.join(MARKER))?, &serde_json::json!({"provider":provider,"scenario":"smoke"}))?;
    Ok(account)
}

fn real_dir(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || crate::boundary::is_link(&meta) {
        return Err(format!("{} is not an unlinked directory", path.display()).into());
    }
    Ok(())
}

/// One component per step, checking existing directories before going below.
fn create_below(account: &Path, components: &[&str]) -> Result<PathBuf> {
    let mut path = account.to_owned();
    for part in components {
        path.push(part);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        real_dir(&path)?;
    }
    Ok(path)
}

/// The test executable's own data folder, including its Windows core copy.
/// Neither --data-dir nor --window-exe can nominate a different fake root.
fn anchor(exe: &Path) -> Option<&Path> {
    let dir = exe.parent()?;
    if cfg!(windows)
        && dir.ends_with(Path::new("core").join(crate::ipc::copy_key()))
        && exe.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.ends_with("-core"))
    {
        dir.parent()?.parent()
    } else {
        Some(dir)
    }
}

enum Scope {
    Ready(PathBuf),
    Absent(&'static str),
}

impl Scope {
    fn required(self) -> Result<PathBuf> {
        match self {
            Self::Ready(root) => Ok(root),
            Self::Absent(why) => Err(why.into()),
        }
    }
}

fn provisioned_accounts(exe: &Path, data: &Path) -> Result<Scope> {
    let bound = anchor(exe).ok_or("cannot locate the test executable's data folder")?;
    if !exe.is_absolute() || data != bound {
        return Ok(Scope::Absent("fake CLI data folder must be the test executable's own folder"));
    }
    // Check top-down before the first read under any ancestor. A canonicalized
    // match alone would bless a junction from a test tree into an ordinary one.
    let walking = exe.parent().ok_or("no test executable folder")?.ancestors().collect::<Vec<_>>();
    for dir in walking.into_iter().rev() {
        real_dir(dir)?;
    }
    let provision = bound.join(PROVISION);
    let bytes = match read_plain(&provision, (PROVISION_TEXT.len() + 1) as u64) {
        Ok(bytes) => bytes,
        Err(e) if not_found(e.as_ref()) => return Ok(Scope::Absent("missing luna-test-fake-root beside the test executable")),
        Err(e) => return Err(format!("cannot read {PROVISION}: {e}").into()),
    };
    if bytes != PROVISION_TEXT && bytes != b"luna disposable fake accounts v1\r\n" {
        return Err(format!("invalid {PROVISION}; expected 'luna disposable fake accounts v1' followed by LF or CRLF").into());
    }
    let root = bound.join("accounts");
    real_dir(&root)?;
    Ok(Scope::Ready(root))
}

fn plain_file(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || crate::boundary::is_link(&meta) {
        return Err(format!("{} is not an unlinked file", path.display()).into());
    }
    Ok(())
}

fn read_plain(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = crate::boundary::open_no_follow(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || crate::boundary::is_link(&meta) {
        return Err(format!("{} is not an unlinked file", path.display()).into());
    }
    let mut bytes = vec![];
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("file is too large".into());
    }
    Ok(bytes)
}

fn not_found(e: &(dyn std::error::Error + 'static)) -> bool {
    e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
}

fn default_accounts_only(root: PathBuf, custom: Option<&str>) -> Scope {
    if custom.is_some() {
        return Scope::Absent("fake CLI mode does not accept a custom accounts root");
    }
    Scope::Ready(root)
}

fn accounts() -> Result<Scope> {
    let data = crate::paths::data_dir();
    let root = match provisioned_accounts(&std::env::current_exe()?, &data)? {
        Scope::Ready(root) => root,
        absent => return Ok(absent),
    };
    match plain_file(&data.join("settings.json")) {
        Err(e) if not_found(e.as_ref()) => {}
        checked => checked?,
    }
    let settings = crate::settings::get_checked().map_err(|_| "cannot read or parse settings.json for fake CLI provisioning")?;
    Ok(default_accounts_only(root, settings.accounts_root.as_deref()))
}

pub(super) fn from_args() -> bool {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("fake-cli") => run(args.collect()),
        Some("fake-cli-provision") => provision(args.collect()),
        Some("fake-cli-check") => verify::run(),
        _ => return false,
    };
    match result {
        Ok(()) => true,
        Err(e) => {
            eprintln!("Luna fake CLI: {e}");
            std::process::exit(1);
        }
    }
}

fn provision(args: Vec<String>) -> Result<()> {
    crate::elevation::guard()?;
    let [provider, name] = args.as_slice() else { return Err("expected fake-cli-provision claude|codex <new-account-name>".into()) };
    let provider = Provider::ALL.into_iter().find(|p| p.as_str() == provider).ok_or("expected claude or codex")?;
    let account = provision_account(&accounts()?.required()?, provider, name)?;
    println!("{}", account.display());
    Ok(())
}

fn run(mut args: Vec<String>) -> Result<()> {
    let (provider, env) = match args.first().map(String::as_str) {
        Some("claude") => (Provider::Claude, "CLAUDE_CONFIG_DIR"),
        Some("codex") => (Provider::Codex, "CODEX_HOME"),
        _ => return Err("expected fake-cli claude or fake-cli codex".into()),
    };
    args.remove(0);
    crate::elevation::guard()?;
    // A fake child of a Windows core copy has no --data-dir argument.
    let exe = std::env::current_exe()?;
    crate::paths::set_data_dir(anchor(&exe).ok_or("no fake CLI data folder")?.to_owned());
    let account = std::env::var(env)?;
    marker(&accounts()?.required()?, &account, provider)?.ok_or(OFFLINE_REFUSAL)?;
    let cwd = std::env::current_dir()?;
    let account = Path::new(&account);
    if args.iter().any(|a| a == "--version") {
        println!("{} ({})", crate::cli::floor(provider), provider.as_str());
    } else if provider == Provider::Codex && args.starts_with(&["debug".into(), "models".into()]) {
        println!("{}", serde_json::json!({"models":[{"slug":MODEL,"display_name":"Luna fake"}]}));
    } else if provider == Provider::Claude && args.iter().any(|a| a == "-p") {
        if flag(&args, "--input-format") != Some("stream-json") || flag(&args, "--output-format") != Some("stream-json") {
            return Err("expected Claude stream-json formats".into());
        }
        helper::claude(account, &cwd, &args)?;
    } else if provider == Provider::Codex && args.first().is_some_and(|a| a == "app-server") {
        helper::codex(account, &cwd, &args)?;
    } else {
        interactive::run(provider, account, &cwd, &args)?;
    }
    Ok(())
}

fn flag<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2).find(|a| a[0] == key).map(|a| a[1].as_str())
}

fn uuid() -> String {
    let h = crate::secret::random_hex(16);
    format!("{}-{}-4{}-8{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..])
}

fn thread_id(id: &str) -> Result<&str> {
    if id.len() == 36 && id.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
    {
        Ok(id)
    } else {
        Err("invalid scripted thread UUID".into())
    }
}

fn json_line(out: &mut impl Write, value: &serde_json::Value) -> Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}
