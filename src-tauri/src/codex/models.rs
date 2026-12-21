//! The models Codex offers an account, with the reasoning levels each takes —
//! what `/model` inside Codex shows, so the new-chat dialog can offer the same
//! buttons instead of a box to type a slug into.
//!
//! The list comes in Codex's own order, by `priority`: the first model is the
//! one Codex runs when nothing names another.
//!
//! The list is always Codex's own and always one account's: what an account
//! may run depends on its plan, so another account's list is never borrowed
//! (a model one lists and the other does not would be offered, or refused,
//! wrongly). From wherever it can be had soonest:
//! 1. `<CODEX_HOME>/models_cache.json`, which the CLI keeps up to date
//!    whenever it runs on the account;
//! 2. `codex debug models` on the account, which fetches the catalog and
//!    refreshes the cache file as it does;
//! 3. `codex debug models --bundled`, the catalog built into the binary,
//!    for when there is no network.
//!
//! A helper's requested model uses the account's own list (`models_known`),
//! then the bundled list (`bundled_models`). If neither is available, the
//! CLI is left to refuse what it does not take.

use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::boundary::{AccountPath, OrEmpty};
use crate::provider::Provider;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CodexModel {
    pub slug: String,
    pub display_name: String,
    pub default_effort: Option<String>,
    pub efforts: Vec<String>,
    /// What Codex says each level is for, by level.
    pub effort_hints: BTreeMap<String, String>,
}

/// The catalog JSON as both the cache file and `debug models` write it.
fn parse(text: &str) -> Vec<CodexModel> {
    // `debug models` may print a warning ahead of the JSON.
    let Some(start) = text.find('{') else { return vec![] };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text[start..]) else { return vec![] };
    let Some(models) = v["models"].as_array() else { return vec![] };
    let mut listed: Vec<_> = models
        .iter()
        .filter(|m| m["visibility"].as_str().unwrap_or("list") == "list")
        .filter_map(|m| {
            let slug = m["slug"].as_str()?.to_string();
            let levels = m["supported_reasoning_levels"].as_array();
            let model = CodexModel {
                display_name: m["display_name"].as_str().unwrap_or(&slug).to_string(),
                default_effort: m["default_reasoning_level"].as_str().map(str::to_owned),
                efforts: levels.map(|a| a.iter().filter_map(|l| l["effort"].as_str().map(str::to_owned)).collect()).unwrap_or_default(),
                effort_hints: levels
                    .map(|a| {
                        a.iter().filter_map(|l| Some((l["effort"].as_str()?.to_owned(), l["description"].as_str()?.to_owned()))).collect()
                    })
                    .unwrap_or_default(),
                slug,
            };
            Some((m["priority"].as_i64().unwrap_or(i64::MAX), model))
        })
        .collect();
    // Stable, so models of equal priority keep the catalog's order.
    listed.sort_by_key(|(priority, _)| *priority);
    listed.into_iter().map(|(_, m)| m).collect()
}

/// What an account's catalog says of a model's window (codex/compact.rs).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CatalogWindow {
    pub context_window: Option<u64>,
    pub max_context_window: Option<u64>,
    pub auto_compact_token_limit: Option<u64>,
    /// The share of the window a turn may fill (`effective_context_window_percent`).
    pub effective_percent: Option<u64>,
}

pub(crate) fn read_catalog_file(path: &Path) -> Option<Vec<u8>> {
    crate::boundary::read_settings_file(path, crate::boundary::SETTINGS_MAX).ok()?
}

/// The catalog's window metadata, kept independently of which model starts.
pub(crate) fn catalog_windows(bytes: &[u8]) -> Option<HashMap<String, CatalogWindow>> {
    let v: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let mut windows = HashMap::new();
    for model in v["models"].as_array()? {
        let slug = model["slug"].as_str()?;
        let n = |key: &str| model[key].as_u64().filter(|n| *n > 0);
        windows.entry(slug.to_owned()).or_insert_with(|| CatalogWindow {
            context_window: n("context_window"),
            max_context_window: n("max_context_window"),
            auto_compact_token_limit: n("auto_compact_token_limit"),
            effective_percent: n("effective_context_window_percent").filter(|p| *p <= 100),
        });
    }
    Some(windows)
}

pub fn read_models(account_path: &str) -> Vec<CodexModel> {
    read_catalog_file(&Path::new(account_path).join("models_cache.json"))
        .and_then(|bytes| std::str::from_utf8(&bytes).ok().map(parse))
        .unwrap_or_default()
}

/// `codex debug models`, bounded: a hung network must not hold the dialog.
fn from_cli(exe: &Path, prefix: &[&str], account_path: &str, bundled: bool) -> Vec<CodexModel> {
    let mut cmd = Command::new(exe);
    if crate::core_volume::root().is_some() {
        cmd.env_remove(crate::core_volume::DRIVER_VOLUME);
    }
    cmd.args(prefix).args(["debug", "models"]);
    if bundled {
        cmd.arg("--bundled");
    }
    cmd.env("CODEX_HOME", account_path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    read_cli_output(cmd, bundled)
}

fn read_cli_output(mut cmd: Command, bundled: bool) -> Vec<CodexModel> {
    let Ok(mut child) = cmd.spawn() else { return vec![] };
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        if let Some(mut s) = stdout {
            let _ = std::io::Read::read_to_string(&mut s, &mut out);
        }
        out
    });
    let operation = if bundled { "codex debug models --bundled" } else { "codex debug models" };
    let deadline = Instant::now() + Duration::from_secs(if bundled { 10 } else { 20 });
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => {
                crate::log::warn("codex-models", &format!("`{operation}` failed: {status}"));
                return vec![];
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                crate::log::warn("codex-models", &format!("`{operation}` timed out"));
                return vec![];
            }
        }
    }
    parse(&reader.join().unwrap_or_default())
}

/// What the CLI said per account, for half an hour: asking it costs a process
/// and, without `--bundled`, a request.
fn asked() -> &'static Mutex<HashMap<String, (Instant, Vec<CodexModel>)>> {
    static A: OnceLock<Mutex<HashMap<String, (Instant, Vec<CodexModel>)>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The account's list as far as it can be had without running the CLI: its
/// cache file, or what the CLI said of it lately. Empty where neither is
/// there: never another account's.
pub fn models_known(account_path: &str) -> Vec<CodexModel> {
    let own = read_models(account_path);
    if !own.is_empty() {
        return own;
    }
    if let Some((at, m)) = asked().lock().ok().and_then(|a| a.get(account_path).cloned()) {
        if at.elapsed() < Duration::from_secs(30 * 60) && !m.is_empty() {
            return m;
        }
    }
    Vec::new()
}

/// One CLI ask at a time: the new-chat dialog wants the list for its model
/// buttons and for its defaults at the same moment, and two `codex debug
/// models` would fetch the same catalog twice. The one that waited finds
/// the answer the first left behind.
fn asking() -> &'static Mutex<()> {
    static A: OnceLock<Mutex<()>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(()))
}

pub fn models_for(account_path: &str) -> Vec<CodexModel> {
    let mut found = models_known(account_path);
    if !found.is_empty() {
        return found;
    }
    let _one = asking().lock().unwrap_or_else(|e| e.into_inner());
    found = models_known(account_path);
    if !found.is_empty() {
        return found;
    }
    if crate::elevation::guard().is_err() || !crate::token_use::allowed("asking Codex for its models", account_path) {
        return found;
    }
    // Keep the version directory held while the CLI runs.
    let Ok((exe, _on_version, prefix)) = crate::cli::for_account(Provider::Codex, account_path, None) else { return found };
    found = from_cli(&exe, prefix, account_path, false);
    if !found.is_empty() {
        if let Ok(mut a) = asked().lock() {
            a.insert(account_path.to_string(), (Instant::now(), found.clone()));
        }
        return found;
    }
    drop(_one);
    bundled_for_cli(&exe, prefix, account_path)
}

#[derive(Eq, Hash, PartialEq)]
struct BundledKey {
    exe: PathBuf,
    prefix: &'static [&'static str],
}

type BundledResults = HashMap<BundledKey, (Instant, Vec<CodexModel>)>;

#[derive(Default)]
struct BundledCache {
    asking: Mutex<()>,
    results: Mutex<BundledResults>,
}

fn bundled_cache() -> &'static BundledCache {
    static B: OnceLock<BundledCache> = OnceLock::new();
    B.get_or_init(BundledCache::default)
}

/// The built-in catalog belongs to the CLI version, so it can be reused
/// across accounts. A failed read can be retried after a short cooldown.
pub fn bundled_models(account_path: &str) -> Vec<CodexModel> {
    if crate::elevation::guard().is_err() {
        return Vec::new();
    }
    let Ok((exe, _on_version, prefix)) = crate::cli::for_account(Provider::Codex, account_path, None) else { return Vec::new() };
    bundled_for_cli(&exe, prefix, account_path)
}

fn bundled_for_cli(exe: &Path, prefix: &'static [&'static str], account_path: &str) -> Vec<CodexModel> {
    if !crate::token_use::allowed("asking Codex for its bundled models", account_path) {
        return Vec::new();
    }
    let key = BundledKey { exe: exe.to_owned(), prefix };
    bundled_cache().models(key, || from_cli(exe, prefix, account_path, true))
}

impl BundledCache {
    fn models(&self, key: BundledKey, probe: impl FnOnce() -> Vec<CodexModel>) -> Vec<CodexModel> {
        // Serialize only bundled probes here. A spawn need not wait for a dialog's
        // network probe, and readers of the cached efforts can proceed meanwhile.
        let _one = self.asking.lock().unwrap_or_else(|e| e.into_inner());
        const RETRY_AFTER: Duration = Duration::from_secs(30);
        if let Some((_, models)) = self
            .results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|(at, models)| !models.is_empty() || at.elapsed() < RETRY_AFTER)
        {
            return models.clone();
        }
        let models = probe();
        self.results.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (Instant::now(), models.clone()));
        models
    }
}

/// The reasoning levels Codex is known to take, where no account's own list
/// says: those of its built-in catalog, if it was read this run. None where it
/// was not, and an effort is then passed through for Codex to judge.
pub fn known_efforts() -> Option<Vec<String>> {
    #[cfg(test)]
    if let Some(efforts) = TEST_EFFORTS.with(|efforts| efforts.borrow().clone()) {
        return Some(efforts);
    }
    let cached = bundled_cache().results.lock().ok()?;
    let (_, models) = cached.values().filter(|(_, models)| !models.is_empty()).max_by_key(|(at, _)| *at)?;
    let mut efforts: Vec<_> = models.iter().flat_map(|m| m.efforts.iter().cloned()).collect();
    efforts.sort();
    efforts.dedup();
    Some(efforts)
}

#[cfg(test)]
thread_local! {
    static TEST_EFFORTS: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub fn set_known_efforts_for_test(efforts: Option<&[&str]>) {
    TEST_EFFORTS.with(|slot| *slot.borrow_mut() = efforts.map(|e| e.iter().map(|s| s.to_string()).collect()));
}

/// Async and off to a blocking thread: the CLI fallbacks take seconds.
///
/// A miss in the catalog runs the CLI with `CODEX_HOME` set to the account,
/// which reads its config and auth and may write its cache there: the page's
/// path is held to an account folder of Luna's (boundary.rs). An empty one,
/// no account chosen yet, lists nothing and runs nothing.
pub async fn codex_models(account_path: OrEmpty<AccountPath>) -> Vec<CodexModel> {
    let account_path = account_path.into_string();
    if account_path.is_empty() {
        return vec![];
    }
    crate::runtime::spawn_blocking(move || models_for(&account_path)).await.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "subprocess fixture for the bundled catalog probe"]
    fn bundled_probe_child() {
        let Ok(exit) = std::env::var("LUNA_BUNDLED_PROBE_TEST_EXIT") else { return };
        println!(r#"{{"models":[{{"slug":"test-bundled","visibility":"list"}}]}}"#);
        std::io::Write::flush(&mut std::io::stdout()).unwrap();
        std::process::exit(exit.parse().unwrap());
    }

    #[test]
    fn bundled_probe_caches_by_binary_and_prefix_and_cools_down_after_failure() {
        let cache = BundledCache::default();
        let key = |exe, prefix| BundledKey { exe: PathBuf::from(exe), prefix };
        let probe = |exit: &str| {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.args(["--ignored", "--exact", "codex::models::tests::bundled_probe_child", "--nocapture"])
                .env("LUNA_BUNDLED_PROBE_TEST_EXIT", exit)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            read_cli_output(cmd, true)
        };
        assert!(cache.models(key("codex-a", &[]), || probe("1")).is_empty());
        assert!(cache.models(key("codex-a", &[]), || panic!("failure should be cached")).is_empty());
        assert_eq!(cache.models(key("codex-b", &[]), || probe("0"))[0].slug, "test-bundled");
        assert_eq!(cache.models(key("codex-a", &["test"]), || probe("0"))[0].slug, "test-bundled");
        assert_eq!(cache.models(key("codex-b", &[]), || panic!("success should be cached"))[0].slug, "test-bundled");
    }

    #[test]
    fn lists_visible_models_with_their_levels() {
        let root = std::env::temp_dir().join(format!("luna-codex-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("models_cache.json"),
            r#"{"models":[
              {"slug":"gpt-6-sol","display_name":"GPT-6-Sol","priority":4,"visibility":"list"},
              {"slug":"gpt-6-astra","display_name":"GPT-6-Astra","default_reasoning_level":"medium","priority":2,
               "supported_reasoning_levels":[{"effort":"low","description":"Fast"},{"effort":"high"},{"effort":"ultra"}],"visibility":"list"},
              {"slug":"gpt-reserve","display_name":"GPT-Reserve","supported_reasoning_levels":[],"visibility":"hide","priority":1}
            ]}"#,
        )
        .unwrap();
        let m = read_models(&root.to_string_lossy());
        assert_eq!(m.len(), 2, "hidden models stay out");
        assert_eq!(m[0].slug, "gpt-6-astra", "lowest priority first");
        assert_eq!(m[1].slug, "gpt-6-sol");
        assert_eq!(m[0].display_name, "GPT-6-Astra");
        assert_eq!(m[0].default_effort.as_deref(), Some("medium"));
        assert_eq!(m[0].efforts, vec!["low", "high", "ultra"]);
        assert_eq!(m[0].effort_hints.get("low").map(String::as_str), Some("Fast"));
        assert!(!m[0].effort_hints.contains_key("high"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_account_s_catalog_is_its_own_and_never_another_account_s() {
        let base = std::env::temp_dir().join(format!("luna-codex-models-per-account-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (ran, fresh) = (base.join("ran"), base.join("fresh"));
        for dir in [&ran, &fresh] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(
            ran.join("models_cache.json"),
            r#"{"models":[{"slug":"gpt-6-sol","display_name":"Sol","supported_reasoning_levels":[{"effort":"low"}],"visibility":"list"}]}"#,
        )
        .unwrap();
        let (ran, fresh) = (ran.to_string_lossy().into_owned(), fresh.to_string_lossy().into_owned());
        assert_eq!(models_known(&ran).iter().map(|m| m.slug.as_str()).collect::<Vec<_>>(), ["gpt-6-sol"]);
        // Never run, whichever accounts have: nothing known, so nothing to refuse a model by.
        assert!(models_known(&fresh).is_empty());
        // What the CLI said of it lately, once it has said.
        asked()
            .lock()
            .unwrap()
            .insert(fresh.clone(), (Instant::now(), parse(&std::fs::read_to_string(Path::new(&ran).join("models_cache.json")).unwrap())));
        assert_eq!(models_known(&fresh).len(), 1);
        asked().lock().unwrap().remove(&fresh);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn debug_models_output_parses_past_a_leading_warning() {
        let out = "WARNING: proceeding, even though we could not create PATH aliases\n\
                   {\"models\":[{\"slug\":\"gpt-6-sol\",\"display_name\":\"GPT-6-Sol\",\
                   \"supported_reasoning_levels\":[{\"effort\":\"minimal\"},{\"effort\":\"max\"}],\"visibility\":\"list\"}]}";
        let m = parse(out);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].slug, "gpt-6-sol");
        assert_eq!(m[0].efforts, vec!["minimal", "max"]);
    }
}
