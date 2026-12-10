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
/// its name through 0.10. Says what still holds the rule up, the caller aside
/// (its own turn ends once it has answered): `busy`, every session active now,
/// and of those `waitingForAPerson`, the ones held on a question or a
/// permission; and whether this is a dry run (`dry`), for a test to see before
/// any countdown can end.
pub fn arm_for_agent(caller: &str, action: &str, quiet_s: Option<u64>, drain: Option<bool>) -> Result<serde_json::Value, String> {
    if action == "cancel" || action == "off" {
        disarm_power_off();
        return Ok(serde_json::json!({ "armed": null }));
    }
    let Some(a) = Action::parse(action).filter(|a| *a != Action::Log) else {
        return Err(format!("unknown action {action:?}; use shutdown, restart, hibernate, sleep or cancel"));
    };
    let quiet_s = quiet_s.unwrap_or(crate::settings::get().quiet_window_s);
    let state = arm_power_off(a.as_str().to_string(), quiet_s, drain)?;
    let (busy, waiting) = active_names(&state.summary, Some(caller));
    let mut out = serde_json::json!({
        "armed": armed_as_told(state.armed.as_ref()),
        "busy": busy,
        "waitingForAPerson": waiting,
    });
    if dry() {
        out["dryRun"] = serde_json::json!(true);
    }
    Ok(out)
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
