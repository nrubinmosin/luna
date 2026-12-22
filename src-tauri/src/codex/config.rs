//! How Codex reads config layers for an account (`CODEX_HOME`).

use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

pub fn account_file(account_path: &str) -> Result<PathBuf, String> {
    if account_path.is_empty() {
        return Err("No account selected".into());
    }
    Ok(Path::new(account_path).join("config.toml"))
}

/// Reads the document, or returns an empty one when the file is missing.
/// An unreadable or invalid file returns an error so a preflight check
/// cannot mistake it for an empty config.
/// Codex or an editor rewriting the file in place can be caught midway —
/// blank, cut short, or on Windows held open — so such a read looks again a
/// moment later. Blank on every look, the file is blank, and an empty
/// document loses nothing of it. Read as a settings file is
/// (`boundary::read_settings_file`): a plain file of at most
/// `boundary::SETTINGS_MAX` bytes, a link to one followed, so a FIFO there
/// holds no sync or start that reads it. A parse error says
/// where (`not_toml`), never what is there.
pub fn read(path: &Path) -> Result<DocumentMut, String> {
    #[cfg(test)]
    if EMPTY_MACHINE_LAYERS.get() && (path == system_layer() || (cfg!(unix) && path == Path::new(SYSTEM_MANAGED_LAYER))) {
        return Ok(DocumentMut::new());
    }
    let mut looks = 0;
    loop {
        let read = crate::boundary::read_settings_file(path, crate::boundary::SETTINGS_MAX)
            .and_then(|bytes| bytes.map(|b| String::from_utf8(b).map_err(std::io::Error::other)).transpose());
        let got = match read {
            Ok(Some(text)) => match text.parse::<DocumentMut>() {
                Ok(doc) if !text.trim().is_empty() => return Ok(doc),
                Ok(doc) => Ok(doc),
                Err(e) => Err(not_toml(path, &text, &e)),
            },
            Ok(None) => return Ok(DocumentMut::new()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        };
        looks += 1;
        if looks == 3 {
            return got;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A file that does not parse as TOML, by its path and the line and column
/// where it stops parsing: not toml_edit's own message, which quotes the line
/// and can name a key of it, and goes where the start's error goes (a
/// helper's failure record, a chat's error). The file may be a link to one
/// that is not a config at all.
fn not_toml(path: &Path, text: &str, e: &toml_edit::TomlError) -> String {
    format!("{} {}", path.display(), toml_unparsed(text, e))
}

/// `not_toml` without the path, for a text whose file the caller names:
/// "does not parse as TOML (line L, column C)", nothing of the text.
pub(crate) fn toml_unparsed(text: &str, e: &toml_edit::TomlError) -> String {
    let Some((line, column)) = toml_error_position(text, e) else {
        return "does not parse as TOML".into();
    };
    format!("does not parse as TOML (line {line}, column {column})")
}

pub(crate) fn toml_error_position(text: &str, e: &toml_edit::TomlError) -> Option<(usize, usize)> {
    let at = e.span()?.start.min(text.len());
    let before = &text[..text.floor_char_boundary(at)];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    Some((line, column))
}

#[cfg(test)]
thread_local! {
    static EMPTY_MACHINE_LAYERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Isolate a test's launch from machine policy while keeping its account
/// and project fixtures. Each test runs on its own thread.
#[cfg(test)]
pub(crate) fn use_empty_machine_layers_for_test() {
    EMPTY_MACHINE_LAYERS.set(true);
}

/// The layers below the command line that Codex loads for a session in
/// `folder`, lowest first, each with whether it surely does: its system one
/// (`system_layer`) and the account's, then the project's (`project_root_and_layers`)
/// as Codex decides each (`trust::Decisions`; `trust_key` follows the
/// launch override). One saved as untrusted Codex leaves out, a parse
/// error in it and all (config/src/loader/mod.rs at rust-v0.171.0), and so
/// does Luna. One with no decision saved is in, but not surely: the person
/// may trust it at Codex's trust screen, after Luna has read it, or never,
/// so a reader takes what it holds but no parse error of it for an error.
fn loaded_layers(account_path: &str, folder: &str, trust_key: Option<&str>) -> Result<Vec<(PathBuf, bool)>, String> {
    let (root, project) = project_root_and_layers(account_path, folder)?;
    let trust = super::trust::Decisions::of(account_path, folder, trust_key);
    let root = root.to_string_lossy().into_owned();
    let mut files = vec![(system_layer(), true), (account_file(account_path)?, true)];
    for file in project {
        match trust.layer_decision(&layer_dir(&file), &root, folder) {
            Some(false) => {}
            decided => files.push((file, decided.is_some())),
        }
    }
    Ok(files)
}

/// Check every layer the session could read, including a project the user
/// may trust at the prompt. Luna does not pass a Codex config profile.
pub(crate) fn alt_z_undo(account: &str, folder: &str, trust_key: Option<&str>) -> bool {
    let Ok(layers) = loaded_layers(account, folder, trust_key) else { return false };
    layers.into_iter().map(|(path, _)| path).chain(managed_layers()).all(|file| read(&file).is_ok_and(|doc| keeps_alt_z_undo(&doc)))
}

fn keeps_alt_z_undo(doc: &DocumentMut) -> bool {
    if doc.get("profile").is_some() {
        return false;
    }
    let Some(tui) = doc.get("tui") else { return true };
    let Some(tui) = tui.as_table_like() else { return false };
    let Some(keymap) = tui.get("keymap") else { return true };
    let Some(contexts) = keymap.as_table_like() else { return false };
    contexts.iter().all(|(context, actions)| {
        actions.as_table_like().is_some_and(|actions| {
            actions.iter().all(|(action, binding)| {
                let is_undo = context == "composer" && action == "undo";
                let keeps = |binding: &str| {
                    if is_undo {
                        is_alt_z(binding)
                    } else {
                        !binding.split_whitespace().any(is_alt_z)
                    }
                };
                if let Some(binding) = binding.as_str() {
                    keeps(binding)
                } else if let Some(bindings) = binding.as_array() {
                    if is_undo {
                        bindings.iter().any(|b| b.as_str().is_some_and(keeps)) && bindings.iter().all(|b| b.as_str().is_some())
                    } else {
                        bindings.iter().all(|b| b.as_str().is_some_and(keeps))
                    }
                } else {
                    false
                }
            })
        })
    })
}

fn is_alt_z(key: &str) -> bool {
    // Codex normalizes the stroke before assigning it (tui_keymap.rs).
    let mut parts = key.trim().split('-').filter(|part| !part.is_empty());
    parts.next().is_some_and(|m| m.eq_ignore_ascii_case("alt") || m.eq_ignore_ascii_case("option"))
        && parts.next().is_some_and(|k| k.eq_ignore_ascii_case("z"))
        && parts.next().is_none()
}

/// Whether the installed CLI's bundled catalog can describe this launch.
/// A custom catalog, endpoint or unresolved layer leaves that to Codex.
pub(crate) fn uses_openai_catalog(account_path: &str, folder: &str) -> bool {
    let trust = super::trust::override_key(folder);
    uses_openai_catalog_in(account_path, folder, Some(&trust), std::env::var_os("OPENAI_BASE_URL").as_deref())
}

fn uses_openai_catalog_in(account: &str, folder: &str, trust: Option<&str>, env_url: Option<&std::ffi::OsStr>) -> bool {
    let Ok(layers) = loaded_layers(account, folder, trust) else { return false };
    let mut provider = None;
    let mut endpoint = None;
    let layers = layers
        .into_iter()
        .enumerate()
        .map(|(index, (file, sure))| (file, sure, index >= 2))
        .chain(managed_layers().into_iter().map(|file| (file, true, false)));
    for (file, sure, project) in layers {
        let Ok(doc) = read(&file) else { return false };
        // Luna passes no --profile. A legacy selector or a remote config
        // source leaves the local layer calculation inconclusive.
        if ["model_catalog_json", "profile", "config_server"].iter().any(|key| doc.contains_key(key)) {
            return false;
        }
        for (key, value, stock) in
            [("model_provider", &mut provider, "openai"), ("openai_base_url", &mut endpoint, "https://api.openai.com/v1")]
        {
            if let Some(item) = doc.get(key) {
                let Some(s) = item.as_str().filter(|_| sure) else { return false };
                // Codex 0.179.0 ignores these keys in project config. A
                // project can make the check more conservative, but cannot
                // turn an account's override back into the stock provider.
                if project {
                    if s != stock {
                        return false;
                    }
                } else {
                    *value = Some(s.to_owned());
                }
            }
        }
    }
    fn openai_url(url: &str) -> bool {
        url.trim_end_matches('/') == "https://api.openai.com/v1"
    }
    provider.as_deref().is_none_or(|p| p == "openai")
        && endpoint.as_deref().is_none_or(openai_url)
        && env_url.is_none_or(|url| url.to_str().is_some_and(openai_url))
}

/// What Codex's config stack sets of auto-compaction for a session
/// (codex/compact.rs), each key the highest layer's that sets it.
#[derive(Debug, Default, PartialEq)]
pub struct Compaction {
    pub context_window: Option<i64>,
    pub token_limit: Option<i64>,
    pub model_catalog: Option<PathBuf>,
    /// `model_auto_compact_token_limit_scope`: `total` unset.
    pub scope: Option<String>,
    pub post_turn_pct: Option<f64>,
}

pub(crate) const AUTO_COMPACT_LIMIT_KEY: &str = "model_auto_compact_token_limit";

/// `Compaction` for a session in `folder`: the layers Codex is known to load
/// below the command line, Luna's limit if given, then the managed layer. A layer Codex
/// surely loads that will not read is an error: what it says is not known.
pub fn compaction(account_path: &str, folder: &str, trust_key: Option<&str>, limit: Option<u32>) -> Result<Compaction, String> {
    let below = loaded_layers(account_path, folder, trust_key)?.into_iter().filter_map(|(file, sure)| sure.then_some(file));
    compaction_from_layers(below, managed_layers(), limit)
}

fn compaction_from_layers(
    below: impl IntoIterator<Item = PathBuf>,
    managed: impl IntoIterator<Item = PathBuf>,
    limit: Option<u32>,
) -> Result<Compaction, String> {
    let mut out = Compaction { token_limit: limit.map(i64::from), ..Default::default() };
    let layers = below.into_iter().map(|file| (file, false)).chain(managed.into_iter().map(|file| (file, true)));
    for (file, managed) in layers {
        let doc = read(&file)?;
        let int = |key: &str| doc.get(key).and_then(|v| v.as_integer());
        out.context_window = int("model_context_window").or(out.context_window);
        out.token_limit = int(AUTO_COMPACT_LIMIT_KEY).filter(|_| managed || limit.is_none()).or(out.token_limit);
        // Keep the spelling from the highest layer so the reader can refuse
        // a relative, share or device path before touching it.
        if let Some(path) = doc.get("model_catalog_json") {
            out.model_catalog = Some(PathBuf::from(path.as_str().unwrap_or_default()));
        }
        out.scope = string_at(&doc, "model_auto_compact_token_limit_scope").or(out.scope);
        let pct = doc.get("model_post_turn_compact_threshold_percent").and_then(|v| v.as_float().or(v.as_integer().map(|n| n as f64)));
        out.post_turn_pct = pct.or(out.post_turn_pct);
    }
    Ok(out)
}

/// Codex's system layer, under the account's in its stack (0.169.0,
/// codex-rs/config loader `system_config_toml_file`):
/// `<ProgramData>\OpenAI\Codex\config.toml` on Windows, `/etc/codex/config.toml`
/// elsewhere.
pub(crate) fn system_layer() -> PathBuf {
    #[cfg(windows)]
    return program_data().join("OpenAI").join("Codex").join("config.toml");
    #[cfg(not(windows))]
    PathBuf::from("/etc/codex/config.toml")
}

/// The ProgramData folder as Codex finds it, the known folder
/// (`FOLDERID_ProgramData`, config/src/loader/mod.rs at rust-v0.171.0), not
/// the `ProgramData` variable Luna inherits, which whoever started it may
/// have set to anything; `C:\ProgramData` where the shell has none.
#[cfg(windows)]
fn program_data() -> PathBuf {
    known_program_data().unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
}

#[cfg(windows)]
fn known_program_data() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::core::{GUID, HRESULT, PWSTR};
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_ProgramData, KF_FLAG_DEFAULT, KNOWN_FOLDER_FLAG};
    // The call itself, not the windows crate's wrapper, which drops the
    // path it was handed back on a failure: the caller frees it whether the
    // call succeeds or not (SHGetKnownFolderPath's documentation).
    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(rfid: *const GUID, flags: KNOWN_FOLDER_FLAG, token: HANDLE, path: *mut PWSTR) -> HRESULT;
    }
    let mut path = PWSTR::null();
    // SAFETY: `path` is the shell's to fill, with a NUL-ended string it
    // allocated with CoTaskMemAlloc, or with null; it is read only on
    // success and when not null, and freed once whatever the call returned.
    let known = unsafe {
        let got = SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_DEFAULT, HANDLE::default(), &mut path);
        // Wide as it is: a folder name need not be valid UTF-16.
        let wide = (got.is_ok() && !path.is_null()).then(|| std::ffi::OsString::from_wide(path.as_wide()));
        if !path.is_null() {
            CoTaskMemFree(Some(path.0.cast_const().cast()));
        }
        wide
    };
    known.filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// The `.codex/config.toml` of each folder Codex reads a project layer from
/// for a session in `folder`, lowest first, as 0.169.0 finds them
/// (codex-rs/config loader `discover_project_root`, `discover_project_layers`):
/// from the project root down to the folder, or the folder's alone without
/// one. The root is the nearest folder holding one of the account's
/// `project_root_markers` (system, account and managed layers, the later
/// one's, the managed one's above all as Codex applies it first; `.git`
/// without one; none for an empty list), where a `.git` folder counts only
/// with a `HEAD` in it. Not the account's own folder, should it be one of
/// them. Err where the markers cannot be read, as Codex would not start.
/// With them the project root they start from: the folder itself where no
/// marker is found, as Codex has it.
pub(crate) fn project_root_and_layers(account_path: &str, folder: &str) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let (root, dirs) = project_root_and_dirs(account_path, folder)?;
    let layers = dirs
        .into_iter()
        .map(|d| d.join(".codex"))
        .filter(|codex| codex.is_dir() && !crate::pty::same_dir(&codex.to_string_lossy(), account_path))
        .map(|codex| codex.join("config.toml"))
        .collect();
    Ok((root, layers))
}

/// Candidate layer directories, before inspecting each `.codex` entry.
pub(super) fn project_root_and_dirs<'a>(account_path: &str, folder: &'a str) -> Result<(PathBuf, Vec<&'a Path>), String> {
    // The highest layer's value replaces the others' whole, and only what is
    // left is checked, as Codex checks the merged value: a layer below with
    // one it would refuse refuses nothing.
    let mut said = None;
    for file in [system_layer(), account_file(account_path)?].into_iter().chain(managed_layers()) {
        if let Some(item) = read(&file)?.get("project_root_markers") {
            said = Some((file, item.clone()));
        }
    }
    let mut markers = vec![".git".to_string()];
    if let Some((file, item)) = said {
        let list = item.as_array().ok_or_else(|| format!("{}: project_root_markers is not a list", file.display()))?;
        markers = list
            .iter()
            .map(|m| m.as_str().map(str::to_owned).ok_or_else(|| format!("{}: project_root_markers holds a non-string", file.display())))
            .collect::<Result<_, _>>()?;
    }
    let folder = Path::new(folder);
    let marks = |d: &Path| {
        markers.iter().any(|m| {
            let p = d.join(m);
            p.exists() && (m != ".git" || !p.is_dir() || p.join("HEAD").exists())
        })
    };
    let root = folder.ancestors().find(|d| marks(d));
    let mut dirs: Vec<&Path> = match root {
        Some(root) => folder.ancestors().take_while(|d| *d != root).chain([root]).collect(),
        None => vec![folder],
    };
    dirs.reverse();
    Ok((root.unwrap_or(folder).to_path_buf(), dirs))
}

/// The folder a project layer's `.codex/config.toml` is in.
pub(crate) fn layer_dir(file: &Path) -> String {
    file.parent().and_then(Path::parent).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The project layers whose `developer_instructions` a run of `account_path`
/// in `folder` reads: those Codex trusts (`super::trust::Decisions`), and
/// none at or below a folder saved as untrusted, which Luna leaves out where
/// unsure: a layer left out loses its text from Luna's `-c`, one put in would
/// bring back text Codex skipped.
fn instruction_layers(account_path: &str, folder: &str, trust_key: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let (root, layers) = project_root_and_layers(account_path, folder)?;
    let trust = super::trust::Decisions::of(account_path, folder, trust_key);
    let root = root.to_string_lossy().into_owned();
    Ok(layers
        .into_iter()
        .filter(|file| {
            let dir = layer_dir(file);
            trust.layer_trusted(&dir, &root, folder) && !trust.untrusted_between(&root, &dir)
        })
        .collect())
}
/// What Codex's own config stack sets `developer_instructions` to for a
/// session on `account_path` in `folder`, and what Luna could not be sure of.
#[derive(Debug, Default, PartialEq)]
pub struct StackInstructions {
    pub value: Option<String>,
    /// Layers Luna could not read, or that come above its `-c`: what it
    /// gives may not be what the session gets, said in what Luna applied.
    pub unsure: Vec<String>,
}

const SYSTEM_MANAGED_LAYER: &str = "/etc/codex/managed_config.toml";

/// The managed layer Codex reads from a file above the command line's `-c`,
/// for every reader of Luna's: `/etc/codex/managed_config.toml` on Unix, and
/// none on Windows, where `CODEX_HOME/managed_config.toml` is skipped by
/// default (config/src/loader/layer_io.rs at rust-v0.167.0 and
/// rust-v0.171.0; 0.171.0 says it "is no longer supported on Windows"). Its
/// macOS MDM layer is no file Luna reads.
pub(crate) fn managed_layers() -> Vec<PathBuf> {
    #[cfg(test)]
    if let Some(file) = MANAGED_FOR_TEST.with(|m| m.borrow().clone()) {
        return vec![file];
    }
    if cfg!(unix) {
        vec![PathBuf::from(SYSTEM_MANAGED_LAYER)]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
thread_local! {
    /// A file a test puts in the place of the machine's managed layer
    /// (`managed_layers`), for its own thread alone.
    pub(crate) static MANAGED_FOR_TEST: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Codex 0.171 can override or constrain approval above the launch flags.
/// A customer config server and a managed ChatGPT workspace may deliver
/// requirements at startup, so absence of the local cache is insufficient.
pub(super) fn approval_is_unmanaged(account: &str, folder: &str) -> bool {
    if !requirements_clear() || !approval_layers_clear(managed_layers()) {
        return false;
    }
    let Ok(account_file) = account_file(account) else { return false };
    let Ok((_, projects)) = project_root_and_layers(account, folder) else { return false };
    let config_files = [system_layer(), account_file].into_iter().chain(projects);
    let uses_file_credentials = config_files
        .map(|f| read(&f))
        .all(|doc| doc.is_ok_and(|doc| doc.get("cli_auth_credentials_store").is_none_or(|v| v.as_str() == Some("file"))));
    uses_file_credentials && cloud_config_is_absent(Path::new(account))
}

pub(super) fn requirements_clear() -> bool {
    #[cfg(test)]
    if !cfg!(target_os = "macos") && EMPTY_MACHINE_LAYERS.get() {
        return true;
    }
    system_requirements().is_some_and(|file| approval_layers_clear([file]))
}

fn approval_layers_clear(files: impl IntoIterator<Item = PathBuf>) -> bool {
    files.into_iter().all(|file| {
        read(&file).is_ok_and(|doc| {
            ["approval_policy", "approvals_reviewer", "allowed_approval_policies", "allowed_approvals_reviewers", "config_server"]
                .iter()
                .all(|key| doc.get(key).is_none())
                && doc.get("cli_auth_credentials_store").is_none_or(|v| v.as_str() == Some("file"))
        })
    })
}

pub(super) fn sandbox_requirement() -> Option<super::environment::Sandbox> {
    use super::environment::Sandbox;

    #[cfg(test)]
    if EMPTY_MACHINE_LAYERS.get() {
        return None;
    }
    let Some(doc) = system_requirements().and_then(|file| read(&file).ok()) else { return Some(Sandbox::Unknown) };
    sandbox_requirement_in(&doc)
}

fn sandbox_requirement_in(doc: &DocumentMut) -> Option<super::environment::Sandbox> {
    use super::environment::Sandbox;

    if doc.is_empty() {
        return None;
    }
    let restricted_to = |key: &str, modes: &[&str]| {
        doc.get(key)
            .and_then(toml_edit::Item::as_array)
            .is_some_and(|values| !values.is_empty() && values.iter().all(|v| v.as_str().is_some_and(|s| modes.contains(&s))))
    };
    Some(
        if doc.len() == 1
            && (restricted_to("allowed_sandbox_modes", &["read-only", "workspace-write"])
                || restricted_to("allowed_permission_profiles", &[":read-only", ":workspace"]))
        {
            Sandbox::Sandboxed
        } else {
            Sandbox::Unknown
        },
    )
}

pub(super) fn cloud_config_is_absent(account: &Path) -> bool {
    let read = |name| crate::boundary::read_settings_file(&account.join(name), crate::boundary::SETTINGS_MAX);
    if !matches!(read("cloud-config-bundle-cache.json"), Ok(None)) {
        return false;
    }
    match read("auth.json") {
        Ok(None) => true,
        Ok(Some(bytes)) => serde_json::from_slice::<serde_json::Value>(&bytes).is_ok_and(|auth| {
            if auth["tokens"].is_null() {
                return auth["auth_mode"].as_str().is_none_or(|mode| mode == "apikey");
            }
            // Codex's 0.171 loader fetches cloud requirements for managed
            // plans. An unrecognized or unreadable plan stays unknown.
            auth["tokens"]["id_token"].as_str().and_then(super::limits::jwt_claims).is_some_and(|claims| {
                matches!(
                    claims["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str(),
                    Some("free" | "go" | "plus" | "pro" | "prolite")
                )
            })
        }),
        Err(_) => false,
    }
}

#[cfg(target_os = "macos")]
fn system_requirements() -> Option<PathBuf> {
    // Codex reads forced config and requirements preferences through
    // CoreFoundation. Luna cannot establish their absence on this platform.
    None
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system_requirements() -> Option<PathBuf> {
    Some(PathBuf::from("/etc/codex/requirements.toml"))
}

#[cfg(windows)]
fn system_requirements() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::core::w;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY};

    let mut path = [0u16; 260];
    let mut bytes = (path.len() * 2) as u32;
    // SAFETY: The registry writes at most the stated buffer size.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Policies\OpenAI\Codex"),
            w!("RequirementsPath"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(path.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status == ERROR_SUCCESS {
        let end = path.iter().position(|&c| c == 0)?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
        return path.is_absolute().then_some(path);
    }
    if status != ERROR_FILE_NOT_FOUND && status != ERROR_PATH_NOT_FOUND {
        return None;
    }
    known_program_data().map(|data| data.join("OpenAI").join("Codex").join("requirements.toml"))
}

/// `developer_instructions` as Codex's config stack sets it, which a `-c` of
/// Luna's replaces whole (a higher layer's string takes a lower one's place,
/// codex-rs/config): the system layer (`system_layer`), the
/// account's `config.toml`, the project's layers the run trusts
/// (`instruction_layers`; `trust_key` follows the launch override),
/// each later one's value over the earlier. No
/// profile: 0.167.2 refuses to start on a `profile = "<name>"` in a config
/// (`[profiles.<name>]` is legacy), and a `--profile`, which Luna never
/// passes, is a user layer (`<name>.config.toml`) below the `-c`
/// (codex-rs/config `ConfigLayerSource::precedence`; docs/cli-compatibility.md).
/// A managed layer comes above the `-c` itself:
/// one that sets the key, or one Luna cannot read, is said in `unsure`, and
/// the session is started all the same (ADR-0026).
pub fn developer_instructions_in(account_path: &str, folder: &str, trust_key: Option<&str>) -> StackInstructions {
    let mut out = StackInstructions::default();
    let mut files = vec![system_layer(), Path::new(account_path).join("config.toml")];
    match instruction_layers(account_path, folder, trust_key) {
        Ok(layers) => files.extend(layers),
        Err(e) => out.unsure.push(format!("{e}: the project's developer_instructions not read")),
    }
    for file in files {
        match std::fs::read_to_string(&file) {
            Ok(text) => match text.parse::<DocumentMut>() {
                Ok(doc) => {
                    if let Some(v) = string_at(&doc, "developer_instructions") {
                        out.value = Some(v);
                    }
                }
                Err(e) => out.unsure.push(format!("{}: its developer_instructions not read", not_toml(&file, &text, &e))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => out.unsure.push(format!("{}: {e}: its developer_instructions not read", file.display())),
        }
    }
    for file in managed_layers() {
        match std::fs::read_to_string(&file) {
            Ok(text) => match text.parse::<DocumentMut>() {
                Ok(doc) if doc.get("developer_instructions").is_some() => out.unsure.push(format!(
                    "{} sets developer_instructions, above the command line's: what Luna gives may not reach the session",
                    file.display()
                )),
                Ok(_) => {}
                Err(e) => out.unsure.push(format!("{}: it may set developer_instructions over Luna's", not_toml(&file, &text, &e))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => out.unsure.push(format!("{}: {e}: it may set developer_instructions over Luna's", file.display())),
        }
    }
    out
}

/// For lookups only: a config that will not parse simply has nothing to say.
/// One look, as nothing is written back.
pub fn read_or_empty(path: &Path) -> DocumentMut {
    std::fs::read_to_string(path).ok().and_then(|t| t.parse().ok()).unwrap_or_default()
}

/// Whether the account's config.toml names a `windows.sandbox`: the user's
/// choice, which Luna does not override with its own (codex/launch.rs
/// `codex_windows_sandbox`). Not a project's `.codex/config.toml`: that is
/// the repository's say, and Luna's sandbox stands over it as ever.
pub fn windows_sandbox_set(account_path: &str) -> bool {
    account_file(account_path).is_ok_and(|f| read_or_empty(&f).get("windows").and_then(|w| w.get("sandbox")).is_some())
}

/// A string-valued top-level key, trimmed; None for anything else.
pub fn string_at(doc: &DocumentMut, key: &str) -> Option<String> {
    let s = doc.get(key)?.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_undo_recognizes_normalized_alt_z_in_undo_and_conflicting_bindings() {
        let allowed = |action: &str, binding: &str| {
            let doc = format!("[tui.keymap.composer]\n{action} = '{binding}'\n").parse().unwrap();
            keeps_alt_z_undo(&doc)
        };
        for key in ["alt-z", "option-z", "ALT-Z", "OpTiOn-Z", " --option--Z-- "] {
            assert!(allowed("undo", key), "{key}");
            assert!(!allowed("submit", key), "{key}");
            assert!(!allowed("submit", &format!("ctrl-x\u{a0}{key}")), "{key} in a chord");
        }
        for key in ["opt-z", "meta-z", "shift-alt-z", "alt-alt-z"] {
            assert!(!allowed("undo", key), "{key}");
        }
    }

    #[test]
    fn codex_undo_checks_account_project_and_managed_layers() {
        use_empty_machine_layers_for_test();
        let project = crate::golden::project();
        let root = Path::new(&project);
        let account = root.join("account");
        let project_config = root.join(".codex/config.toml");
        let managed = root.join("managed.toml");
        std::fs::create_dir_all(&account).unwrap();
        std::fs::create_dir_all(project_config.parent().unwrap()).unwrap();
        managed_at(Some(managed.clone()));
        let allowed = || alt_z_undo(account.to_str().unwrap(), &project, None);
        assert!(allowed());

        for file in [account.join("config.toml"), project_config, managed] {
            for (text, expected) in [
                ("[tui.keymap.composer]\nsubmit = 'ctrl-enter'\n", true),
                ("[tui.keymap.composer]\nundo = ['f7', 'alt-z']\n", true),
                ("[tui.keymap.composer]\nundo = 'f7'\n", false),
                ("[tui.keymap.composer]\nundo = []\n", false),
                ("[tui.keymap.composer]\nsubmit = 'alt-z'\n", false),
                ("[tui.keymap.global]\nleader = 'alt-z'\n", false),
                ("[tui.keymap.chat]\ninterrupt_turn = ['ctrl-x alt-z']\n", false),
                ("tui.keymap = 'unknown'\n", false),
                ("profile = 'work'\n", false),
                ("[broken", false),
            ] {
                std::fs::write(&file, text).unwrap();
                assert_eq!(allowed(), expected, "{}: {text}", file.display());
            }
            std::fs::remove_file(file).unwrap();
        }
        managed_at(None);
    }

    #[test]
    fn bundled_catalog_requires_a_resolved_openai_config() {
        use_empty_machine_layers_for_test();
        let root = tempfile::tempdir().unwrap();
        let account = root.path().join("account");
        let project = root.path().join("project");
        std::fs::create_dir(&account).unwrap();
        std::fs::create_dir_all(project.join(".codex")).unwrap();
        let user_file = account.join("config.toml");
        let project_file = project.join(".codex/config.toml");
        let account = account.to_str().unwrap();
        let folder = project.to_str().unwrap();
        let eligible = |trust, env| uses_openai_catalog_in(account, folder, trust, env);
        assert!(eligible(None, None));
        assert!(!eligible(None, Some(std::ffi::OsStr::new("http://localhost"))));
        let trust = toml_edit::Key::new(folder);
        let untrusted = format!("[projects.{trust}]\ntrust_level = 'untrusted'\n");
        for custom in ["model_provider = 'local'", "model_catalog_json = 'models.json'"] {
            std::fs::write(&user_file, custom).unwrap();
            assert!(!eligible(None, None));
            std::fs::write(&user_file, &untrusted).unwrap();
            std::fs::write(&project_file, custom).unwrap();
            assert!(eligible(None, None));
            assert!(!eligible(Some(folder), None));
            std::fs::remove_file(&project_file).unwrap();
        }
        for unsupported in ["openai_base_url = 'http://localhost'", "profile = 'local'", "model_provider = ["] {
            std::fs::write(&user_file, unsupported).unwrap();
            assert!(!eligible(None, None));
        }
        std::fs::write(&user_file, &untrusted).unwrap();
        std::fs::write(&project_file, "model_catalog_json = [").unwrap();
        assert!(eligible(None, None));
        assert!(!eligible(Some(folder), None));
    }

    #[test]
    fn the_delegate_auto_compaction_limit_sits_between_project_and_managed_config() {
        let project = crate::golden::project();
        let folder = Path::new(&project);
        let lower = folder.join("config.toml");
        let managed = folder.join("managed.toml");
        std::fs::write(&lower, "model_auto_compact_token_limit = 500000\nmodel_auto_compact_token_limit_scope = \"body_after_prefix\"\n")
            .unwrap();
        let config = |limit| compaction_from_layers([lower.clone()], [managed.clone()], limit).unwrap();
        assert_eq!(config(None).token_limit, Some(500_000));
        assert_eq!(config(Some(400_000)).token_limit, Some(400_000));
        assert_eq!(config(Some(400_000)).scope.as_deref(), Some("body_after_prefix"));
        std::fs::write(managed.clone(), "model_auto_compact_token_limit = 200000\n").unwrap();
        assert_eq!(config(Some(400_000)).token_limit, Some(200_000));
    }

    #[test]
    fn managed_approval_or_unreadable_requirements_keep_spawn_prompted() {
        let root = std::env::temp_dir().join(format!("luna-codex-approval-layers-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let requirements = root.join("requirements.toml");
        assert!(approval_layers_clear([requirements.clone()]));
        for (body, clear) in [
            ("allowed_sandbox_modes = [\"read-only\"]", true),
            ("allowed_approval_policies = [\"on-request\"]", false),
            ("allowed_approvals_reviewers = [\"auto_review\"]", false),
            ("approval_policy = \"never\"", false),
            ("approvals_reviewer = \"auto_review\"", false),
            ("[config_server]\nurl = \"https://example.invalid\"", false),
            ("[broken", false),
        ] {
            std::fs::write(&requirements, body).unwrap();
            assert_eq!(approval_layers_clear([requirements.clone()]), clear, "{body}");
        }
        assert!(cloud_config_is_absent(&root));
        std::fs::write(root.join("cloud-config-bundle-cache.json"), "{}").unwrap();
        assert!(!cloud_config_is_absent(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_clear_sandbox_requirement_overrides_the_configured_result() {
        use super::super::environment::Sandbox;

        for (body, expected) in [
            ("", None),
            ("allowed_sandbox_modes = [\"read-only\", \"workspace-write\"]", Some(Sandbox::Sandboxed)),
            ("allowed_permission_profiles = [\":workspace\"]", Some(Sandbox::Sandboxed)),
            ("allowed_sandbox_modes = [\"read-only\", \"danger-full-access\"]", Some(Sandbox::Unknown)),
            ("allowed_permission_profiles = [\"custom\"]", Some(Sandbox::Unknown)),
            ("allowed_sandbox_modes = []", Some(Sandbox::Unknown)),
            ("allowed_sandbox_modes = [\"read-only\"]\nother = true", Some(Sandbox::Unknown)),
        ] {
            assert_eq!(sandbox_requirement_in(&body.parse().unwrap()), expected, "{body}");
        }
    }

    /// A repository's root as Codex 0.169.0 knows one: a `.git` folder with
    /// a `HEAD` in it.
    fn repo_at(dir: &Path) {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    }

    /// The machine's managed layer as `file` for this test's thread, or as it
    /// is (`MANAGED_FOR_TEST`).
    fn managed_at(file: Option<PathBuf>) {
        MANAGED_FOR_TEST.with(|m| *m.borrow_mut() = file);
    }

    /// An account's `config.toml` past the cap does not read, and on Unix
    /// neither does a FIFO in its place, at once rather than waited on: the
    /// settings sync, a trust mark and a start that read it go no further.
    #[test]
    fn a_config_too_large_or_no_file_does_not_read_and_holds_nothing_up() {
        let root = std::env::temp_dir().join(format!("luna-codex-config-bounded-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(read(&root.join("missing.toml")).unwrap().to_string(), "", "none is an empty document");
        let big = root.join("big.toml");
        std::fs::write(&big, format!("model = \"x\"\n# {}\n", " ".repeat(crate::boundary::SETTINGS_MAX as usize))).unwrap();
        assert!(read(&big).unwrap_err().contains("over"));
        #[cfg(unix)]
        {
            let fifo = root.join("config.toml");
            crate::claude::defaults::tests::mkfifo(&fifo);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(read(&fifo).err());
            });
            let err = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("answered without waiting on a FIFO");
            assert!(err.is_some_and(|e| e.contains("not a plain file")));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The system layer is in the folder the shell knows as ProgramData, a
    /// folder that is there, whatever the inherited variable says.
    #[cfg(windows)]
    #[test]
    fn the_system_layer_is_in_the_program_data_known_folder() {
        let data = program_data();
        assert!(data.is_absolute() && data.is_dir(), "{}", data.display());
        assert_eq!(system_layer(), data.join("OpenAI").join("Codex").join("config.toml"));
    }

    /// A parse error says which file and where, never what is in it: the
    /// file may be a link to one that is no config.
    #[test]
    fn a_parse_error_names_the_place_and_none_of_the_text() {
        let root = std::env::temp_dir().join(format!("luna-codex-parse-error-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("config.toml");
        std::fs::write(&file, "model = \"m\"\nsecret-token = ghp_s3cr3t value\n").unwrap();
        let e = read(&file).unwrap_err();
        assert_eq!(e, format!("{} does not parse as TOML (line 2, column 16)", file.display()));
        assert!(!e.contains("ghp_") && !e.contains("secret-token"), "{e}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_windows_sandbox_of_the_accounts_is_the_users_choice_and_a_projects_is_not() {
        let root = std::env::temp_dir().join(format!("luna-codex-winsandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (account, project) = (root.join("acc"), root.join("proj"));
        std::fs::create_dir_all(&account).unwrap();
        std::fs::create_dir_all(project.join(".codex")).unwrap();
        let a = account.to_string_lossy().into_owned();
        assert!(!windows_sandbox_set(&a), "no config at all");
        std::fs::write(account.join("config.toml"), "model = \"x\"\n[windows]\nother = 1\n").unwrap();
        assert!(!windows_sandbox_set(&a), "a [windows] table without a sandbox");
        std::fs::write(account.join("config.toml"), "[windows]\nsandbox = \"elevated\"\n").unwrap();
        assert!(windows_sandbox_set(&a), "the account's");
        std::fs::write(account.join("config.toml"), "model = [broken\n").unwrap();
        assert!(!windows_sandbox_set(&a), "a config that will not parse says nothing");
        std::fs::write(project.join(".codex").join("config.toml"), "windows.sandbox = \"elevated\"\n").unwrap();
        assert!(!windows_sandbox_set(&a), "the project's is the repository's say, not the user's");
        std::fs::write(account.join("config.toml"), "windows.sandbox = \"elevated\"\n").unwrap();
        assert!(windows_sandbox_set(&a), "the account's, dotted");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_stack_s_developer_instructions_are_the_highest_layer_s_and_a_trusted_project_s() {
        let root = std::env::temp_dir().join(format!("luna-codex-devinstr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (account, repo) = (root.join("acc"), root.join("repo"));
        let sub = repo.join("app");
        for d in [&account, &repo.join(".codex"), &sub.join(".codex")] {
            std::fs::create_dir_all(d).unwrap();
        }
        repo_at(&repo);
        let (a, s) = (account.to_string_lossy().into_owned(), sub.to_string_lossy().into_owned());
        let key = super::super::trust::override_key(&s);
        let value = |trusted: bool| developer_instructions_in(&a, &s, trusted.then_some(key.as_str()));
        assert_eq!(value(true), StackInstructions::default(), "nothing set anywhere");
        std::fs::write(account.join("config.toml"), "developer_instructions = \"The account's.\"\n").unwrap();
        assert_eq!(value(true).value.as_deref(), Some("The account's."));
        std::fs::write(repo.join(".codex").join("config.toml"), "developer_instructions = \"The repository's.\"\n").unwrap();
        assert_eq!(value(true).value.as_deref(), Some("The repository's."));
        std::fs::write(sub.join(".codex").join("config.toml"), "developer_instructions = '''The folder's.'''\n").unwrap();
        assert_eq!(value(true).value.as_deref(), Some("The folder's."), "the deepest layer last");
        assert_eq!(value(false).value.as_deref(), Some("The account's."), "an untrusted project's layers are not read");
        // A legacy profile is no layer of 0.167.2's (it refuses to start on
        // the selector), and a `--profile` file sits below the `-c`: the
        // account's own value stands, and Luna's goes over both.
        std::fs::write(
            account.join("config.toml"),
            "profile = \"work\"\ndeveloper_instructions = \"The account's.\"\n[profiles.work]\ndeveloper_instructions = \"Work's.\"\n",
        )
        .unwrap();
        std::fs::write(account.join("work.config.toml"), "developer_instructions = \"Work's.\"\n").unwrap();
        assert_eq!(value(false), StackInstructions { value: Some("The account's.".into()), unsure: Vec::new() });
        // One that will not parse, and a managed layer over the `-c`: said, not refused.
        std::fs::write(sub.join(".codex").join("config.toml"), "developer_instructions = [broken\n").unwrap();
        // Where, and nothing of what is there.
        let at_place = |said: &str, file: PathBuf, then: &str| {
            let place = format!("{} does not parse as TOML (line 1, column ", file.display());
            said.starts_with(&place) && said.ends_with(then) && !said.contains("[broken")
        };
        let v = value(true);
        let project = sub.join(".codex").join("config.toml");
        assert!(v.unsure.len() == 1 && at_place(&v.unsure[0], project, "): its developer_instructions not read"), "{:?}", v.unsure);
        let managed_file = account.join("etc-managed_config.toml");
        managed_at(Some(managed_file.clone()));
        std::fs::write(&managed_file, "developer_instructions = [broken\n").unwrap();
        let managed = |u: &String| at_place(u, managed_file.clone(), "): it may set developer_instructions over Luna's");
        assert!(value(false).unsure.iter().any(managed), "{:?}", value(false).unsure);
        std::fs::write(&managed_file, "developer_instructions = \"IT's.\"\n").unwrap();
        assert!(value(false).unsure.iter().any(|u| u.contains("above the command line's")));
        managed_at(None);
        std::fs::write(account.join("managed_config.toml"), "developer_instructions = \"IT's.\"\n").unwrap();
        assert!(value(false).unsure.is_empty(), "CODEX_HOME's managed_config.toml is no layer");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A folder saved as untrusted keeps its own layer, and those below it,
    /// out of what Luna's `-c developer_instructions` carries, though the
    /// repository above it is trusted; a linked worktree goes by its main
    /// repository's trust, as Codex resolves it.
    #[test]
    fn instructions_skip_layers_at_or_below_an_untrusted_folder_and_follow_the_main_repository() {
        let root = std::env::temp_dir().join(format!("luna-codex-devinstr-untrusted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (account, repo) = (root.join("account"), root.join("repo"));
        let (mid, deep) = (repo.join("mid"), repo.join("mid").join("deep"));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        for (dir, text) in [(&repo, "The repository's."), (&mid, "The middle's."), (&deep, "The deep one's.")] {
            std::fs::create_dir_all(dir.join(".codex")).unwrap();
            std::fs::write(dir.join(".codex").join("config.toml"), format!("developer_instructions = \"{text}\"\n")).unwrap();
        }
        std::fs::create_dir_all(&account).unwrap();
        let key = |p: &Path| toml_edit::Value::from(p.to_string_lossy().into_owned()).to_string();
        std::fs::write(
            account.join("config.toml"),
            format!("[projects.{}]\ntrust_level = \"trusted\"\n[projects.{}]\ntrust_level = \"untrusted\"\n", key(&repo), key(&mid)),
        )
        .unwrap();
        let a = account.to_string_lossy().into_owned();
        let value = |folder: &Path| developer_instructions_in(&a, &folder.to_string_lossy(), None).value;
        assert_eq!(value(&deep).as_deref(), Some("The repository's."), "the middle and below it left out");
        assert_eq!(value(&repo).as_deref(), Some("The repository's."));

        // A linked worktree of the trusted repository: trusted by it.
        let wt = root.join("wt");
        let gitdir = repo.join(".git").join("worktrees").join("wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(wt.join(".codex")).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", gitdir.to_string_lossy())).unwrap();
        std::fs::write(gitdir.join("gitdir"), format!("{}\n", wt.join(".git").display())).unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::write(wt.join(".codex").join("config.toml"), "developer_instructions = \"The worktree's.\"\n").unwrap();
        assert_eq!(value(&wt).as_deref(), Some("The worktree's."));
        let _ = std::fs::remove_dir_all(&root);
    }
}
