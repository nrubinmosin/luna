# Docker environments

An environment is a Linux box of its own in Docker, with its own Claude Code
and Codex, its own accounts and its own projects. Chats in it run beside those
on **This PC**.

Environments are offered on supported builds for Windows x64. They need Docker
Desktop installed for all users in Program Files, with Linux containers on
Docker VMM or WSL 2. Luna does not use a per-user Docker Desktop
installation. Release builds do not offer environments until Luna ships a
verified baseline for the production image channel.

Open **Menu → Environments** in the title bar. On the left is the list, each
environment with a line on how it stands. On the right is the page of the one
you chose: a sentence that says how it is, what you can do about it, and what
is in it. In a narrow window the list and the page take turns, and **List**
leads back. Esc and the close button close an open menu first, then the panel.

Other screens lead here: **Open** in New chat, Accounts and Library for an
environment in trouble, and **Open in Environments** in the sidebar. New chat
waits as you left it and is back when you close the panel.

## Making one

Click **New environment…**, give it a name and choose **Create**. With none
yet, the panel asks for the name itself. A name has small letters a to z,
digits and hyphens, and starts with a letter.

The page shows the steps: the image is downloaded, the environment is made, and
it starts. The first download is large and may take several minutes; it has up
to an hour. **Cancel the download** stops it while it runs. You can close the
panel meanwhile, and Luna sends a notice when the environment is ready.

If it does not work out, the page says why. Where nothing of it is left,
**Try again** makes it under the same name, and **Take off the list** lets go
of it. One that is **only half made** goes on with **Try again** too.

An environment starts without accounts. **Add account…** opens Accounts there.

## What an environment holds

Each environment keeps its own sign-ins and account settings in its home
volume and its projects in a separate volume. While it runs, its page shows:

- **Accounts**, with those that are not signed in. **Open Accounts** leads to
  them.
- **Claude Code and Codex**, the versions it has. They are updated apart from
  those on This PC, in Settings under **Updates**
  ([how](updates.md#the-clis-of-a-docker-environment)).
- **Folders Codex trusts**, which you change in Settings under **Trusted
  folders**.
- **Settings and Library from This PC**: whether the shared settings and the
  Library arrived, and what did not.

The shared Library has an editable copy in every environment. Changes from an
environment reach This PC after you accept them in
[Library Review](library.md#edits-from-docker-environments). Edit an
environment's local skill rules in Library, under **Folders** on the skill's
page, by choosing a folder in its `~/projects` directory. When you rename a
This PC account, Luna names the environments whose own folder rules may need
review. Use
[Copy from another account in Accounts](accounts.md#copy-settings-from-another-account) for
a one-time copy of Claude Code or Codex settings.

A container that a chat starts in an environment keeps the last 3 files of
10 MB of its output, so older lines of `docker logs` are gone after about
30 MB. A container or a Compose file can ask for less with the `json-file`
driver and its options `max-size` (such as `10m`) and `max-file` (such as `3`).
Other log options, and drivers that send the output elsewhere, such as `syslog`,
are refused. If it asks for more than 30 MB in all, for
more than 10 files or for no limit, it gets the 3 files of 10 MB, and Docker
prints a warning that says so. Write output you want to keep to a file in
`~/projects`. Containers made before this limit keep the settings they have
until you create them again.

**Folders of This PC it may read** and **Docker networks it may join** list
what you allowed it. You can take that back however the environment stands,
also when it cannot be used or removed. See [Docker commands in an
environment](settings.md#docker-commands-in-an-environment).

## Starting, stopping and the terminal

Luna connects to running environments by itself. A stopped one stays stopped
until you choose **Start** here, in the sidebar, in Accounts, in Library or in
[New chat](chats.md#creating-a-chat). **Start** starts the container and checks
the core in it without switching windows. A start takes up to a minute.
It goes by how the environment is now, also when you stopped it in Docker
Desktop meanwhile.

**Stop…** closes its terminals, with all that was started in them, and deletes
nothing. It works only while no chat is open in the environment, whether of
Claude Code or Codex. An idle chat counts too, as its CLI may still have work of
its own: end each with `/exit`. Let sign-ins, helpers and pending removals
finish. A helper that waits between turns does not count. If the core in it
exited normally, Luna can check the container and stop it without reopening
your chats. If the check fails, Luna leaves the container running. The same
check applies to **Update** and **Remove**.

On Windows x64, **Open terminal** opens a login shell as `agent` in
`~/projects` in the running environment. Luna verifies the recorded container
again when you click. It uses Windows Terminal when available and opens a
console window otherwise. **Stop**, **Remove** and **Update** close open
environment terminals and the work launched from them. End any unrelated process
named in a refusal before trying the action again. What stands in quotes in such
a message, a program's name or a reason, is what the environment says, not Luna.
Outside processes can block
these actions, except an `ssh-agent`: it ends with the container, and the keys
loaded in it are gone. Luna's idle status, power checks, and **Quit** follow Luna's
sessions, helpers, removals, and pending starts.

When Luna starts, it checks running containers and starts missing cores in them
so helpers can resume. One that exits normally stays down until needed or
until the next time Luna starts. After tray **Quit**, even a fresh Luna waits
until you choose **Connect again** or **Start** for an environment that
confirmed its exit. After an unexpected loss Luna tries one start by itself.
Luna connects to a replacement container automatically.

## Updating

When there is something newer for an environment, the list says **update
ready** and its page has **Update…**. An update replaces the container. It
keeps the home and projects volumes, with account sign-ins, trusted folders and
transferred files; tools you installed outside the home folder are gone after
it. End its open chats, idle ones too, and let sign-ins, helpers and pending
removals finish first: an update does not close them for you. A stopped
environment can be updated as it is, and runs after the update.

There is one **Update**, whatever is newer: the environment's image, or only
the core in it, as after you updated Luna or went back to an earlier version.
An environment whose core is of another version cannot be used from this window
until it is updated; the page says so, and what runs in it goes on. Chats left
open in it hold the update, and this window cannot open them to end them: stop
the environment's container in Docker Desktop, which ends what runs in it, then
choose **Update…**, which stays on its page while it is stopped. It runs after
the update, with its chats still in the list.
Where Luna has found no update for it yet, **Check again** looks for one.
An environment with a core from 0.32.0 or earlier does not name an `ssh-agent`
that holds it. End the agent there (`pkill -x ssh-agent`), or stop the container
in Docker Desktop, which ends everything that runs in it, and update it once;
later updates do not need that.

Replacing the container ends the connection on purpose. The page and the
sidebar say **Updating…** meanwhile, then **Connecting…** for up to a minute
while the core starts. If it is still not connected then, its page says how it
stands. An update's download has five minutes, and an update waits up to 30
seconds for an environment that is in other use, then reports it as busy.

After an update Luna removes the image the environment was made of before, unless
something may still need it: another environment, any container on that Docker,
stopped ones too, or an environment of another Luna it cannot tell about.
luna.log says which. Luna looks at a kept one again every few hours and removes it
once nothing needs it.

If something interrupts an update, the page says that it **broke off halfway**
and has **Finish the update**. The environment can be used again after that.
Its accounts and projects are safe. If another container has the name the update
needs, remove or rename that container in Docker Desktop first; then **Finish the
update** goes on. **Forget…** is under **More**, for when you do not want to.

Luna looks for updates once each time you open the panel. If that is refused
because another environment is being made or updated, **Check again** asks
once that is done.

## Removing and forgetting

**Remove…**, under **More**, permanently deletes the environment's containers
and volumes with its accounts, projects and Luna data, and its chat list and
unsaved editor text on this PC. It names the Docker volume and cannot be undone. The shared image
stays. Luna first saves the environment's pending Library edits on This PC for
your review. If that fails, the removal stops: repair it and try again, or tick
**Remove it without saving its Library edits**. While Luna is still writing the
Library there, it says so and removes nothing: try again in a moment. A removal
that broke off says so, and **Finish removing…** goes on with it; where Luna can no longer tell
that what is left is its own, the page has **Forget…** instead. If the
container was deleted in Docker Desktop, **Remove…** is still there when Luna
verifies the remaining volume and confirms the container is gone.

**Forget…** takes an environment off Luna's list and deletes its chat list
and unsaved editor text here. What it has in Docker stays, and the question names it. Luna cannot take
it back in. Luna offers this where it may not remove the environment itself:

- What Docker has under its name is not what Luna made, and the engine confirms
  that the container and any replacement are stopped or gone. One that runs or
  is paused stays on the list. An update or a removal that broke off can be
  let go of so too.
- It is in another Docker engine than the one that answers now. Luna cannot
  check whether anything runs there.
- Docker does not answer, and Luna has no record that anything of the
  environment was made.

## When something is wrong

The page says what is wrong in one sentence, with the reason under it, and its
first button is what helps. The list marks such an environment with **!**.

| The page says | What to do |
| --- | --- |
| it runs, but Luna has no contact with it | Luna keeps trying by itself. **Connect again** tries now, and starts a missing core in a running container. It never updates one. A Luna of this very version that refused the window, or is not the one expected there, is told so under the sentence, and is not tried again by itself. |
| it runs another version of Luna | **Update…**. If chats are open in it, stop its container in Docker Desktop first ([why](#updating)). |
| it did not start | **Try again**; the reason is under the sentence |
| it cannot be used now, and the line over the panel says that Docker Desktop does not answer | Start Docker Desktop. The environments stay listed, and Luna looks again by itself; **Check now** looks at once. |
| it starts and stops again and again | Look at its log in Docker Desktop, then **Check again** |
| it was made by an older version of Luna | Copy what you want to keep out of it, **Remove…** it, and make it again. One that runs can be stopped first. |
| part of it is missing in Docker | It cannot be used as it is: **Remove…** or **Forget…**, whichever is offered |
| what Docker has for it is not what Luna made | Luna touches nothing it cannot tell is its own. **Forget…** leaves Docker as it is. |

While Docker Desktop starts, the panel says that it does not answer yet. A
check that still finds no engine after 30 seconds says so and is repeated at
longer and longer waits. Each environment is checked on its own, so one that
takes long does not hold up the others.

Luna can check an older core that crashed without starting helpers. Signs of
unfinished sessions or unexpected processes still prevent an update, a stop and
a removal.

You can close the panel or use another environment while Luna works. A notice
tells you when something you started has ended, and the page keeps the last
result. A stop or a removal that failed is kept until it succeeds or you try
again. One refused because work still runs goes from the page once that work
has ended, the environment has stopped, Docker stops answering, or you ask for
something else. Luna does not see a sign-in or a process of your own end, so
after a refusal for one of those, end it and try again.

## What This PC sends

Before resuming work, each environment checks the settings it receives from
**This PC**. Changes to helper limits, delegate compaction, blocked agent
accounts, copy-on-select and shared library choices also reach running
environments. Account locations, trust, folder paths and power settings stay
local.

**This PC** owns what it sends. In an environment's `settings.json`
(`/home/agent/.luna/settings.json`), these are overwritten by every delivery,
so change them on **This PC**:

- `agentBlockedAccounts`, `maxHelpers`, `delegateAutoCompactTokens` and
  `copyOnSelect`
- in `library`: `skills` (which accounts get each skill), `instructions`,
  `noInstructions`, `audience` and `runsOn`
- `keepAwake`, which is always off in an environment

The rest stays as the environment has it, its folder rules
(`library.folders`), `accountsRoot` and `codexTrustedRoots` among them.
Nothing written by hand is combined with what **This PC** sends: a skill
placed in the environment's own `library.skills` is removed, or takes This
PC's accounts. When a delivery drops or changes a value set in the
environment, its log (`/home/agent/.luna/luna.log`) gets one line naming the
settings and entries, such as `library.skills "deploy"`, without their
values. A change made on **This PC** writes no such line. `keepAwake` is not
reported.
