//! The window's power commands, and `luna_power_set` arming a rule for an agent.

use super::*;

pub fn power_state() -> PowerState {
    current()
}

pub fn set_keep_awake(on: bool) -> Result<PowerState, String> {
    crate::settings::update(|s| s.keep_awake = on)?;
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    // An armed rule's hold stands: it is not keep-awake's to let go.
    if !on && st.holding && !arm_holds(&st) {
        set_hold(&mut st, false, now_ms());
        st.release_at = None;
    }
    publish(&mut st, &crate::activity::summary());
    Ok(snapshot(&st, &crate::activity::summary()))
}

pub fn arm_power_off(action: String, quiet_s: u64, drain: Option<bool>) -> Result<PowerState, String> {
    if crate::core_volume::root().is_some() {
        return Err("Power actions are only available on This PC".into());
    }
    let action = Action::parse(&action).ok_or_else(|| format!("unknown action {action}"))?;
    if let Some(why) = unsupported(action, cfg!(windows)) {
        return Err(why);
    }
    let quiet_s = quiet_s.clamp(30, 6 * 3600);
    crate::settings::update(|s| {
        s.power_action = action.as_str().to_string();
        s.quiet_window_s = quiet_s;
    })?;
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    // Left unsaid it stands: a second agent's arm does not lift a drain by the way.
    let drain = drain.unwrap_or_else(|| st.armed.as_ref().is_some_and(|a| a.drain));
    st.armed = Some(Armed { action, quiet_s, armed_at_ms: now_ms(), armed_at: std::time::Instant::now(), drain });
    st.countdown = None;
    st.blocked_why.clear();
    st.blocked_logged_ms = 0;
    let summary = crate::activity::summary();
    let (active, waiting) = active_names(&summary, None);
    let mut line = format!("armed: {} after {quiet_s}s with no session active", action.as_str());
    if drain {
        line.push_str(", draining");
    }
    if dry() {
        line.push_str(" (dry run: this build only logs what it would do)");
    }
    if !active.is_empty() {
        line.push_str(&format!("; active now: {}", active.join(", ")));
    }
    crate::log::warn("power", &line);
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
    Ok(snapshot(&st, &crate::activity::summary()))
}

pub fn disarm_power_off() -> PowerState {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    let summary = crate::activity::summary();
    let (was, release) = disarm(&mut st, crate::settings::get().keep_awake, &summary);
    if was {
        crate::log::warn("power", "disarmed");
    }
    if release.is_some() {
        set_hold(&mut st, false, now_ms());
        if !st.holding {
            crate::log::info("power", "awake hold let go: disarmed");
        }
    }
    publish(&mut st, &summary);
    snapshot(&st, &crate::activity::summary())
}

/// A rule as `luna_power_set` gives it: as it stands now, which is none if somebody
/// disarmed it while a drain's arming waited.
fn armed_as_told(armed: Option<&Armed>) -> serde_json::Value {
    armed.map_or(serde_json::Value::Null, |a| serde_json::json!({ "action": a.action.as_str(), "quietSec": a.quiet_s, "drain": a.drain }))
}

/// An agent's `luna_power_set`: the rule the power chip arms, so the PC goes down
/// the way Luna takes it down — once no session has been active for the whole
/// quiet window, each CLI asked to quit first — rather than by a `shutdown`
/// that takes the other chats' work with it. "cancel" disarms, as does "off",
/// its name through 0.10. Report current blockers after drain settlement,
/// separating the calling turn from anything running beside it.
pub fn arm_for_agent(caller: &str, action: &str, quiet_s: Option<u64>, drain: Option<bool>) -> Result<serde_json::Value, String> {
    if action == "cancel" || action == "off" {
        disarm_power_off();
        return Ok(serde_json::json!({ "armed": null }));
    }
    let Some(a) = Action::parse(action).filter(|a| *a != Action::Log) else {
        return Err(format!("unknown action {action:?}; use shutdown, restart, hibernate, sleep or cancel"));
    };
    let quiet_s = quiet_s.unwrap_or(crate::settings::get().quiet_window_s);
    arm_power_off(a.as_str().to_string(), quiet_s, drain)?;
    // No power lock during the disk and job reads. Recheck the rule too:
    // somebody may have disarmed it while we waited.
    let summary = crate::activity::fresh();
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
    let blockers: Vec<_> = summary
        .sessions
        .iter()
        .filter(|s| s.busy && (!own_turn(s) || s.life.background.any()))
        .map(|s| {
            let reason = if own_turn(s) { s.life.background.line() } else { s.why() };
            let mut processes = s.life.background.names.clone();
            processes.extend(crate::background::running_processes(&s.id));
            serde_json::json!({"id": s.id, "name": name(&s.id), "phase": s.life.phase, "reason": reason, "processes": processes})
        })
        .collect();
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
