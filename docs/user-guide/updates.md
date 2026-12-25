# Updates

## Luna

- On startup Luna checks `latest.json` from GitHub Releases. A release found there
  lights a chip in the status bar and waits to be clicked, rather than putting up
  a modal over whatever is mid-turn. Nothing installs without that click.
- A release whose Rust side is the same as the running core's restarts only the
  window: sessions keep running in the core and the new window picks them up.
- Any other release stops them: the dialog lists them, and once the installer is
  downloaded every one is asked to quit, each with its exit hooks; the chats
  resume from their transcripts afterwards, a Claude Code chat in the worktree
  it ran in, kept with everything in it. That holds from the release after
  0.23.0 on: the update from 0.23.0 or earlier is still run by the old Luna,
  which quits Claude Code with its keys, and Claude Code 2.1.332 then removes
  a worktree git sees as clean, worktrees nested in it included. Before that
  update, give each such worktree a change git sees: a new file at its root
  that git does not ignore (`keep-me.txt`), a changed file or a commit.
  Claude Code then asks, and the old Luna's answer keeps the worktree with
  everything in it. While Claude Code is removing a deleted chat's worktree,
  or a chat just deleted is still quitting, an update is refused before it
  stops anything, naming the chat: install it once the notice is gone. Text typed into a chat but
  not sent is lost with the CLI that held it: send it or copy it first.
  Background helpers' turns are stopped too, and on Windows what their turns left running (a shell, a
  watcher, a build) is ended, so the updated Luna replaces the old core at
  once; on Linux and macOS Luna ends what it finds of them through its keeper,
  and one it cannot be sure it ended stays unknown. From the moment the stop begins until the updated Luna takes over,
  nothing new starts: a chat opened then says "Luna is updating", text sent
  to a helper waits (the updated Luna tells its sender it was not
  delivered), and Luna keeps its notices and messages waiting too. You can
  still type in a chat. If the install fails, everything can start again
  at once, and a setup that stops part way starts Luna again once its
  window is closed, or says to start it. If the PC restarts first, open the same Luna again. Releases
  offer only a Windows setup to the desktop updater. The separate Linux core
  is for Docker environments, not a Linux desktop update. Only
  a session that would not stop in time has the updated Luna ask before it
  restarts the core. Updating from 0.19, the old
  version does the stopping, and it may ask once when a helper left something
  running.
- On Windows, start Luna and Setup normally. An elevated Luna refuses to
  begin the update before any sessions are stopped. Setup also refuses
  an elevated launch. An administrator account without a filtered token,
  such as with UAC turned off or the default built-in Administrator,
  cannot install this way. Use a standard Windows account, or restore
  [UAC Admin Approval Mode](https://learn.microsoft.com/windows/security/application-security/application-control/user-account-control/settings-and-configuration)
  and restart Windows before signing in to an account with a filtered token.
- On a fresh Windows install, Setup offers `%LOCALAPPDATA%\Luna`. Updates and
  reinstalls check the recorded install folder, the Windows uninstall entry,
  and the previous default, `%LOCALAPPDATA%\rm-luna`. Setup picks the first
  folder reached without links or junctions that contains both install
  executables, identifies itself as Luna, and matches the recorded uninstall
  version if that entry exists. An entry that names the folder is enough where
  the uninstaller is lost or the versions differ. With no Luna installed,
  Setup goes back to the folder the last one was uninstalled from if its data
  is still there, and makes that folder private to you again. A folder passed
  with `/D=` takes precedence.
- If Setup finds unrelated files or leftovers from Luna 0.20 or earlier,
  **Install** stays disabled on the folder page until you choose a usable
  folder. Passive Setup (`/P`) skips that page and stops with a dialog
  explaining the refusal. Silent Setup (`/S`) exits with code 2 and
  reports the reason to the caller's console if it can attach.
- The updater installs into the folder Luna was installed in, where it keeps its
  data. Only the installed Luna updates itself: a copy run from another folder
  says where the installed one is, and one with no install on Windows' record
  asks you to run the new version's setup, both before anything is downloaded
  or stopped. From 0.20 its installer never puts an older Luna over a newer
  one: such an update stops with a message instead. A
  release candidate counts as older than its release, and an earlier
  candidate (rc.1) as older than a later one (rc.2). A setup that cannot
  write all of Luna's files (another program holds one), or Windows' record
  of the install, stops with a message saying so and does not start Luna
  again: close what holds the files and run it again.
- The update's setup is downloaded into the `updates` folder in Luna's data
  folder, with a small record beside it that Luna put it there. Luna
  deletes the setups earlier updates left there, and their records, as it
  starts, once they are an hour old; anything else in that folder stays,
  a setup you saved there yourself included.

### Docker environment cores

Luna uses the Linux x86-64 core from its own release for a Docker environment.
It verifies the signature before copying the executable into the guest and
checks the version and build again when the guest connects. If Luna cannot
verify that exact core, it does not substitute a different release or use
an unsigned download.

An update stops the sessions of This PC, not those in environments. While a
chat is open in an environment, the core from before the update stays, and a bar
at the top of the updated Luna says so. Choose **Restart the core** there:
chats in environments keep running, and Environments shows its list after it.
Then [update each environment](environments.md#updating). While Luna works on
an environment, the core does not restart, and the bar says so: let that finish
and press it again.

An update that changes the window alone keeps the core as well, with no bar.
If Environments then says that it needs this version of the core, finish your
sessions, choose **Quit** on **This PC**, then reopen Luna.
If you open a different build during an environment operation, Luna
leaves the busy core running. The version mismatch stays on screen after
the operation finishes. Close and reopen the window to check again.

An environment is updated apart from the app installer, with **Update** on its
page in [Environments](environments.md#updating). It uses the exact digest in
the verified image offer; where only the Linux core differs, it replaces that
and leaves the image at its digest. Connecting never updates anything. A build
without an environment image signing key does not offer an image update.

An update requires an idle guest. If a running guest cannot answer the
maintenance check, Luna will not assume it is idle. After a failed
replacement, Luna restores the original container when it can verify it.
If the engine is unavailable or the replacement cannot be identified, the
page offers **Finish the update**. An update keeps the projects and data
volumes, including the guest accounts, sign-ins, and Luna settings.

## Uninstalling Luna on Windows

The uninstaller removes the Luna it belongs to. Luna's entry in Installed apps,
the folder the next setup goes to and a pending start after a restart stay where
they name another copy.

Uninstall as the Windows user who installed Luna. Started as administrator, the
uninstaller refuses: it could not tell where Luna keeps its data. Where the
account has no other rights, as with UAC turned off, it removes only the Luna in
that account's own Installed apps.

If Luna's folder was moved and a link or junction left in its place, the
uninstaller removes nothing and says where the folder really is. Run
`uninstall.exe` there: it takes Luna's entry and shortcuts too.

Your chats, settings and logs stay in the install folder. **Delete old web view
data** removes only what Luna up to 0.19 kept for its web view. To get back to
the data, run the setup again: it goes to the folder the last setup went to, or
choose the folder if Luna has been in another one since. The setup makes the
folder and everything in it private to you again, and refuses, naming the first
one, if a file in it cannot be. What a link or junction in it leads to keeps its
permissions. After 0.31 or earlier was uninstalled with "Delete the
application data" ticked, the setup does not know the folder again: install to
an empty one and copy the data over.

A Luna that cannot write its own folder keeps its data in
`%LOCALAPPDATA%\rm-luna`, which other copies may use too. Each notes its folder
there, in `used-by.txt`, when it starts, and an uninstall takes its own line out.
Unless that file names the Luna being
uninstalled and no other, or if a Luna is installed there or a link leads
there, the uninstaller leaves the folder as it is and tells you so: a Luna core
running from it keeps running with its sessions, and Luna's G-SYNC profile in
NVIDIA's settings stays, as do shared hooks that run from there. That is also so after an update from 0.31 or earlier
until the new Luna has been started once. If no other Luna uses the folder and
you do not need the chats and settings in it, restart Windows, then delete it
yourself. A Luna installed in that very folder, the default before 0.31, treats
it as its own unless the file names another copy.

This does not protect a copy of 0.31 or earlier that keeps its data there: it
leaves no line in the file. Uninstalling a newer copy that does can then stop
the older one's core, with its sessions, and remove its program files there; the
chats and settings stay. The older copy's own uninstaller does not look whose
the folder or the entry is either. Update such a copy, and start it once, before
you uninstall any.

The uninstaller deletes nothing through a link or junction. What it leaves in
place, such as a file still in use, it names at the end.

If accounts still have [shared hooks](library.md#shared-hooks) from Luna's
library, or ones you kept as an account's own, the uninstaller says so before it
closes or removes anything. The hooks stay in the accounts and go on running,
and their scripts stay in Luna's data folder, `library-hooks`. To stop them,
choose **Cancel**, take them out of your accounts in Library and uninstall
again. If you delete that folder later, the hooks fail. Where the data folder
may be another Luna's too, so may the hooks, and the uninstaller says that
instead. A silent uninstall does not ask.

If a helper left a windowed program running, Luna may keep a copy of its
core executable open until that work ends. The uninstaller leaves the
job keeper and the surviving programs running. It removes the core
copies it can and names the ones it could not: delete them once the programs
have ended, or after a restart.

## Switching from 0.20

Do not install 0.21 with 0.20's update chip: 0.20 stops your sessions
before it runs the setup, and the setup then refuses. Switch by hand, as
below.

0.21 introduced `rm-luna.exe`, the registry key `HKCU\Software\rm.luna`,
and the uninstall entry `rm.luna`. It does not update 0.20 in place, and its
setup refuses to install while 0.20 is installed. If you did click the
chip, the setup stops with a message and changes nothing; start 0.20 again
from the Start menu to get your sessions back. To switch, with `$old` the
folder 0.20 is installed in (Settings, Apps, Installed apps, Luna shows it),
`$data` the folder 0.20 kept its data in, and `$backup` a folder of your
choice that only you can open (in your user folder, not on a shared
drive):

`$data` is `$old` itself, unless 0.20 could not write there. In that case
it used `%LOCALAPPDATA%\luna`, the same folder as today's default on a
case-insensitive Windows file system. It holds `luna.log`.

1. Quit Luna (the tray's **Quit**), which ends its chats and helpers. Nothing
   of it should still run: `Get-Process | Where-Object { $_.Path -like
   "$old\*" -or $_.Path -like "$data\*" }` shows nothing.
2. Back up its data files, their permissions with them (`/SEC`: the chats
   and the tokens in `hooks` and `mcp` stay yours alone rather than taking
   the backup folder's). Each item left out is named by its full path, so
   that only the one at the top goes, not a folder or file of that name
   deeper down (a library skill's `scripts\core`, say):
   `robocopy $data $backup /E /SEC /XD "$data\claude-cli" "$data\codex-cli" "$data\updates" "$data\core" "$data\webview" /XF "$data\luna.exe" "$data\uninstall.exe" "$data\THIRD-PARTY-NOTICES.txt"`.
   Delete the backup once 0.21 runs with your data.
3. Uninstall 0.20 (Installed apps, Luna, **Uninstall**), leaving "Delete
   the application data" unticked. It removes `luna.exe`, `uninstall.exe`,
   `THIRD-PARTY-NOTICES.txt`, the `core` folder, the Start-menu and desktop
   shortcuts and its uninstall entry, and leaves every data file in `$data`.
   A pinned taskbar item goes with the shortcut; pin 0.21 again later.
   `HKCU\Software\luna\Luna` (where 0.20 was installed) stays; it is no
   longer read, and you may delete it.
4. Move the old folder aside, for example `Rename-Item $old Luna-0.20`: the
   0.21 setup refuses a folder that holds files of another install.
5. Install 0.21 or later with its setup, `rm-luna_<version>_x64-setup.exe`.
   To keep Luna where it was, choose `$old` as the folder. If the folder
   you want still contains 0.20's data, choose an empty folder for the
   new install. On the last page untick **Run Luna**, or quit it from the
   tray before the next step.
6. Copy the data files back from where they are now (`$moved`, the folder
   step 4 made, or `$data` where that was `%LOCALAPPDATA%\luna`) into the new
   Luna's data folder (its install folder, or `%LOCALAPPDATA%\rm-luna` if
   Luna cannot write there):
   `robocopy $moved <new folder> /E /SEC /XD "$moved\core" "$moved\updates" "$moved\webview" /XF "$moved\luna.exe" "$moved\uninstall.exe" "$moved\THIRD-PARTY-NOTICES.txt" "$moved\luna.run" "$moved\luna.core.run" "$moved\update-stop.json" "$moved\nvidia-profile.json" "$moved\nvidia-setting.json"`.
   This carries your settings, window state, chats and helpers, the library
   and its record, the logs and the downloaded CLIs; the lock files come
   too, which is harmless: they are empty and locked only while open. Left
   out: the running markers and the `core` folder, which name the old exe
   or the core's old pipe, what 0.20 stopped its sessions for an update
   with, and the two NVIDIA records, whose profile and setting
   0.20's uninstall already undid (a stale one could make 0.21 report its
   profile gone instead of making one).
7. Start Luna from the Start menu. Its log (`luna.log`) shows
   `starting luna 0.21`; where an NVIDIA driver is present and Luna made
   its profile, also `G-SYNC turned off for Luna in its own NVIDIA profile`.
8. Once the library has run its first pass (at the start), look in `plugins\cache\luna` in each Codex account folder.
   0.21 lays the library's folder skills out under `plugins\cache\rm-luna`
   and takes the skill copies it had put under `luna` out; what it leaves
   there, the manifests under `.codex-plugin` and the empty folders, is no
   longer used: delete those, and keep anything you put there yourself.
9. When all is well, delete the old folder and the backup.

## The CLIs

Luna carries its own copies of `claude` and `codex` and keeps them current, so
nothing depends on a global install.

- Each CLI is kept at its newest release. Luna asks the CLI's own release
  channel as its window starts and every six hours while the window runs (or
  when you click **Check** for that CLI, or **Check all**, in Settings → Updates); a newer version installs into `<data>/claude-cli/versions/<ver>/` or
  `<data>/codex-cli/versions/<ver>/` beside the old one. A download is checked
  whole before it counts, so one cut short (Luna closed, the PC off) is simply
  fetched again on the next check.
- On a fresh install Luna downloads both CLIs as it first starts. A chat
  opened before its CLI is in says it is waiting for the download, with how
  far it has got, and starts by itself once the CLI is there. If the download
  fails, the chat says why and offers **Retry**. A helper spawned meanwhile
  waits for the download too, ten minutes at most, and is refused with the
  reason if it fails.
- Each Luna release names the oldest version of each CLI it runs. Nothing
  older is downloaded, used or gone back to, and Luna never steps down from
  the version it runs, even if the release channel goes back to an older one.
  Only a Luna update raises that oldest version, when an older one is found
  unsafe. When it rises past the CLI you have, no chat or helper starts on it
  (the start says why) until the next check installs a newer one, which it
  does at once.
- Before a new version is used, Luna runs it once offline to see that it
  still knows every flag Luna passes it (and, for Codex, takes the hooks Luna
  gives it). One that answers wrong is not used, and not tried again while it
  is the newest release. One that could not be run to its end (a virus scanner
  still holding the fresh download, say) is simply asked again at the next
  check.
- The version before is always kept, and so is any version a session still
  runs on; older ones go once nothing runs them. Running sessions keep the
  version they started with; new ones start on the current one.
- The first three sessions on a new version are watched. If two of them fail
  soon after starting, Luna goes back to the version before on its own, says
  so in a desktop notice, and does not take the failed version again while it
  is the newest release; a newer one installs as usual. With no
  version before to go back to (or one Luna cannot vouch for: older than the
  oldest it runs, or its files no longer matching their checksums), the
  notice says so and the version stays. If Luna is closed after the failures
  were counted but before it went back, it goes back as it next starts. A
  session you or Luna stopped does not count, nor one that never started, nor
  one that ended on something that was not the CLI's fault: a worktree asked
  for outside a git repository, a sign-in missing or expired, a usage limit,
  or the network or the provider's service failing, each known by the error
  the CLI ended on (for a chat, the last line it printed); the next session
  is watched in its place. If the version gone back to fails its first
  sessions too, Luna stays on it: the failures were then not the version's.
- **Back to** (and the version) in Settings → Updates does the same on your word: it
  goes back to the version before and does not take
  the version it left again while that is the newest release; the next
  different release installs as usual. It checks what the automatic rollback
  checks and refuses, saying why, when nothing is kept to go back to or that
  version is older than the oldest this Luna runs, was turned away, or has
  files that no longer match their checksums, or when the version it was to
  leave is not the one now current (a check installed a newer one since you
  looked). Running sessions keep their version.
- What Luna keeps of this (which version is current, the one before, the
  versions it turned away) is one file in each CLI's folder. If it is lost or
  damaged, Luna takes up again the newest installed version whose files still
  match their checksums; which versions it had turned away is lost with it,
  so such a version may be tried once more.
- Luna 0.19's **Known-good** and **Latest** channels, **Use**, **Mark bad**,
  **Mark good** and the rest are gone. What they left on disk is read in and removed at the first
  check; a version marked bad then stays skipped while it is the newest
  release, and the watch over the first sessions of the version you had is not
  carried over, so nothing rolls back from it.
- While Luna runs as administrator it does not update the CLIs: the check
  before a new version is used would run it with administrator rights.
- Claude Code comes as a bare exe from the official release bucket, verified
  against its manifest's sha256, and the manifest against Anthropic's release
  signing key, which Luna carries. Codex comes from GitHub Releases
  (`openai/codex`, tag `rust-v<ver>`) as the package tarball, verified against
  the release's checksums, with the helpers its Windows sandbox needs. On
  Windows both are also held to their publisher's signature: a download whose
  program files (`.exe` and `.dll`) are not signed by "Anthropic, PBC" (Claude
  Code) or "OpenAI OpCo, LLC" (Codex; a runtime DLL it bundles may carry
  Microsoft's, and its bundled `rg.exe` ships unsigned and is checked only
  against the release's checksum) is refused and never becomes current.
- Claude Code sessions run with `DISABLE_AUTOUPDATER=1` and Codex sessions with
  `-c check_for_update_on_startup=false`, passed to every chat and helper turn
  and never written into an account, so Luna is the only thing that moves
  either binary. Codex sign-in runs `codex login` on **This PC** and
  `codex login --device-auth` inside a Docker environment.

### The CLIs of a Docker environment

Each [environment](environments.md) has copies of `claude` and `codex` of its
own, apart from those of This PC and of every other environment. All of the
above holds for them too: an environment checks for new versions as it starts
and every six hours while it runs, and keeps the version before.

- **To see them**, open **Menu → Settings → Updates**. Under **Claude Code** and
  under **Codex** there is a line for This PC and one for each environment, with
  the version it runs, those it keeps and those it skips.
- **Check** on an environment's line looks for a new version there and installs
  it there. If it has no working copy yet, the button says **Try again**. **Check
  all** covers This PC and every environment that is up.
- **Back to** on an environment's line goes back there alone, once you confirm.
  It is there only while that environment keeps a version from before: a new
  environment has just the newest, until its first update.
- **Chats and helpers running there** go on with the version they started with,
  through a check and through **Back to**. The next ones to start in that
  environment take the version it has then. Nothing changes for chats on This
  PC or in another environment.
- **A stopped environment**, or one Luna has no contact with, shows the reason
  instead of its versions, with **Start** or **Open**. If it stops while the page is
  open, its line changes to that within seconds. What you went back from there
  stays skipped after a restart.

## Where to see versions

Open **Menu → Settings → Updates** for Luna's version and last check, the
start time and restart of what runs your sessions, and each CLI's versions in
each place, with a version Luna skips and why. The page's first sentence says
what waits for you, if anything does. The status bar speaks up only while there is news: an
update on offer, a download running, a failure worth a retry, or a new CLI version whose
first sessions failed with nothing to go back to.
