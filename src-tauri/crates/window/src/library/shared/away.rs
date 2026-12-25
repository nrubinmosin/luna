//! A shared hook in environments, in words. That it runs in one is said only
//! where the environment itself just said so.

use super::*;
use crate::shared_hooks::{Code, Contact, Environment, Lack, Last, OnAway, Stays, There};
use std::collections::BTreeMap;

/// What a hook on an account of an environment goes by on the page.
pub(in crate::library) fn row_key(environment: Option<&str>, account: &str) -> String {
    environment.map_or_else(|| account.to_owned(), |id| format!("{id}:{account}"))
}

/// What to know of an environment before a box in it is ticked.
pub(in crate::library) fn place_note(environment: &Environment, form: Option<&Form>) -> String {
    let name = visible(&environment.name);
    match (environment.contact, environment.accounts.is_empty()) {
        (Contact::Old, _) => format!("Update {name} first: its Luna takes no hooks."),
        (Contact::Here, true) => "It has no accounts.".into(),
        (_, true) => format!("Its accounts are listed once {name} runs and answers."),
        _ => {
            let with = form.map(|form| format!("Runs with {}, as found in {name}. ", form.interpreter.name())).unwrap_or_default();
            format!("{with}It guards against mistakes there, not against the agent, which can change it.")
        }
    }
}

pub(in crate::library) fn told_away(on: &OnAway, environment: &Environment, interpreter: Option<Interpreter>) -> Told {
    let name = visible(&environment.name);
    match on.there {
        There::Told { code } => told_code(on, &name, code, interpreter, true),
        There::Unsent { now } => {
            let again = format!("Sending it to {name} failed. Luna tries again.");
            match now {
                Now::Runs => say("Runs the version before", Some(Tone::Trouble), again),
                _ => say("Does not run there", Some(Tone::Trouble), again),
            }
        }
        There::Sending { last } | There::Asleep { last } => match last.code.filter(|code| keeps(on, last, *code)) {
            Some(code) => {
                let mut told = told_code(on, &name, code, interpreter, false);
                let after = match (on.there, environment.contact) {
                    (_, Contact::Old) => format!("{} That is what it last said.", update(&name)),
                    (_, Contact::Stopped) => format!("{name} is stopped. That is what it last said."),
                    (There::Sending { .. }, _) => format!("That is what {name} last said. Luna is asking it again."),
                    (_, Contact::Here) => format!("{name} did not take Luna's last message. That is what it said before."),
                    (_, Contact::Silent) => format!("{name} does not answer. That is what it last said."),
                };
                told.notes.push(after);
                told
            }
            None if matches!(on.there, There::Sending { .. }) => sending(on, &name, last),
            None => asleep(on, environment.contact, &name, last),
        },
    }
}

/// Whether what an environment last said goes on being so whatever Luna sends
/// or whenever it starts: a person has to do something there first.
fn keeps(on: &OnAway, last: Last, code: Code) -> bool {
    match code {
        Code::Changed { .. } | Code::Moves { .. } | Code::NoAccount | Code::Failed { .. } => true,
        Code::Lacks { .. } | Code::Asks | Code::Off | Code::AllOff | Code::NotLoaded | Code::Twin { .. } => on.ticked && last.same,
        Code::Runs | Code::Missing { .. } | Code::Waits { .. } | Code::Leaves { .. } => false,
    }
}

fn say(word: &str, tone: Option<Tone>, note: String) -> Told {
    Told { word: word.into(), tone, runs: false, notes: if note.is_empty() { vec![] } else { vec![note] }, ways: vec![] }
}

fn update(name: &str) -> String {
    format!("Update {name} first: its Luna takes no hooks.")
}

/// When Luna's promise to take a hook out does not hold.
fn unless(on: &OnAway) -> &'static str {
    match provider_of(&on.account) {
        Provider::Codex => " It stays, and waits for you, if Codex would then change its mind about other hooks of the account.",
        Provider::Claude => "",
    }
}

fn sending(on: &OnAway, name: &str, last: Last) -> Told {
    let there = last.now() != Now::Nothing;
    if on.ticked && last.same && last.code == Some(Code::Runs) {
        return say("In place", None, format!("Luna is asking {name} whether it runs."));
    }
    let note = match (on.ticked, there) {
        (true, true) => "The version before is there until then.",
        (true, false) => "",
        (false, true) => "It is there until then.",
        (false, false) => "It may be there until then.",
    };
    match on.ticked {
        true => say("Being laid out", None, note.into()),
        false => say("Being taken out", None, format!("{note}{}", unless(on))),
    }
}

fn asleep(on: &OnAway, contact: Contact, name: &str, last: Last) -> Told {
    let there = last.now() != Now::Nothing;
    let look = Some(Tone::Attention);
    // The entry there is of the version ticked now.
    let current = last.same && last.code == Some(Code::Runs);
    let unless = unless(on);
    let why = match contact {
        Contact::Here => format!("{name} did not take Luna's last message. Luna tries again."),
        _ => format!("{name} does not answer."),
    };
    match (contact, on.ticked) {
        (Contact::Old, true) => {
            let stays = if there { " What it has of the hook stays until then." } else { "" };
            say("Not sent", look, format!("{}{stays}", update(name)))
        }
        (Contact::Old, false) => {
            let word = if there { "Still there" } else { "May still be there" };
            say(word, look, format!("Its Luna takes no hooks. Update {name}, and Luna takes it out.{unless}"))
        }
        (Contact::Stopped, true) if current => say("In place", None, format!("{name} is stopped.")),
        (Contact::Stopped, true) => {
            let note = if there { "The version before is there until then." } else { "A session opened in its first moments may miss it." };
            say("Written when it starts", None, note.into())
        }
        (Contact::Stopped, false) => {
            let word = if there { "Still there until it starts" } else { "May be there until it starts" };
            say(word, None, format!("Luna takes it out before its first session.{unless}"))
        }
        (_, true) if current => say("Not known now", look, format!("{why} When it last did, the hook was in place.")),
        (_, true) if there => say("Not known now", look, format!("{why} When it last did, it had the version before.")),
        (_, true) if last.open => say("Not known now", look, format!("{why} The hook may be there by now.")),
        (_, true) => say("Not there yet", look, format!("{why} The hook does not run there until it does.")),
        (_, false) => {
            let word = if there { "Still there" } else { "May still be there" };
            say(word, look, format!("{why} Luna takes it out once it does.{unless}"))
        }
    }
}

/// What the environment said, in words. `newest`: it is its word of now, and
/// else none of it reads as running.
fn told_code(on: &OnAway, name: &str, code: Code, interpreter: Option<Interpreter>, newest: bool) -> Told {
    let codex = provider_of(&on.account) == Provider::Codex;
    let (trouble, look) = (Some(Tone::Trouble), Some(Tone::Attention));
    let before = if newest { "Runs the version before" } else { "Has the version before" };
    let or_untick = |fix: String| if on.ticked { format!("{fix}, or clear the tick.") } else { format!("{fix}.") };
    match code {
        Code::Runs if codex => {
            let note = "In others there Codex asks once: type /hooks.".into();
            Told { runs: true, ..say("Runs in sessions Luna starts", None, note) }
        }
        Code::Runs => Told { runs: true, ..say("Runs", None, String::new()) },
        Code::Asks => {
            let why = format!("Luna in {name} is set not to approve hooks for Codex, or could not");
            say("Codex asks", look, format!("{why}. Type /hooks in a Codex session there to approve it."))
        }
        Code::Off => say("Off in Codex", None, "Type /hooks in a Codex session there to turn it on again.".into()),
        Code::AllOff if codex => say("All hooks turned off", look, "hooks is off under [features] in its config.toml.".into()),
        Code::AllOff => say("All hooks turned off", look, "disableAllHooks is on in its settings.json.".into()),
        Code::NotLoaded => {
            say("Codex does not load this file", trouble, "The account's hooks there are in a form that Codex refuses.".into())
        }
        // The core says these as `Sending` and `Unsent`.
        Code::Missing { now: Now::Runs } => say(before, None, String::new()),
        Code::Missing { .. } => say("Not there yet", None, String::new()),
        Code::Waits { now } => {
            let word = match now {
                Now::Nothing => "Not there yet",
                Now::Entry => "Not updated yet",
                Now::Runs => before,
            };
            say(word, None, "Written before a session starts there, once no other runs on the account.".into())
        }
        Code::Leaves { now } => say(still(now), None, "Taken out before the next session there.".into()),
        Code::Lacks { what, now } => {
            let program = interpreter.map_or("the program it runs with", Interpreter::name);
            let why = match what {
                Lack::Interpreter => format!("{name} has no {program}. Once it has one, Luna writes the hook."),
                Lack::Cli => format!("It takes Claude Code 2.1.139 or later, and {name} has none on record yet."),
                Lack::Event if codex => "Codex has no such event.".into(),
                Lack::Event => "Claude Code has no such event.".into(),
                Lack::Other => format!("{name} cannot write it. Its log says why."),
            };
            match now {
                Now::Runs => say(before, look, why),
                _ => say("Does not run", trouble, why),
            }
        }
        Code::Changed { file } => {
            let what = match on.ticked {
                true => "is not as Luna wrote it, and Luna leaves it so",
                false => "was changed there, so Luna does not take it out",
            };
            let fix = or_untick(format!("Take it out of that file in {name}"));
            let then = if on.ticked { " Once it is out, Luna writes its own again." } else { "" };
            say("Changed by hand", trouble, format!("The hook in the account's {} {what}. {fix}{then}", file.name()))
        }
        Code::Twin { file } => {
            let fix = or_untick(format!("Take that hook out in {name}"));
            let what = format!("The account's {} has a hook that runs the same script, and both would run", file.name());
            say("Keeps its own", look, format!("{what}. {fix}"))
        }
        Code::Moves { file, now } => {
            let runs = match (on.ticked, now) {
                (true, Now::Runs) if newest => "The version before runs until then. ",
                (_, Now::Runs) if newest => "It runs until then. ",
                (true, Now::Runs | Now::Entry) => "The version before is there until then. ",
                (_, Now::Runs | Now::Entry) => "It is there until then. ",
                _ => "",
            };
            let why = "Codex would change its mind about other hooks of the account";
            say("Waits for you", look, format!("{why}. {runs}Take Luna's hook out of its {} in {name} by hand.", file.name()))
        }
        Code::NoAccount => {
            let why = format!("{name} has no such account now: it was renamed or deleted there");
            let clear = if on.ticked { " Clear the tick, or an account of that name gets the hook." } else { "" };
            say("Not there", look, format!("{why}.{clear}"))
        }
        Code::Failed { now } => {
            let stays = match (on.ticked, now) {
                (_, Now::Nothing) => "",
                (true, _) => " What was there of the hook stays meanwhile.",
                (false, _) => " The hook stays there until it can.",
            };
            let what = format!("{name} could not read or change the account's settings, or read the script");
            say(
                "Not done",
                trouble,
                format!("{what}. Its log says why. If that is a helper whose exit is unconfirmed, restart {name}.{stays}"),
            )
        }
    }
}

/// The accounts of each environment that a yes or a deletion takes in, by what
/// keeps Luna from doing there what it says.
pub(super) fn by_place(covers: &[Covered]) -> BTreeMap<(&str, Option<Stays>), Vec<String>> {
    let mut out: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for c in covers {
        if let Some(place) = &c.environment {
            out.entry((place.as_str(), c.stays)).or_default().push(c.account.clone());
        }
    }
    out
}

/// What the yes comes to in environments.
pub(in crate::library) fn runs_away(covers: &[Covered], form: &Form) -> Vec<String> {
    let line = |((place, stays), on): ((&str, Option<Stays>), Vec<String>)| {
        let (place, on) = (visible(place), visible(&list(&on)));
        let settle = "The hook's page says what to do there.";
        match stays {
            None => {
                let with = form.interpreter.name();
                format!("In {place} too, on {on}, with {with} as found there. It runs once {place} has this version.")
            }
            Some(Stays::Changed) => format!("In {place} not on {on} yet: its entry was changed by hand. {settle}"),
            Some(Stays::Moves) => format!("In {place} not on {on} yet: Codex would change its mind about other hooks there. {settle}"),
            Some(Stays::Unread) => {
                format!("In {place} not on {on} now: {place} could not read or change its settings, or read the script.")
            }
            Some(Stays::Gone) => format!("In {place} not on {on}: there is no such account now."),
            Some(Stays::Old) => format!("In {place} not on {on} yet. {}", update(&place)),
        }
    };
    by_place(covers).into_iter().map(line).collect()
}

/// What a deletion comes to in environments.
pub(super) fn takes_out_away(covers: &[Covered]) -> Vec<String> {
    let mut lines = Vec::new();
    for ((place, stays), accounts) in by_place(covers) {
        let (place, on) = (visible(place), visible(&list(&accounts)));
        let listed = "The hook's page goes on listing it.";
        lines.push(match stays {
            None => format!("In {place} it is taken out of {on} at once, or before the first session once {place} runs and answers."),
            Some(Stays::Changed) => {
                format!("In {place} an entry on {on} was changed by hand, and stays until you take it out there. {listed}")
            }
            Some(Stays::Moves) => format!(
                "In {place} it stays on {on} until you take it out there by hand: Codex would change its mind about other hooks. {listed}"
            ),
            Some(Stays::Unread) => format!("In {place} it stays on {on} until {place} can read and change its settings."),
            Some(Stays::Gone) => format!("In {place} there is no {on} now, so nothing is taken out there."),
            Some(Stays::Old) => format!("In {place} it stays on {on} until you update {place}: its Luna takes no hooks."),
        });
        let codex: Vec<_> = accounts.into_iter().filter(|key| provider_of(key) == Provider::Codex).collect();
        if stays.is_none() && !codex.is_empty() {
            let on = visible(&list(&codex));
            lines.push(format!("On {on} in {place} it stays if Codex would then change its mind about other hooks. {listed}"));
        }
    }
    lines
}

impl SharedHooks {
    pub fn environments(&self) -> &[Environment] {
        self.listing.as_ref().map_or(&[], |l| &l.environments)
    }

    fn environment(&self, id: &str) -> Option<&Environment> {
        self.environments().iter().find(|e| e.id == id)
    }

    /// Each account of an environment that has the hook or is to have it.
    pub fn away<'a>(&'a self, hook: &'a SharedHook) -> impl Iterator<Item = (&'a OnAway, &'a Environment, Told)> {
        let interpreter = hook.approved.as_ref().and_then(|a| a.form.as_ref()).map(|form| form.interpreter);
        hook.away.iter().filter_map(move |on| {
            let environment = self.environment(&on.environment)?;
            Some((on, environment, told_away(on, environment, interpreter)))
        })
    }

    /// Whether a hook's page has a line for an account of an environment, by the
    /// environment's name.
    pub fn told_of(&self, name: &str, environment: &str, account: &str) -> bool {
        let there = |on: &OnAway| on.account == account && self.environment(&on.environment).is_some_and(|e| e.name == environment);
        self.hook(name).is_some_and(|hook| hook.away.iter().any(there))
    }

    /// The hook's sentence, with where in environments it runs and where not.
    pub fn sentence(&self, hook: &SharedHook) -> Say {
        // Of This PC alone it would say that the hook runs nowhere.
        let mut say = match (hook.accounts.is_empty() && !hook.away.is_empty(), hook.deleted) {
            (false, _) => hook.sentence(),
            (true, false) => Say::default().strong("Runs on no account of this PC").plain("."),
            (true, true) => Say::default().strong("Deleted").plain("."),
        };
        for environment in self.environments() {
            let on: Vec<_> = self.away(hook).filter(|(on, ..)| on.environment == environment.id).collect();
            let named = |of: &dyn Fn(&OnAway, &Told) -> bool| {
                on.iter().filter(|(on, _, told)| of(on, told)).map(|(on, ..)| on.account.clone()).collect::<Vec<_>>()
            };
            // Only the environment's newest word says that the one before runs.
            let old = |on: &OnAway| {
                matches!(on.there, There::Told { .. } | There::Unsent { .. }) && on.there.code().is_some_and(|code| code.now() == Now::Runs)
            };
            let runs = named(&|on, told| on.ticked && told.runs);
            let before = named(&|on, told| on.ticked && !told.runs && old(on));
            let not = named(&|on, told| on.ticked && !told.runs && !old(on));
            let had = |on: &OnAway| on.there.code().is_some_and(|code| code.now() != Now::Nothing);
            let still = named(&|on, _| !on.ticked && old(on));
            let left = named(&|on, _| !on.ticked && !old(on) && had(on));
            let may = named(&|on, _| !on.ticked && !had(on));
            let mut lead = Some(visible(&environment.name));
            for (on, what) in [
                (runs, " it runs on "),
                (before, " the version before still runs on "),
                (still, " it still runs on "),
                (not, " it is ticked for "),
                (left, " it is still in "),
                (may, " it may still be in "),
            ] {
                if on.is_empty() {
                    continue;
                }
                say = match lead.take() {
                    Some(name) => say.plain(" In ").strong(name).plain(what),
                    None => say.plain(" There").plain(what),
                };
                say = say.strong(list(&on));
                say = if what.contains("ticked") { say.plain(", see below.") } else { say.plain(".") };
            }
        }
        say
    }

    pub fn badge(&self, hook: &SharedHook) -> Option<Tone> {
        let away: Vec<_> = self.away(hook).filter_map(|(_, _, told)| told.tone).collect();
        match hook.badge() {
            Some(Tone::Trouble) => Some(Tone::Trouble),
            _ if away.contains(&Tone::Trouble) => Some(Tone::Trouble),
            own => own.or((!away.is_empty()).then_some(Tone::Attention)),
        }
    }

    pub fn to_fix(&self, hook: &SharedHook) -> Vec<String> {
        let away = self.away(hook).filter(|(_, _, told)| told.tone.is_some());
        let away = away.map(|(on, environment, told)| {
            let note = told.notes.first().cloned().unwrap_or_default();
            format!("{} in {}: {}. {note}", on.account, visible(&environment.name), told.word)
        });
        hook.to_fix().into_iter().chain(away).collect()
    }

    pub fn short(&self, hook: &SharedHook) -> String {
        let mut places: Vec<_> = self.away(hook).filter(|(on, ..)| on.ticked || hook.deleted).map(|(_, e, _)| visible(&e.name)).collect();
        places.dedup();
        let short = hook.short();
        if places.is_empty() {
            return short;
        }
        let short = short.strip_suffix(" · nobody").map(|what| format!("{what} · ")).unwrap_or_else(|| format!("{short}, "));
        format!("{short}in {}", list(&places))
    }

    pub fn tick_away(&mut self, name: &str, id: &str, account: &str, on: bool, cx: &mut Context<Self>) {
        if self.ready() {
            let (tick, untick) = if on { (vec![account], vec![]) } else { (vec![], vec![account]) };
            let args = json!({ "name": name, "tick": tick, "untick": untick, "environment": id });
            let at = At::Row(row_key(Some(id), account));
            self.call(at, cmd::LIBRARY_HOOK_ACCOUNTS, args, "Saving…", cx, |v, listing: Listing, cx| {
                v.listing = Some(listing);
                cx.emit(Settled { to: None });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTACTS: [Contact; 4] = [Contact::Here, Contact::Silent, Contact::Stopped, Contact::Old];

    fn environment(contact: Contact) -> Environment {
        Environment { id: "e".into(), name: "dev-box".into(), contact, accounts: vec!["claude/box".into()] }
    }

    fn told(ticked: bool, contact: Contact, there: There) -> Told {
        let on = OnAway { environment: "e".into(), account: "claude/box".into(), ticked, there };
        told_away(&on, &environment(contact), Some(Interpreter::Python))
    }

    #[test]
    fn only_an_environments_own_word_reads_as_running() {
        let codes =
            [Code::Runs, Code::Asks, Code::Missing { now: Now::Runs }, Code::Waits { now: Now::Runs }, Code::Leaves { now: Now::Runs }];
        let more = [Code::Moves { file: HookFile::Hooks, now: Now::Runs }, Code::Lacks { what: Lack::Cli, now: Now::Runs }];
        for code in codes.into_iter().chain(more).map(Some).chain([None]) {
            for contact in CONTACTS {
                for ticked in [true, false] {
                    for (same, open) in [(true, true), (true, false), (false, true), (false, false)] {
                        let last = Last { code, same, open };
                        for there in [There::Sending { last }, There::Asleep { last }] {
                            let told = told(ticked, contact, there);
                            let says = format!("{} {}", told.word, told.notes.join(" "));
                            let runs = says.replace("does not run", "").replace("whether it runs", "");
                            assert!(!told.runs && !runs.to_lowercase().contains("runs "), "{there:?} {contact:?}: {told:?}");
                        }
                    }
                }
            }
        }
        let runs = There::Told { code: Code::Runs };
        assert!(told(true, Contact::Here, runs).runs);
        // One that Luna did not start asks, as on This PC.
        let codex = OnAway { environment: "e".into(), account: "codex/box".into(), ticked: true, there: runs };
        let codex = told_away(&codex, &environment(Contact::Here), None);
        assert!(codex.runs && codex.word == "Runs in sessions Luna starts" && codex.notes[0].contains("/hooks"));
        let last = Last::default();
        assert_eq!(told(true, Contact::Here, There::Sending { last }).word, "Being laid out");
        assert_eq!(told(true, Contact::Here, There::Unsent { now: Now::Nothing }).word, "Does not run there");
        assert_eq!(told(true, Contact::Stopped, There::Asleep { last }).word, "Written when it starts");
        assert_eq!(told(false, Contact::Stopped, There::Asleep { last }).word, "May be there until it starts");
        let had = Last { code: Some(Code::Runs), same: false, open: false };
        assert_eq!(told(false, Contact::Stopped, There::Asleep { last: had }).word, "Still there until it starts");
        assert_eq!(told(true, Contact::Here, There::Asleep { last: Last { same: true, ..had } }).word, "Not known now");
        assert!(told(true, Contact::Old, There::Asleep { last }).notes[0].starts_with("Update dev-box first"));
        assert!(place_note(&environment(Contact::Old), None).starts_with("Update dev-box first"));
    }

    /// An entry that only a person can settle is never said to go by itself,
    /// whether or not the environment can be asked.
    #[test]
    fn what_stays_there_is_promised_to_nobody() {
        let file = HookFile::Hooks;
        let stay = [Code::Changed { file }, Code::Moves { file, now: Now::Runs }, Code::Failed { now: Now::Entry }];
        for code in stay {
            let newest = told(false, Contact::Here, There::Told { code });
            for contact in CONTACTS {
                for ticked in [true, false] {
                    let last = Last { code: Some(code), same: !ticked, open: true };
                    for there in [There::Sending { last }, There::Asleep { last }] {
                        let told = told(ticked, contact, there);
                        let all = told.notes.join(" ");
                        assert_eq!(told.word, newest.word, "{contact:?}: {told:?}");
                        assert!(!all.contains("takes it out once") && !all.contains("Luna takes it out."), "{contact:?}: {told:?}");
                        assert!(all.contains("last said") || all.contains("said before"), "{contact:?}: {told:?}");
                    }
                }
            }
        }
        // What it lacked was of just this version and this tick.
        let lacks = Some(Code::Lacks { what: Lack::Interpreter, now: Now::Nothing });
        let stopped = |same| told(true, Contact::Stopped, There::Asleep { last: Last { code: lacks, same, open: false } }).word;
        assert_eq!((stopped(true).as_str(), stopped(false).as_str()), ("Does not run", "Written when it starts"));
        // Of Codex even a plain entry can turn out to be one of those.
        let last = Last { code: Some(Code::Runs), same: false, open: false };
        for contact in [Contact::Here, Contact::Stopped, Contact::Silent, Contact::Old] {
            let on = OnAway { environment: "e".into(), account: "codex/box".into(), ticked: false, there: There::Asleep { last } };
            assert!(told_away(&on, &environment(contact), None).notes[0].contains("waits for you"), "{contact:?}");
        }
    }

    #[test]
    fn what_luna_does_not_settle_there_says_what_the_person_can_do() {
        for file in [HookFile::Settings, HookFile::Hooks] {
            for code in [Code::Changed { file }, Code::Twin { file }] {
                let note = &told(true, Contact::Here, There::Told { code }).notes[0];
                assert!(note.contains(file.name()) && note.contains("dev-box") && note.contains("or clear the tick"), "{note}");
            }
            let left = &told(false, Contact::Here, There::Told { code: Code::Changed { file } }).notes[0];
            assert!(left.contains(file.name()) && left.contains("Take it out") && !left.contains("tick"), "{left}");
        }
        assert!(told(true, Contact::Here, There::Told { code: Code::NoAccount }).notes[0].contains("Clear the tick"));
    }

    #[test]
    fn a_yes_and_a_deletion_name_the_accounts_in_environments() {
        let covered = |environment: Option<&str>, account: &str| Covered {
            account: account.into(),
            running: false,
            standing: environment.is_none().then_some(Standing::Runs),
            replaces: false,
            beside: vec![],
            environment: environment.map(str::to_owned),
            stays: None,
        };
        let covers = [covered(None, "claude/work"), covered(Some("dev-box"), "claude/box"), covered(Some("dev-box"), "codex/box")];
        let form = Form {
            event: "Stop".into(),
            matcher: String::new(),
            timeout: None,
            interpreter: Interpreter::Python,
            script: "a.py".into(),
            text: "pass\n".into(),
        };
        let runs = runs_away(&covers, &form);
        assert!(runs.len() == 1 && runs[0].starts_with("In dev-box too, on claude/box and codex/box, with python"), "{runs:?}");
        let out = takes_out(&covers[1..]);
        assert!(out.len() == 2 && out[0].contains("dev-box") && out[0].contains("claude/box and codex/box"), "{out:?}");
        assert!(out[1].contains("codex/box") && out[1].contains("stays if"), "{out:?}");
        for stays in [Stays::Changed, Stays::Moves, Stays::Unread, Stays::Gone, Stays::Old] {
            let covers = [covers[1].clone(), Covered { stays: Some(stays), ..covered(Some("dev-box"), "claude/ci") }];
            for lines in [takes_out(&covers), runs_away(&covers, &form)] {
                let (ci, rest): (Vec<_>, Vec<_>) = lines.iter().partition(|line| line.contains("claude/ci"));
                assert!(ci.len() == 1 && rest.len() == 1 && rest[0].contains("claude/box"), "{stays:?}: {lines:?}");
                assert!(!ci[0].contains("is taken out of") && !ci[0].contains("too, on"), "{stays:?}: {ci:?}");
            }
        }
    }
}
