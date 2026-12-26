//! The window's power commands, and `luna_power_set` arming a rule for an agent.

use super::*;

pub fn power_state() -> PowerState {
    current()
}

fn host_power(guest: bool) -> Result<(), String> {
    if guest {
        return Err("Power actions are only available on This PC".into());
    }
    Ok(())
}

pub fn set_keep_awake(on: bool) -> Result<PowerState, String> {
    host_power(crate::core_volume::root().is_some())?;
    crate::settings::update(|s| s.keep_awake = on)?;
    Ok(keep_awake_changed(on))
}

/// The new choice, saved, is in force.
pub(crate) fn keep_awake_changed(on: bool) -> PowerState {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    // An armed rule's hold stands: it is not keep-awake's to let go.
    if !on && st.holding && !arm_holds(&st) {
        set_hold(&mut st, false, now_ms());
        st.release_at = None;
    }
    publish(&mut st, &combined(crate::activity::summary()));
    snapshot(&st, &combined(crate::activity::summary()))
}

pub fn arm_power_off(action: String, quiet_s: u64, drain: Option<bool>) -> Result<PowerState, String> {
    host_power(crate::core_volume::root().is_some())?;
    let action = Action::parse(&action).ok_or_else(|| format!("unknown action {action}"))?;
    if let Some(why) = unsupported(action, cfg!(windows)) {
        return Err(why);
    }
    let admission = crate::environments::coordinator::starting()?;
    let quiet_s = quiet_s.clamp(30, 6 * 3600);
    crate::settings::update(|s| {
        s.power_action = action.as_str().to_string();
        s.quiet_window_s = quiet_s;
    })?;
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if st.closing || st.firing {
        return Err("A power action or Quit is already in progress.".into());
    }
    // Left unsaid it stands: a second agent's arm does not lift a drain by the way.
    let drain = drain.unwrap_or_else(|| st.armed.as_ref().is_some_and(|a| a.drain));
    changed(drain);
    crate::environments::monitor::wake_links();
    st.armed = Some(Armed { action, quiet_s, armed_at_ms: now_ms(), armed_at: std::time::Instant::now(), drain });
    drop(admission);
    st.countdown = None;
    st.blocked_why.clear();
    st.blocked_logged_ms = 0;
    let summary = combined(crate::activity::summary());
    let (_, waiting) = active_names(&summary, None);
    let mut line = format!("armed: {} after {quiet_s}s with no session active", action.as_str());
    if drain {
        line.push_str(", draining");
    }
    if dry() {
        line.push_str(" (dry run: this build only logs what it would do)");
    }
    let active = blockers(&summary);
    if !active.is_empty() {
        line.push_str(&format!("; active now: {active}"));
    }
    crate::log::info("power", &line);
    // Held from this moment, not from the next read: Windows' idle timer may
    // be about to run out.
    if arm_holds(&st) {
        st.release_at = None;
        if !st.holding {
            set_hold(&mut st, true, now_ms());
        }
        if st.holding {
            crate::log::info("power", ARM_HOLD_LINE);
        }
    }
    // Said at once, not found out in the morning: the menu closes on Arm,
    // and nothing else would tell that the rule cannot fire as things stand.
    if !waiting.is_empty() {
        notify(&format!("{} waiting for you — Luna will not {} until answered", plural(waiting.len()), verb(action)), &waiting.join(", "));
    }
    publish(&mut st, &summary);
    if drain {
        let (held, left) = settle(st, &ENTERED_ENDED, SETTLE_WAIT);
        st = held;
        if left > 0 {
            crate::log::warn("power", &format!("{left} call(s) let in before the drain still run; the rule waits for them"));
        }
    }
    Ok(snapshot(&st, &combined(crate::activity::summary())))
}

pub fn disarm_power_off() -> PowerState {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    let summary = combined(crate::activity::summary());
    let (was, release) = disarm(&mut st, crate::settings::get().keep_awake, &summary);
    if was || st.firing {
        changed(false);
        crate::environments::monitor::wake_links();
        crate::log::info("power", "disarmed");
    }
    if release.is_some() {
        set_hold(&mut st, false, now_ms());
        if !st.holding {
            crate::log::info("power", "awake hold let go: disarmed");
        }
    }
    publish(&mut st, &summary);
    snapshot(&st, &combined(crate::activity::summary()))
}

/// A rule as `luna_power_set` gives it: as it stands now, which is none if somebody
/// disarmed it while a drain's arming waited.
pub(crate) fn armed_as_told(armed: Option<&Armed>) -> serde_json::Value {
    armed.map_or(serde_json::Value::Null, |a| serde_json::json!({ "action": a.action.as_str(), "quietSec": a.quiet_s, "drain": a.drain }))
}

/// An agent's `luna_power_set`: the rule the power chip arms, so the PC goes down
/// the way Luna takes it down — once no session has been active for the whole
/// quiet window, each CLI asked to quit first — rather than by a `shutdown`
/// that takes the other chats' work with it. "cancel" disarms, as does "off",
/// its name through 0.10. Report current blockers after drain settlement,
/// separating the calling turn from anything running beside it.
pub fn arm_for_agent(caller: &str, action: &str, quiet_s: Option<u64>, drain: Option<bool>) -> Result<serde_json::Value, String> {
    if crate::core_volume::root().is_some() {
        return Err("Only This PC controls power.".into());
    }
    if action == "cancel" || action == "off" {
        disarm_power_off();
        #[cfg(all(luna_test, not(test)))]
        if dry() {
            return Ok(serde_json::json!({ "armed": null, "dryRun": true }));
        }
        return Ok(serde_json::json!({ "armed": null }));
    }
    let Some(a) = Action::parse(action).filter(|a| *a != Action::Log) else {
        return Err(format!("unknown action {action:?}; use shutdown, restart, hibernate, sleep or cancel"));
    };
    let quiet_s = quiet_s.unwrap_or(crate::settings::get().quiet_window_s);
    arm_power_off(a.as_str().to_string(), quiet_s, drain)?;
    // No power lock during the disk and job reads. Recheck the rule too:
    // somebody may have disarmed it while we waited.
    let summary = combined(crate::activity::fresh());
    let (armed, admitted) = {
        let st = state().lock().unwrap_or_else(|e| e.into_inner());
        (armed_as_told(st.armed.as_ref()), st.admitted)
    };
    Ok(report(caller, &summary, armed, admitted))
}

fn report(caller: &str, summary: &Summary, armed: serde_json::Value, admitted: usize) -> serde_json::Value {
    let own_turn = |s: &crate::activity::SessionLife| s.id == caller && s.life.phase == crate::activity::Phase::Running;
    let name = |id: &str| crate::agents::chat_name(id).unwrap_or_else(|| id.to_string());
    let turn =
        summary.sessions.iter().find(|s| own_turn(s)).map(|s| serde_json::json!({"id": s.id, "name": name(&s.id), "phase": s.life.phase}));
    let (busy, waiting) = active_names(summary, Some(caller));
    let mut blockers: Vec<_> = summary
        .sessions
        .iter()
        .filter(|s| s.busy && (!own_turn(s) || s.life.background.any()))
        .map(|s| {
            let reason = if own_turn(s) { s.life.background.line() } else { s.why() };
            let mut processes = s.life.background.names.clone();
            processes.extend(crate::background::running_processes(&s.id));
            serde_json::json!({"target":"This PC","id": s.id, "name": name(&s.id), "phase": s.life.phase, "reason": reason, "processes": processes})
        })
        .collect();
    blockers.extend(summary.remote.iter().map(|h| {
        serde_json::json!({
            "target": h.target, "guestAuthored":true, "quotedData":{
                "name": h.name, "reason":h.reason,"processes":h.processes,"waiting":h.waiting
            }
        })
    }));
    let mut out = serde_json::json!({
        "armed": armed,
        "callerTurn": turn,
        "blockers": blockers,
        "admittedCalls": admitted,
        "pendingNotices": crate::agents::places_pending(&summary.sessions),
        "busy": busy,
        "waitingForAPerson": waiting,
    });
    if dry() {
        out["dryRun"] = serde_json::json!(true);
    }
    out
}

/// Let go of the awake request on the way out.
pub fn clear() {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if st.holding {
        os::hold(false);
        st.holding = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_native_core_may_set_keep_awake_or_arm_an_action() {
        assert!(host_power(true).is_err());
        assert!(host_power(false).is_ok());
    }

    #[test]
    fn arming_reports_the_callers_shell_separately_from_its_turn() {
        use crate::activity::{Background, Life, Phase, SessionLife};
        let running = Life { phase: Phase::Running, ..Default::default() };
        let mut summary = Summary::of(vec![SessionLife::of("me", running.clone())], at(0));
        let answer = |board: &Summary| report("me", board, serde_json::Value::Null, 2);
        let turn = answer(&summary);
        assert_eq!(turn["callerTurn"]["id"], "me");
        assert_eq!(turn["busy"], serde_json::json!([]));
        let shell = "node.exe (pid 42)";
        let background = Background { shells: 1, names: vec![shell.into()], ..Default::default() };
        summary.sessions[0] = SessionLife::of("me", Life { background, ..running });
        summary.sessions.push(SessionLife::of("other", Life { phase: Phase::Asking, ..Default::default() }));
        let with_work = answer(&summary);
        assert_eq!(with_work["busy"], serde_json::json!(["me", "other"]));
        assert_eq!(with_work["waitingForAPerson"], serde_json::json!(["other"]));
        assert_eq!(with_work["blockers"][0]["processes"][0], shell);
        assert_eq!(with_work["blockers"][1]["phase"], "asking");
        assert_eq!(with_work["admittedCalls"], 2);
        summary.remote.push(Holder {
            target: "build".into(),
            name: "Compile".into(),
            reason: "Working".into(),
            processes: vec!["cargo".into()],
            waiting: false,
            ours: false,
        });
        let all = answer(&summary);
        assert_eq!(all["blockers"][0]["target"], "This PC");
        assert_eq!(all["blockers"][2]["target"], "build");
        assert_eq!(all["blockers"][2]["guestAuthored"], true);
        assert_eq!(all["blockers"][2]["quotedData"]["processes"][0], "cargo");
        assert!(all["blockers"][2].get("reason").is_none());
        assert!(all["busy"][2].as_str().unwrap().contains("guest-authored"));
    }

    #[test]
    fn luna_power_gives_the_rule_as_it_stands_after_settling() {
        assert_eq!(armed_as_told(None), serde_json::Value::Null, "disarmed while it waited");
        let rule = Armed { action: Action::Restart, quiet_s: 60, armed_at_ms: 0, armed_at: std::time::Instant::now(), drain: true };
        assert_eq!(armed_as_told(Some(&rule)), serde_json::json!({ "action": "restart", "quietSec": 60, "drain": true }));
    }

    #[test]
    fn an_agent_arms_only_what_the_chip_offers() {
        for bad in ["reboot", "log", ""] {
            let e = arm_for_agent("me", bad, None, None).unwrap_err();
            assert!(e.contains("use shutdown, restart, hibernate, sleep or cancel"), "{e}");
        }
        assert!(state().lock().unwrap().armed.is_none(), "nothing armed on a refusal");
    }

    #[test]
    fn an_agent_cancels_with_cancel_and_still_with_off() {
        for word in ["cancel", "off"] {
            let disarmed = arm_for_agent("me", word, None, None).unwrap();
            assert_eq!(disarmed, serde_json::json!({ "armed": null }), "{word}");
        }
    }
}
