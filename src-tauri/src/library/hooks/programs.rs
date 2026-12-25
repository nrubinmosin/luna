//! Which program runs a script, by its full path, and what each CLI is given
//! to start it with. Nothing here follows a program that moved: the path is
//! part of the person's yes.

use super::*;
use crate::account_settings::hook_files::{plain_path, Own};
use luna_window::account_hooks::{CLAUDE_EVENTS, CODEX_EVENTS};
use luna_window::shared_hooks::Command;

/// Claude Code's `args` came with this version. One before it would start the
/// interpreter alone, with the event as its program.
const CLAUDE_ARGS: &str = "2.1.139";
const NO_POWERSHELL: &str = "no PowerShell found";

/// Where programs are looked for.
pub(super) struct Machine {
    path: Vec<PathBuf>,
    /// What stands in for `PATH` where it has nothing: the programs' folders.
    install: Vec<PathBuf>,
    windows: bool,
    /// The Claude Code that the next session starts, as recorded.
    claude: Option<String>,
}

impl Machine {
    pub fn here() -> Self {
        let path = std::env::var_os("PATH").map(|path| std::env::split_paths(&path).collect()).unwrap_or_default();
        let install =
            ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"].into_iter().filter(|_| cfg!(windows)).filter_map(std::env::var_os);
        let claude = crate::cli::current_version(Provider::Claude);
        // The live suite's executables have no managed copy, and so no record.
        #[cfg(test)]
        let claude = claude.or_else(|| {
            let out = std::process::Command::new(crate::cli::live_cli(Provider::Claude)?).arg("--version").output().ok()?;
            Some(String::from_utf8(out.stdout).ok()?.split_whitespace().next()?.to_owned())
        });
        let mut machine = Self::with(path, cfg!(windows), claude);
        machine.install = install.map(PathBuf::from).collect();
        machine
    }

    pub fn with(path: Vec<PathBuf>, windows: bool, claude: Option<String>) -> Self {
        let local = |dir: &PathBuf| dir.to_str().is_some_and(|d| crate::boundary::absolute(d).is_ok() && !crate::boundary::on_a_share(d));
        let (store, path): (Vec<_>, Vec<_>) = path.into_iter().filter(local).partition(|dir| of_the_store(dir));
        // Windows keeps a `python` there that only opens the Store.
        Self { path: path.into_iter().chain(store).collect(), install: Vec::new(), windows, claude }
    }

    /// The interpreter as this machine has it now.
    pub fn find(&self, interpreter: Interpreter) -> Option<String> {
        let found = match interpreter {
            Interpreter::Bash | Interpreter::Sh if self.windows => self.of_git(&format!("{}.exe", interpreter.name())),
            Interpreter::Python if !self.windows => self.on_path("python3").or_else(|| self.on_path("python")),
            Interpreter::Pwsh => self.on_path("pwsh").or_else(|| self.installed(r"PowerShell\7\pwsh.exe")),
            Interpreter::Powershell => self.on_path("powershell").or_else(|| self.windows_powershell()),
            other => self.on_path(other.name()),
        };
        found?.into_os_string().into_string().ok()
    }

    fn on_path(&self, name: &str) -> Option<PathBuf> {
        let name = if self.windows { format!("{name}.exe") } else { name.into() };
        self.path.iter().map(|dir| dir.join(&name)).find(|file| runs(file))
    }

    fn installed(&self, below: &str) -> Option<PathBuf> {
        self.install.iter().map(|dir| dir.join(below)).find(|file| runs(file))
    }

    fn windows_powershell(&self) -> Option<PathBuf> {
        let system = std::env::var_os("SystemRoot").filter(|_| self.windows)?;
        Some(Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")).filter(|file| runs(file))
    }

    /// Git's shell, as Claude Code finds it: Git does not put it on `PATH`, and
    /// the `bash.exe` that is there may be WSL's, which has other paths.
    fn of_git(&self, name: &str) -> Option<PathBuf> {
        let gits = self.path.iter().filter(|dir| runs(&dir.join("git.exe")));
        let beside = |dir: &Path| Some(dir.join("bin").join(name)).filter(|file| runs(file));
        gits.flat_map(|dir| dir.ancestors().take(4))
            .find_map(beside)
            .or_else(|| self.installed(&format!(r"Git\bin\{name}")))
            .or_else(|| self.installed(&format!(r"Programs\Git\bin\{name}")))
    }

    /// Whether Codex runs its hooks in PowerShell. It looks for `pwsh` and then
    /// for `powershell`, each on `PATH` and at one fixed place, and takes `cmd`
    /// where there is neither (0.180.0 `shell_detect.rs`).
    fn codex_has_powershell(&self) -> bool {
        self.windows
            && (self.on_path("pwsh").is_some()
                || self.on_path("powershell").is_some()
                || [r"C:\Program Files\PowerShell\7\pwsh.exe", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"]
                    .iter()
                    .any(|file| runs(Path::new(file))))
    }

    /// The entry for one CLI's accounts, or why they get none, whatever else
    /// this PC has.
    pub fn own(&self, provider: Provider, version: &Version, program: &str, script: &Path) -> Result<Own, String> {
        let form = &version.form;
        let events: &[&str] = match provider {
            Provider::Claude => &CLAUDE_EVENTS,
            Provider::Codex => &CODEX_EVENTS,
        };
        if !events.contains(&form.event.as_str()) {
            return Err(format!("{} has no {} event", label(provider), form.event));
        }
        let script = script.to_str().ok_or("Luna's data folder has a name that is not text")?;
        let slashed = |path: &str| if self.windows { path.replace('\\', "/") } else { path.to_owned() };
        let (program, script) = (slashed(program), slashed(script));
        for path in [&program, &script] {
            if !plain_path(path) {
                return Err(format!("{path} has a character in it that a shell would act on"));
            }
        }
        let (command, args) = match provider {
            Provider::Claude => (program, Some(version.flags.iter().cloned().chain([script]).collect())),
            Provider::Codex => {
                let flags: String = version.flags.iter().map(|flag| format!(" {flag}")).collect();
                let line = format!("\"{program}\"{flags} \"{script}\"");
                match self.windows {
                    false => (line, None),
                    // Of a script that ends with 2, PowerShell itself may end with 1.
                    true => (format!("& {line}; exit $LASTEXITCODE"), None),
                }
            }
        };
        Ok(Own { event: form.event.clone(), matcher: form.matcher.clone(), command, args, timeout: form.timeout })
    }

    /// Why this CLI could not run an entry: the one on record is too old.
    pub fn too_old(&self, provider: Provider) -> Option<String> {
        let old = provider == Provider::Claude && self.claude.as_deref().is_some_and(|v| crate::cli::version_cmp(v, CLAUDE_ARGS).is_lt());
        old.then(|| format!("it takes Claude Code {CLAUDE_ARGS} or later"))
    }

    /// What is not found now, so that nothing new is written for this CLI. It
    /// proves nothing: what is there stays, and no guard comes out for a moment
    /// without a version on record, or a `PATH` that has no PowerShell.
    pub fn missing(&self, provider: Provider) -> Option<String> {
        match provider {
            Provider::Claude if self.claude.is_none() => {
                Some(format!("it takes Claude Code {CLAUDE_ARGS} or later, and Luna has none on record"))
            }
            Provider::Codex if self.windows && !self.codex_has_powershell() => Some(NO_POWERSHELL.into()),
            _ => None,
        }
    }

    /// The command is shown with what stands in its way today: once that is
    /// gone, the entry is written without another look.
    pub fn command(&self, provider: Provider, version: &Version, program: &str, script: &Path) -> Command {
        match self.own(provider, version, program, script) {
            Ok(own) => Command {
                words: std::iter::once(own.command).chain(own.args.unwrap_or_default()).collect(),
                problem: self.too_old(provider).or_else(|| self.missing(provider)),
            },
            Err(why) => Command { words: Vec::new(), problem: Some(why) },
        }
    }
}

pub(super) fn label(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Codex => "Codex",
    }
}

fn of_the_store(dir: &Path) -> bool {
    dir.components().any(|part| part.as_os_str().eq_ignore_ascii_case("WindowsApps"))
}

/// Whether there is a file that may run. An app alias of the Store, which
/// cannot be opened, is one too.
pub(super) fn runs(file: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        file.is_file() || std::fs::symlink_metadata(file).is_ok_and(|m| crate::boundary::is_link(&m) && !m.is_dir())
    }
}
