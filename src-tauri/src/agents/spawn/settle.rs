//! Spawns that never completed: what their caller is told, and those started
//! afresh under a later core.

use crate::agents::delivery::Reader;
use crate::agents::notifier::CALLER_RETURN_MS;
use crate::agents::registry::{is_dev, label, reg, Registry};
use crate::agents::said::note_file;
use crate::agents::spawn::{spawn_with, through_operator, SpawnTaken};
use std::collections::HashMap;

/// How a spawn is named to its caller, who may have several: as it was named,
/// else by its prompt.
fn spawn_called(s: &SpawnTaken) -> String {
    let name = s.params.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned);
    match name.or_else(|| crate::pty::title_from_prompt(&s.params.prompt)) {
        Some(name) => format!("\"{name}\""),
        None => format!("number {}", s.request),
    }
}

/// Where a spawn's prompt is kept for its caller, as a sentence: the notice and
/// the log both say it.
fn prompt_kept(s: &SpawnTaken) -> String {
    match note_file(Reader(&s.caller), &format!("spawn-{}", s.request), &s.params.prompt) {
        Some(path) => format!("Its prompt is in {}", path.display()),
        None => "Its prompt was not kept".to_string(),
    }
}

/// The notice of a spawn nothing came of, `prompt` being `prompt_kept`. It says
/// why the call itself failed: the caller's CLI went with the same core, and all
/// it has of that call is an error. For its caller alone, never the log: it may
/// name the spawn by its prompt (`spawn_called`).
fn never_completed(s: &SpawnTaken, why: Option<&str>, prompt: &str) -> String {
    let why = why.map_or(String::new(), |w| format!(" (started afresh, it failed too: {w})"));
    format!(
        "Your luna_session_spawn {} never completed: Luna's core restarted while it was being made, which is also why that call ended in an error or with no answer. No helper came of it{why}. {prompt}; spawn it again if it still matters.",
        spawn_called(s),
    )
}

/// A spawn's folder as it was kept, held to what an agent may name
/// (boundary.rs `agent_folder`, as `luna_session_spawn` holds it at the MCP
/// edge), unless it is the caller's own, which a spawn naming none takes: one
/// kept by an older Luna that took a share, or any path, is refused here with
/// why, before anything there is looked at.
fn named_folder_holds(caller: &str, folder: Option<&str>) -> Result<(), String> {
    let Some(dir) = folder.filter(|d| !d.trim().is_empty()) else { return Ok(()) };
    let own = reg().lock().unwrap_or_else(|e| e.into_inner()).known.get(caller).map(|k| k.folder.clone());
    if own.is_some_and(|own| crate::pty::same_dir(&own, dir)) {
        return Ok(());
    }
    crate::boundary::agent_folder(dir).map(drop).map_err(|e| format!("folder: {e}"))
}

/// Asks for it again as it was asked (`resumeOnRestart`), as `spawn` would have it
/// had it not settled anything yet, and leaves what its caller is to hear. Blocks
/// as a spawn does.
fn spawn_afresh(s: SpawnTaken) {
    let mut params = s.params.clone();
    params.auto_delete = s.auto_delete;
    params.resume_on_restart = Some(true);
    params.connectors = Some(s.connectors);
    if let Some(worktree) = &s.in_worktree {
        params.folder = Some(worktree.clone());
    }
    // The operator's yes to it went with the core: they are asked again.
    let made = named_folder_holds(&s.caller, params.folder.as_deref()).and_then(|()| {
        through_operator(&s.caller, &params, &|| false, |granted| spawn_with(&s.caller, params.clone(), Some(s.request), granted))
    });
    let told = match &made {
        Ok(made) => {
            crate::log::warn(
                "agents",
                &format!("{}'s spawn {} started afresh as {} after a core cut it off", label(&s.caller), s.request, label(&made.id)),
            );
            format!(
                "Your luna_session_spawn {} was cut off when Luna's core restarted, which is also why that call ended in an error or with no answer. As it asked with resumeOnRestart, Luna started it afresh as {}: do not spawn it again, and its answer comes as a notice.",
                spawn_called(&s),
                made.id,
            )
        }
        Err(why) => {
            let prompt = prompt_kept(&s);
            crate::log::warn(
                "agents",
                &format!("{}'s spawn {} could not start afresh after a core cut it off: {why}. {prompt}", label(&s.caller), s.request),
            );
            never_completed(&s, Some(why), &prompt)
        }
    };
    let helper = made.ok().map(|made| made.id);
    let owed_placed = helper.is_some();
    let told = SpawnTaken { news: Some(told), helper, owed_placed, settled: true, ..s };
    reg().lock().unwrap_or_else(|e| e.into_inner()).spawns.insert(told.request, told);
    crate::background::save();
}

/// What the spawns the last core left have come to. Its helpers are known by now
/// (`background::restore` comes first): a helper known is one that came of it, and
/// answers as any other (`take_up_spawns`); for the rest the caller is told, or with
/// `resumeOnRestart` it is started afresh and then told. What it came to is decided
/// under the lock that gives it up (`SpawnTaken::settled`): past that a helper still
/// being made for it is refused (`spawn_is`).
pub(in crate::agents) fn settle_spawns() {
    let due: Vec<(SpawnTaken, bool)> = {
        let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
        let Registry { spawns, known, .. } = &mut *r;
        let mut due = Vec::new();
        for s in spawns.values_mut().filter(|s| s.left_by_core && !s.settled) {
            #[cfg(test)]
            if !crate::agents::sweep_includes(&s.caller) {
                continue;
            }
            let made = s.helper.as_ref().is_some_and(|h| known.contains_key(h));
            s.settled = true;
            due.push((s.clone(), made));
        }
        for (s, made) in &due {
            if *made {
                spawns.remove(&s.request);
            }
        }
        due
    };
    for (s, made) in due {
        if made {
            crate::log::info(
                "agents",
                &format!("{}'s spawn {} had come to {} when a core went", label(&s.caller), s.request, s.helper.as_deref().unwrap_or("")),
            );
            crate::background::save();
        } else if s.resume_on_restart {
            let _ = std::thread::Builder::new().name("luna-spawn-again".into()).spawn(move || spawn_afresh(s));
        } else {
            let prompt = prompt_kept(&s);
            let news = never_completed(&s, None, &prompt);
            crate::log::warn(
                "agents",
                &format!("{}'s spawn {} went with a core, and no helper came of it. {prompt}", label(&s.caller), s.request),
            );
            if let Some(left) = reg().lock().unwrap_or_else(|e| e.into_inner()).spawns.get_mut(&s.request) {
                left.news = Some(news);
            }
        }
    }
}

/// What each caller is to hear of its spawns (`settle_spawns`), by caller: the
/// request and the line, once it is there to hear it. One that has not come back
/// in the time a caller gets (CALLER_RETURN_MS), or the dev caller with no terminal
/// to be told in, goes to the log: the spawn's number and what came of it, not the
/// line, which may name it by its prompt (`spawn_called`). The file its prompt is in
/// was logged as it was settled.
pub(in crate::agents) fn spawn_news(up_ms: u64) -> HashMap<String, Vec<(u64, String)>> {
    let mut news: HashMap<String, Vec<(u64, String)>> = HashMap::new();
    let mut r = reg().lock().unwrap_or_else(|e| e.into_inner());
    let Registry { spawns, known, .. } = &mut *r;
    let mut gave_up = Vec::new();
    let mut told: Vec<&SpawnTaken> = spawns.values().filter(|s| s.news.is_some()).collect();
    told.sort_by_key(|s| s.request);
    for s in told {
        #[cfg(test)]
        if !crate::agents::sweep_includes(&s.caller) {
            continue;
        }
        let line = s.news.clone().unwrap_or_default();
        match known.get(&s.caller) {
            Some(k) if !k.waiting && !is_dev(&s.caller) => news.entry(s.caller.clone()).or_default().push((s.request, line)),
            Some(k) if k.waiting && up_ms < CALLER_RETURN_MS => {}
            _ => gave_up.push((s.request, s.caller.clone(), s.helper.clone())),
        }
    }
    for (request, caller, helper) in gave_up {
        spawns.remove(&request);
        let came = helper.map_or_else(|| "no helper came of it".to_string(), |id| format!("it was started afresh as {id}"));
        crate::log::warn("agents", &format!("{caller} is not there to be told of its spawn {request}: {came}"));
    }
    news
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::notifier::CALLER_RETURN_MS;
    use crate::agents::persist::take_up_spawns;
    use crate::agents::registry::{reg, register};
    use crate::agents::spawn::SpawnTaken;
    use crate::agents::teardown::forget;
    use crate::agents::test_support::{spawn_taken, sweep_only, take_up};
    use crate::provider::Provider;

    #[test]
    fn what_a_spawn_came_to_decides_what_its_caller_is_told() {
        let caller = "spawn-settle-caller";
        let _sweep = sweep_only(&[caller]);
        // One that had come to a helper the last core saved: nothing to say of the
        // spawn, and that helper owes its caller as if the call had got there.
        register(caller, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, serde_json::json!({}));
        let background = serde_json::json!({ "background": true });
        register("ws-made", Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", Some(caller), false, background);
        crate::background::take_up_for_test("ws-made", "C:\\p", 1, &[], None);
        // Asked for again by a request above any the file holds.
        let lost = spawn_taken(9_000_001, caller, None, false);
        take_up(Vec::new(), Vec::new(), vec![spawn_taken(9_000_000, caller, Some("ws-made"), true), lost]);
        assert!(reg().lock().unwrap().next_request > 9_000_001);
        take_up_spawns();
        {
            let r = reg().lock().unwrap();
            let o = r.owed[&(caller.to_string(), "ws-made".to_string())];
            assert!(!o.cut_short && o.baseline == 0 && o.cursor == 0, "its turn ended: that is the answer");
        }
        settle_spawns();
        {
            let r = reg().lock().unwrap();
            assert!(!r.spawns.contains_key(&9_000_000), "a helper came of it");
            let news = r.spawns[&9_000_001].news.clone().unwrap();
            assert!(news.contains("\"the job\"") && news.contains("never completed") && news.contains("core restarted"), "{news}");
            assert!(news.contains("ended in an error"), "it says what became of the call: {news}");
            let file = news.split("Its prompt is in ").nth(1).and_then(|l| l.split("; spawn it again").next()).unwrap();
            assert_eq!(std::fs::read_to_string(file).unwrap(), "the whole job, word for word");
            let _ = std::fs::remove_file(file);
        }
        // Told only once it is back, and what was told goes.
        let news = spawn_news(1000);
        assert_eq!(news[caller].len(), 1);
        reg().lock().unwrap().known.get_mut(caller).unwrap().waiting = true;
        assert!(!spawn_news(1000).contains_key(caller), "not started yet");
        assert!(reg().lock().unwrap().spawns.contains_key(&9_000_001));
        assert!(!spawn_news(CALLER_RETURN_MS).contains_key(caller));
        assert!(!reg().lock().unwrap().spawns.contains_key(&9_000_001), "not back in time: to the log");
        crate::background::remove("ws-made");
        forget("ws-made");
        forget(caller);
    }

    /// A caller names its spawns by their prompts where it gave no name; the log
    /// goes by their numbers, whether nothing came of one, starting it afresh
    /// failed or nobody is there to hear of it.
    #[test]
    fn a_spawns_prompt_stays_out_of_the_log() {
        use crate::agents::test_support::logged;
        let run = crate::secret::random_hex(6);
        let caller: &'static str = Box::leak(format!("spawn-quiet-{run}").into_boxed_str());
        let _sweep = sweep_only(&[caller]);
        register(caller, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, serde_json::json!({}));
        let unnamed = |request: u64, resume: bool| {
            let mut s = spawn_taken(request, caller, None, resume);
            s.params.name = None;
            s.params.prompt = format!("{run}-words of the job");
            s.params.folder = Some("not-absolute".into());
            s
        };
        take_up(Vec::new(), Vec::new(), vec![unnamed(9_000_600, false)]);
        settle_spawns();
        spawn_afresh(SpawnTaken { left_by_core: true, ..unnamed(9_000_601, true) });
        for request in [9_000_600, 9_000_601] {
            let news = reg().lock().unwrap().spawns[&request].news.clone().unwrap();
            assert!(news.contains(&format!("luna_session_spawn \"{run}-words of the job\"")), "its caller has several: {news}");
            let _ = std::fs::remove_file(news.split("Its prompt is in ").nth(1).and_then(|l| l.split("; spawn it again").next()).unwrap());
        }
        reg().lock().unwrap().known.get_mut(caller).unwrap().waiting = true;
        assert!(!spawn_news(CALLER_RETURN_MS).contains_key(caller));
        for said in [
            "spawn 9000600 went with a core",
            "spawn 9000601 could not start afresh",
            "of its spawn 9000600: no helper",
            "of its spawn 9000601: no helper",
        ] {
            assert!(logged(caller).iter().any(|line| line.contains(said)), "{said}: {:?}", logged(caller));
        }
        assert_eq!(logged(&format!("{run}-words")), Vec::<String>::new());
        forget(caller);
    }

    /// While the settings were never read a spawn the last core left is not
    /// settled, so not failed over the closed gate either; once they read it
    /// goes on, once. (Into a folder no agent may name: nothing starts.)
    #[test]
    fn a_spawn_waits_for_settings_never_read_and_goes_on_once() {
        use crate::settings::OwnSettings;
        let caller = "spawn-unread-caller";
        let _sweep = sweep_only(&[caller]);
        let own = OwnSettings::new("spawn-held", Some(OwnSettings::CUT));
        register(caller, Provider::Claude, "C:\\p", "C:\\acc\\anthropic\\one", None, true, serde_json::json!({}));
        let mut again = spawn_taken(9_000_400, caller, None, true);
        again.params.folder = Some("not-absolute".into());
        take_up(Vec::new(), Vec::new(), vec![again, spawn_taken(9_000_401, caller, None, false)]);
        let left = || {
            let r = reg().lock().unwrap();
            [9_000_400, 9_000_401].map(|n| (r.spawns[&n].settled, r.spawns[&n].news.clone()))
        };
        for text in [None, Some(OwnSettings::CUT)] {
            crate::agents::notifier::tick_for_test(caller);
            assert_eq!(left(), [(false, None), (false, None)]);
            match text {
                Some(text) => own.write(text),
                None => own.remove(),
            }
        }
        own.write("{}");
        crate::agents::notifier::tick_for_test(caller);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while left()[0].1.is_none() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let told = left();
        assert!(told[0].1.as_ref().is_some_and(|n| n.contains("started afresh, it failed too: folder")), "{told:?}");
        assert!(told[1].1.as_ref().is_some_and(|n| n.contains("never completed")), "{told:?}");
        crate::agents::notifier::tick_for_test(caller);
        assert_eq!(left(), told, "not again");
        reg().lock().unwrap().spawns.retain(|_, s| s.caller != caller);
        forget(caller);
    }

    #[test]
    fn a_spawn_with_the_flag_is_started_afresh_and_says_so_or_why_not() {
        // No such caller to spawn for: as a spawn would fail, and the caller told.
        let s = SpawnTaken { left_by_core: true, ..spawn_taken(9_000_300, "af-nobody", None, true) };
        spawn_afresh(s);
        let r = reg().lock().unwrap();
        let news = r.spawns[&9_000_300].news.clone().unwrap();
        assert!(news.contains("never completed") && news.contains("started afresh, it failed too"), "{news}");
        drop(r);
        reg().lock().unwrap().spawns.remove(&9_000_300);
    }

    /// A spawn kept with a folder an agent could not name now (one an older
    /// Luna took) is not started afresh: its caller is told why, in the
    /// words of the MCP edge, before anything there is looked at. The
    /// caller's own folder, which a spawn naming none takes, is not held to
    /// it.
    #[test]
    fn a_kept_folder_no_agent_may_name_is_refused_on_the_restart() {
        let own = std::env::temp_dir().join(format!("luna-kf-{}", std::process::id())).to_string_lossy().into_owned();
        register("kf-caller", Provider::Claude, &own, "C:\\acc\\anthropic\\one", None, true, serde_json::json!({}));
        let mut kept = vec![("project".to_string(), "folder: not a usable path")];
        if cfg!(windows) {
            kept.push((r"\\luna-no-such-host\share\p".to_string(), "folder: a network share"));
        }
        let news_of = |request: u64, folder: &str| {
            let mut s = SpawnTaken { left_by_core: true, ..spawn_taken(request, "kf-caller", None, true) };
            s.params.folder = Some(folder.to_string());
            s.params.provider = Some("luna-none".into());
            spawn_afresh(s);
            reg().lock().unwrap().spawns.remove(&request).and_then(|s| s.news).unwrap()
        };
        for (i, (folder, why)) in kept.iter().enumerate() {
            let news = news_of(9_000_500 + i as u64, folder);
            assert!(news.contains("never completed") && news.contains(&format!("it failed too: {why}")), "{folder}: {news}");
        }
        let news = news_of(9_000_510, &own);
        assert!(news.contains("it failed too") && !news.contains("it failed too: folder:"), "its own folder: {news}");
        forget("kf-caller");
    }
}
