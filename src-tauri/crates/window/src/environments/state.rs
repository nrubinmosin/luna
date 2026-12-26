//! How one environment stands, in words, and what can be done about it: one
//! sentence, a line of help and one main button, from what the core said of
//! it last, the window's link to it and the work under way. Nothing here
//! says more than those do: where Docker could not be asked, or something in
//! it is not what Luna made, the sentence says that.
use super::store::Docker;
use super::{Doing, Environment, Provisioning};
use crate::dto::{CoreState, LinkState};
use crate::models::Models;
use crate::panels::cmd;
use gpui::App;

/// What a button of the page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Start,
    Stop,
    Terminal,
    /// Make it again under the same name.
    Make,
    /// A making that failed and left nothing: off the list.
    Drop,
    AddAccount,
    Update,
    FinishUpdate,
    Connect,
    Remove,
    Forget,
    /// Look at Docker again.
    Look,
}

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Act::Start => "Start",
            Act::Stop => "Stop…",
            Act::Terminal => "Open terminal",
            Act::Make => "Try again",
            Act::Drop => "Take off the list",
            Act::AddAccount => "Add account…",
            Act::Update => "Update…",
            Act::FinishUpdate => "Finish the update",
            Act::Connect => "Connect again",
            Act::Remove => "Remove…",
            Act::Forget => "Forget…",
            Act::Look => "Check again",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Act::Start => "start",
            Act::Stop => "stop",
            Act::Terminal => "terminal",
            Act::Make => "make",
            Act::Drop => "drop",
            Act::AddAccount => "add-account",
            Act::Update => "update",
            Act::FinishUpdate => "finish-update",
            Act::Connect => "connect",
            Act::Remove => "remove",
            Act::Forget => "forget",
            Act::Look => "look",
        }
    }

    /// What it asks of the core about the environment; nothing where it only
    /// changes what this window shows.
    pub fn command(self) -> Option<&'static str> {
        Some(match self {
            Act::Start => cmd::ENVIRONMENT_START,
            Act::Stop => cmd::ENVIRONMENT_STOP,
            Act::Terminal => cmd::ENVIRONMENT_OPEN_TERMINAL,
            Act::Make => cmd::ENVIRONMENT_CREATE,
            Act::Update => cmd::ENVIRONMENT_UPDATE,
            Act::FinishUpdate => cmd::ENVIRONMENT_RECOVER,
            Act::Connect => cmd::ENVIRONMENT_ATTACH,
            Act::Remove => cmd::ENVIRONMENT_REMOVE,
            Act::Forget => cmd::ENVIRONMENT_FORGET,
            Act::Look => cmd::ENVIRONMENT_LIST,
            Act::Drop | Act::AddAccount => return None,
        })
    }

    /// Whether it works while Luna still checks the environment, or while
    /// something in it is being changed.
    pub fn any_time(self) -> bool {
        matches!(self, Act::Look | Act::AddAccount | Act::Drop | Act::Make)
    }
}

/// What is known of an environment as its page is drawn.
pub(super) struct Seen<'a> {
    pub row: &'a Environment,
    pub revision: u64,
    pub docker: &'a Docker,
    pub doing: Option<Doing>,
    /// What an update is at.
    pub at: Option<&'static str>,
    /// The last thing asked of it that failed: why, and the command, unless
    /// only the core's own record tells of it.
    pub failed: Option<(&'a str, Option<&'static str>)>,
    /// Why it did not start, where another screen started it.
    pub start_failed: Option<&'a str>,
    pub link: Option<&'a CoreState>,
    /// What stands in the way of the core's own line to it.
    pub control: Option<&'a str>,
    pub accounts: Option<usize>,
    /// Its chat list is being written or held.
    pub held: bool,
}

impl Seen<'_> {
    /// Docker does not answer for this one either: the line over the panel
    /// says so once.
    fn docker_silent(&self) -> bool {
        match self.docker {
            Docker::Down(_) => true,
            Docker::Waiting => matches!(self.row.status.as_str(), "Engine unavailable" | "Waiting for Docker Desktop"),
            Docker::Unknown | Docker::Up => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Fine,
    Busy,
    Trouble,
}

#[derive(Clone, Debug)]
pub(super) struct Standing {
    /// In the list, under its name.
    pub word: &'static str,
    /// The sentence, before its name and after it.
    pub say: (&'static str, &'static str),
    pub hint: &'static str,
    pub why: Vec<String>,
    /// The one main button; its label where it is not the act's own.
    pub main: Option<Act>,
    pub again: bool,
    pub beside: Vec<Act>,
    pub more: Vec<Act>,
    pub tone: Tone,
    /// An update is ready for it.
    pub update: bool,
    /// It runs and the window is connected: what it holds can be shown.
    pub on: bool,
    /// It may be given folders of This PC. What it was given is shown, and
    /// taken back, however it stands.
    pub grants: bool,
    /// The buttons that change it work now.
    pub ready: bool,
}

impl Standing {
    fn new(tone: Tone, word: &'static str, say: (&'static str, &'static str), hint: &'static str) -> Standing {
        Standing {
            word,
            say,
            hint,
            why: Vec::new(),
            main: None,
            again: false,
            beside: Vec::new(),
            more: Vec::new(),
            tone,
            update: false,
            on: false,
            grants: false,
            ready: true,
        }
    }

    /// The line under its name in the list.
    pub fn line(&self) -> String {
        if self.update && self.tone == Tone::Fine { format!("{}, update ready", self.word) } else { self.word.to_owned() }
    }

    /// Something is to be done about it.
    pub fn marked(&self) -> bool {
        self.tone == Tone::Trouble || self.update
    }

    pub fn main_label(&self) -> Option<&'static str> {
        let act = self.main?;
        Some(match act {
            Act::Start if self.again => "Try again",
            Act::Remove if self.again => "Finish removing…",
            _ => act.label(),
        })
    }
}

/// One that is being made: its page has the steps.
pub(super) fn being_made() -> Standing {
    Standing::new(Tone::Busy, "being made…", ("", " is being made…"), "You can close this. Luna tells you when it is ready.")
}

/// A making that failed, and none of the environments has its name.
/// `looked`: the list was read since, so nothing of it is there.
pub(super) fn not_made(why: String, looked: bool) -> Standing {
    let hint = if looked { "Nothing of it is left." } else { "Luna does not know yet whether anything of it is left." };
    let mut s = Standing::new(Tone::Trouble, "was not made", ("", " was not made."), hint);
    s.why.push(why);
    if looked {
        s.main = Some(Act::Make);
        s.beside.push(Act::Drop);
    }
    s
}

fn busy(doing: Doing, at: Option<&'static str>) -> Option<Standing> {
    let new = |word, say, hint| Some(Standing::new(Tone::Busy, word, say, hint));
    let mut s = match doing {
        Doing::Making => Some(being_made()),
        Doing::Starting => new("starting…", ("", " is starting…"), "This takes up to a minute."),
        Doing::Stopping => new("stopping…", ("", " is being stopped…"), "Its accounts and projects are kept."),
        Doing::Removing => new("being removed…", ("", " is being removed…"), "You can close this and go on elsewhere."),
        Doing::Forgetting => new("being taken off…", ("", " is being taken off the list…"), "What it has in Docker stays there."),
        Doing::Updating | Doing::Finishing => {
            new("updating…", ("", " is being updated…"), "Its accounts and projects stay. You can close this and go on elsewhere.")
        }
        Doing::Connecting => new("connecting…", ("Luna is connecting to ", "…"), "What runs in it goes on."),
        // A moment's work beside whatever it does.
        Doing::Folders | Doing::Networks => None,
    }?;
    s.why.extend(at.map(str::to_owned));
    Some(s)
}

const SAFE: &str = "Its accounts and projects are safe.";
const FORGET_IT: &str = "Luna does not touch what it cannot tell is its own. Forget takes it off the list and leaves Docker as it is.";

pub(super) fn standing(seen: &Seen<'_>) -> Standing {
    if let Some(s) = seen.doing.and_then(|doing| busy(doing, seen.at)) {
        return s;
    }
    let row = seen.row;
    let link = seen.link.map(|link| link.state);
    let up = link == Some(LinkState::Up);
    if row.status == "Guest starting" && !up {
        return busy(Doing::Starting, None).expect("a start is work");
    }
    let mut s = settled(seen, up, link);
    let can = |command| row.lifecycle(seen.revision, command).is_some();
    if row.status == "Running" {
        let terminal = row.can_attach() && !row.recreate && row.container_id.is_some() && *seen.docker == Docker::Up;
        if terminal && cfg!(all(windows, target_arch = "x86_64")) {
            s.beside.push(Act::Terminal);
        }
        if can(cmd::ENVIRONMENT_STOP) {
            s.beside.push(Act::Stop);
        }
    }
    for (act, command) in [(Act::Remove, cmd::ENVIRONMENT_REMOVE), (Act::Forget, cmd::ENVIRONMENT_FORGET)] {
        if s.main != Some(act) && can(command) {
            s.more.push(act);
        }
    }
    s.why = whys(seen, &s, up);
    s.ready = !seen.held && seen.doing.is_none() && !row.retry_status();
    s
}

fn settled(seen: &Seen<'_>, up: bool, link: Option<LinkState>) -> Standing {
    let row = seen.row;
    let can = |command| row.lifecycle(seen.revision, command).is_some();
    let trouble = |word, say, hint| Standing::new(Tone::Trouble, word, say, hint);
    let forget_only = row.status.starts_with(BLOCKED) && can(cmd::ENVIRONMENT_FORGET);
    // Whatever Luna offers for what it cannot put right itself; the hint does
    // not send anyone to a button that is not there.
    let way_out = |mut s: Standing| {
        s.main = Some(if can(cmd::ENVIRONMENT_REMOVE) {
            Act::Remove
        } else if can(cmd::ENVIRONMENT_FORGET) {
            if forget_only {
                s.hint = FORGET_IT;
            }
            Act::Forget
        } else {
            s.hint = if row.retry_status() {
                "Luna does nothing to it until it can tell how it is. It looks again by itself."
            } else {
                "As it is now, Luna may neither remove it nor take it off the list."
            };
            Act::Look
        });
        s
    };
    let with = |mut s: Standing, act| {
        s.main = Some(act);
        s
    };
    if !up && seen.docker_silent() {
        // The line over the panel says why, for all of them.
        if *seen.docker == Docker::Waiting {
            return Standing::new(Tone::Busy, "not known yet", ("Luna does not know yet how ", " is."), SAFE);
        }
        let mut s = trouble("not usable now", ("", " cannot be used now."), SAFE);
        s.grants = true;
        return s;
    }
    if !up && row.status == "Engine unavailable" {
        let mut s = trouble("Docker does not answer", ("", " cannot be used now: Docker Desktop does not answer."), SAFE);
        s.grants = true;
        return s;
    }
    if !up && row.status == "Waiting for Docker Desktop" {
        let hint = "Docker Desktop may still be starting. Luna looks again by itself.";
        return Standing::new(Tone::Busy, "waiting for Docker…", ("Docker does not say yet how ", " is."), hint);
    }
    if row.other_engine() {
        let hint = "Luna made it in a Docker engine other than the one that answers now, and cannot tell how it is there.";
        return way_out(trouble("in another Docker engine", ("", " is in another Docker engine."), hint));
    }
    if row.removing {
        let mut s = trouble("removal broke off", ("", " was not removed completely."), "Part of it may still be in Docker.");
        s.again = true;
        return way_out(s);
    }
    if row.recovery.is_some() && row.intent(seen.revision).is_some() {
        let hint = "Its accounts and projects are safe. It can be used again once the update is finished.";
        let mut s = with(trouble("an update broke off", ("An update of ", " broke off halfway."), hint), Act::FinishUpdate);
        if forget_only && matches!(row.provisioning, Some(Provisioning::MissingReceipt)) {
            // Another container has the name the new one is to take. Nothing
            // is lost: once the name is free the update can be finished, and
            // Forget, which cannot be undone, stays under More.
            s.hint = "Its accounts and projects are safe. Another container has the name the update needs: remove or rename that one \
                      in Docker Desktop first, then finish the update.";
        } else if forget_only || row.status_retry && !row.checking() {
            // It cannot be finished while Docker's side of it stands in the way.
            s = way_out(s);
            s.beside.push(Act::FinishUpdate);
        }
        s.grants = true;
        return s;
    }
    if row.status.starts_with(BLOCKED) {
        return way_out(trouble(FOREIGN, ("What Docker has for ", " is not what Luna made."), FORGET_IT));
    }
    if let Some(state) = row.provisioning {
        return provisioning(state, way_out, with);
    }
    let older = || {
        let hint = "Copy what you want to keep out of it, remove it, and make it again.";
        trouble("made by an older Luna", ("", " was made by an older version of Luna, and this one cannot use it."), hint)
    };
    if row.status == "Older environment layout" || row.recreate && !up {
        return way_out(older());
    }
    match row.status.as_str() {
        "Stopped" => stopped(seen),
        "Running" => running(seen, link),
        "Checking" | "Inspection in progress" | "Engine unavailable" | "Waiting for Docker Desktop" | "Guest starting" if up => {
            running(seen, link)
        }
        "Checking" | "Inspection in progress" if link == Some(LinkState::Stopped) => stopped(seen),
        "Checking" | "Inspection in progress" => Standing::new(Tone::Busy, "being checked…", ("Luna is looking how ", " is…"), ""),
        "Restarting" => {
            let mut s = with(trouble("did not start", ("", " starts and stops again and again."), SAFE), Act::Look);
            s.grants = true;
            s
        }
        "Needs recovery" => {
            let hint = "It cannot be used as it is.";
            way_out(trouble("part of it is missing", ("Part of ", " is missing in Docker."), hint))
        }
        _ => {
            let hint = "Luna does nothing to it until it can. It looks again by itself.";
            let mut s = with(trouble("could not be checked", ("Luna could not check how ", " is in Docker."), hint), Act::Look);
            // What it holds comes over the link, not from Docker.
            s.on = up;
            s
        }
    }
}

fn provisioning(state: Provisioning, way_out: impl Fn(Standing) -> Standing, with: impl Fn(Standing, Act) -> Standing) -> Standing {
    let trouble = |word, say, hint| Standing::new(Tone::Trouble, word, say, hint);
    const NOT_ITS_OWN: &str = "Luna does not touch what it cannot tell is its own.";
    const HALF: &str = "only half made";
    match state {
        Provisioning::RetryCreation => {
            with(trouble(HALF, ("", " is only half made."), "Try again goes on under the same name."), Act::Make)
        }
        Provisioning::UnknownRecovery => {
            way_out(trouble(HALF, ("", " is only half made, and Luna cannot tell why."), "It cannot go on under this name."))
        }
        Provisioning::ImageUnavailable => {
            let hint = "It is only half made. Make a new one under another name.";
            way_out(trouble(HALF, ("The image ", " was to be made from can no longer be used."), hint))
        }
        Provisioning::NameConflict => {
            let hint = "It is only half made. Take that container away in Docker, or make a new environment under another name.";
            way_out(trouble("its name is taken", ("Another container in Docker has the name of ", "."), hint))
        }
        Provisioning::LegacyLayout => {
            let hint = "Copy what you want to keep out of it, remove it, and make it again.";
            way_out(trouble("made by an older Luna", ("", " was made by an older version of Luna, and this one cannot use it."), hint))
        }
        Provisioning::MissingReceipt => {
            way_out(trouble("not known as Luna's", ("Luna has no record that ", " in Docker is its own."), NOT_ITS_OWN))
        }
        Provisioning::WrongVolume => way_out(trouble(FOREIGN, ("The Docker volume of ", " is not set up as Luna makes it."), NOT_ITS_OWN)),
        Provisioning::ReplacedVolume => way_out(trouble(FOREIGN, ("The Docker volume of ", " was replaced by another."), NOT_ITS_OWN)),
    }
}

fn offered(seen: &Seen<'_>) -> bool {
    seen.row.recovery.is_none() && seen.row.intent(seen.revision).is_some()
}

fn stopped(seen: &Seen<'_>) -> Standing {
    let update = offered(seen);
    let failed = seen.start_failed.is_some() || matches!(seen.failed, Some((_, Some(cmd::ENVIRONMENT_START))));
    let mut s = if failed {
        Standing::new(Tone::Trouble, "did not start", ("", " did not start."), SAFE)
    } else {
        let hint = if update {
            "An update for it is ready. You can update it without starting it."
        } else {
            "Its accounts and projects are kept."
        };
        Standing::new(Tone::Fine, "stopped", ("", " is stopped. Nothing in it runs."), hint)
    };
    s.again = failed;
    s.main = Some(Act::Start);
    if update {
        s.beside.push(Act::Update);
    }
    s.update = update;
    s.grants = true;
    s
}

fn running(seen: &Seen<'_>, link: Option<LinkState>) -> Standing {
    let update = offered(seen);
    let mut s = match link {
        Some(LinkState::Up) => {
            let not_updated = matches!(seen.failed, Some((_, None | Some(cmd::ENVIRONMENT_UPDATE))));
            let (say, hint, main) = if update {
                let hint = if not_updated {
                    "It runs as before. Its accounts and projects stay."
                } else {
                    "Its accounts and projects stay. End its open chats first."
                };
                (" is running, and an update for it is ready.", hint, Some(Act::Update))
            } else if seen.accounts == Some(0) {
                (" is running. Add an account to start a chat in it.", "", Some(Act::AddAccount))
            } else {
                (" is running.", "", None)
            };
            let hint = if seen.row.recreate { "It is too old to be updated. For a newer one, make another environment." } else { hint };
            let mut s = Standing::new(Tone::Fine, "running", ("", say), hint);
            s.main = main;
            s.on = true;
            s
        }
        Some(LinkState::Starting) => Standing::new(Tone::Busy, "connecting…", ("Luna is connecting to ", "…"), "What runs in it goes on."),
        Some(LinkState::Mismatch) => {
            let say = ("", " runs another version of Luna, so this window cannot use it.");
            let hint = if update {
                // No window of this version can open those chats to end them.
                "Its accounts and projects stay. If chats are open in it, stop its container in Docker Desktop first."
            } else {
                "Luna has found no update for it yet. What runs in it goes on."
            };
            let mut s = Standing::new(Tone::Trouble, "needs an update to connect", say, hint);
            s.main = Some(if update { Act::Update } else { Act::Look });
            s
        }
        _ => {
            // A core of this build that was met and does not take this window
            // is not tried again by itself.
            let met = seen.link.is_some_and(|link| link.core.is_some());
            let hint = if met { "What runs in it goes on." } else { "Luna keeps trying by itself. What runs in it goes on." };
            let mut s = Standing::new(Tone::Trouble, "running, no contact", ("", " runs, but Luna has no contact with it."), hint);
            s.main = Some(Act::Connect);
            if update {
                s.beside.push(Act::Update);
            }
            s
        }
    };
    s.update = update;
    s.grants = true;
    s
}

/// How the core's word for a cleanup it may not do begins.
const BLOCKED: &str = "Cleanup blocked";
const FOREIGN: &str = "not as Luna made it";

/// What the core's word for how it is adds to the sentence, if anything.
fn found(status: &str, s: &Standing) -> Option<String> {
    Some(match status {
        "" | "Running" | "Stopped" | "Checking" | "Inspection in progress" | "Engine unavailable" => return None,
        "Waiting for Docker Desktop" | "Guest starting" | "Needs recovery" => return None,
        "Older environment layout" | "Different Docker engine" => return None,
        "Restarting" if s.word == "did not start" => return None,
        "Restarting" => "It starts and stops again and again.".into(),
        blocked if blocked.starts_with(BLOCKED) => {
            if s.word == FOREIGN {
                return None;
            }
            "What Docker has for it is not what Luna made.".into()
        }
        "Docker guest state could not be verified as stopped. Retry." => {
            "Luna could not make sure that it is stopped. Something in it may still run.".into()
        }
        "Docker guest is running. Check Docker Desktop and retry." => {
            "It still runs in Docker, and this Luna cannot stop it. Stop it in Docker Desktop.".into()
        }
        "Archived source in use" => "Another environment still uses what it holds.".into(),
        status => status.trim_end_matches(" Retry.").to_owned(),
    })
}

/// Everything that went wrong with it, each once.
fn whys(seen: &Seen<'_>, s: &Standing, up: bool) -> Vec<String> {
    let row = seen.row;
    let runs = row.status == "Running";
    // All of it is of Docker's silence or from before it.
    if seen.docker_silent() {
        return Vec::new();
    }
    let mut whys: Vec<String> = Vec::new();
    let mut add = |why: String| {
        if !why.is_empty() && !whys.contains(&why) {
            whys.push(why);
        }
    };
    match seen.failed {
        // One that runs by now has started after all.
        Some((_, Some(cmd::ENVIRONMENT_START))) if runs && up => {}
        Some((why, command)) => add(match command {
            Some(cmd::ENVIRONMENT_STOP) => format!("It was not stopped. {why}"),
            Some(cmd::ENVIRONMENT_REMOVE) => format!("It was not removed. {why}"),
            Some(cmd::ENVIRONMENT_FORGET) => format!("It was not taken off the list. {why}"),
            Some(cmd::ENVIRONMENT_RECOVER) => format!("The update was not finished. {why}"),
            Some(cmd::ENVIRONMENT_UPDATE) | None => format!("The update did not work. {why}"),
            Some(cmd::ENVIRONMENT_ATTACH) => format!("Luna could not connect. {why}"),
            _ => why.to_owned(),
        }),
        None => row.lifecycle_failure.iter().for_each(|why| add(why.clone())),
    }
    if !up && (runs || row.status == "Stopped") {
        seen.start_failed.iter().for_each(|why| add((*why).to_owned()));
    }
    row.status_read_error.iter().for_each(|why| add(format!("Luna could not read how it is. {why}")));
    if row.status != "Engine unavailable" {
        row.status_detail.iter().for_each(|why| add(why.clone()));
    }
    found(&row.status, s).into_iter().for_each(&mut add);
    row.refresh_error.iter().for_each(|why| add(format!("Luna could not look for its update. {why}")));
    if let Some(link) = seen.link.filter(|link| !matches!(link.state, LinkState::Up | LinkState::Starting))
        && (row.status != "Stopped" || link.state == LinkState::Down)
        && s.tone == Tone::Trouble
    {
        link.error.iter().for_each(|why| add(why.clone()));
    }
    // At a mismatch the link has said what is in the way.
    if row.status != "Stopped" && s.tone != Tone::Busy && seen.link.is_none_or(|link| link.state != LinkState::Mismatch) {
        seen.control.iter().for_each(|why| add((*why).to_owned()));
    }
    whys
}

/// The delivery of This PC's settings and Library, and whether it is behind.
pub(super) fn delivered(summary: Option<&str>) -> (String, bool) {
    match summary {
        None => ("Not known yet.".into(), false),
        Some("Settings applied · Library applied") => ("Up to date.".into(), false),
        Some(summary) if summary.contains("failed") => (format!("Not all arrived. {summary}."), true),
        Some(summary) if summary.contains("pending") => (format!("On their way. {summary}."), true),
        Some(summary) => (format!("{summary}."), true),
    }
}

/// What another screen offers for an environment that is not up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WayIn {
    Start,
    /// Its page in Environments.
    Open,
}

/// Start for a stopped one, its page for one in trouble, nothing while it is
/// up or coming up.
pub(crate) fn way_in(models: &Models, cx: &App) -> Option<WayIn> {
    let core = models.core.read(cx);
    let start = &models.workspace.read(cx).environment_start;
    if core.expected_shutdown.is_some() || start.pending() {
        return None;
    }
    match core.link().state {
        LinkState::Up | LinkState::Starting => None,
        LinkState::Stopped if !matches!(start, crate::workspace::EnvironmentStart::Failed(_)) => Some(WayIn::Start),
        _ => Some(WayIn::Open),
    }
}
