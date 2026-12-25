# Changelog

All notable changes to Luna are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/) (pre-1.0: a minor version may change
behavior). Releases before this file existed are summarized per minor version
from the git tags; `git log v<a>..v<b>` has the detail.

## [Unreleased]

## [0.32.0] - 2026-12-26

Library, New chat, Accounts and Settings are laid out anew, and Docker
environments have a page of their own under **Menu → Environments**: each
page opens with a sentence on how things stand and what you can do. Library
shows the hooks of all your accounts and lays shared ones out to the accounts
you tick, once you have approved what they run. A chat that ends on a question
to you shows as waiting and notifies. Chats can read Luna's settings and
propose changes; whatever gives anybody more waits for your click. After the
update, open **Menu → Environments** and press **Update** on each environment.
If a bar at the top asks for it, **Restart the core** first: chats in
environments keep running.

### Added

- An account's page in Accounts lists the folders where a Claude Code account
  works without asking, and takes one back with **Remove**. It says where Claude
  Code still trusts a folder through another one.
- An account's page lists its hooks, and **Add…** opens the form of a new one.
- Accounts shows the accounts of This PC and of every Docker environment at
  once, each with a line on how it stands.
- A held Docker request can be answered by the keyboard, as a helper's request
  can: the arrows, Page Up, Page Down, Home and End scroll it, Tab goes round
  the buttons, and Enter or Space presses the one with the ring.
- Docker environments have a panel of their own, under **Menu → Environments**:
  a list with a line on how each one stands, and a page that says in one
  sentence how it is, what it holds and what you can do.
- Settings shows each environment's Claude Code and Codex versions, and checks,
  updates and rolls them back there too.
- The sidebar and Accounts lead to the page of an environment in trouble, and
  Accounts and Library start a stopped one.
- File paths in Docker chats are links now, as in chats on This PC: hold
  **Ctrl** (**Cmd** on macOS) and click one to read the file in Luna, with
  line numbers, rendered Markdown, Find and Reload. The file is read inside
  the environment.
- Library shows the hooks of all your accounts, on This PC and in environments.
  A hook that does the same on several accounts is one entry, and you edit or
  remove each account's copy by itself. A file that cannot be read says so.
- **Check a session** in Library answers what a chat, lead or helper gets on an
  account, in a folder and in a place, and why. Each answer leads to where
  you change it.
- Library says when Codex does not start with an account's `config.toml`, so that
  neither its hooks nor anything else reaches a session.
- For an account just added in an environment Library says that its copies are
  being laid out, and shows them once they are there.
- **N to fix** in Library gathers what does not work as you chose, with a way to
  each.
- When a helper needs your approval, or a chat asks to change Luna's settings,
  you can answer by the keyboard: the arrows, Page Up, Page Down, Home and End
  scroll the request, Tab goes round the buttons, and Enter or Space presses the
  one with the ring. These keys work once you have pressed none for half a second,
  so what you were typing for a chat when the request came up allows nothing.
- New chat says in one sentence what the chat will be: its folder, account,
  model and effort, and what it may do without asking you.
- New chat works from the keyboard. Tab goes round its controls with a
  visible ring, Up and Down go through its lists, Enter is for the control
  with the ring, and Esc closes an open list before the page.
- New chat shows how much of its limit each account has used, and says when an
  account is not signed in or has used up a limit.
- New chat says when the model in your settings is not in the CLI's list, so
  the CLI may refuse it or run another, and names the model Codex may offer
  in place of one it is about to retire.
- When a chat asks for settings that would give anybody more, Luna shows you
  the whole list under **Change Luna's settings?**, with what it is now, what it
  would be and who gets it. **Allow all changes** opens once you have seen the
  end of the list. If changes you allowed could not be made, a notice says so.
- A session that reads a system text you changed in the Library gets Luna's own
  text with it where the two differ, so you can ask a chat what differs or to bring yours up to date.
- A chat on This PC that may look up how Luna is set can tell you which folders
  are marked as trusted on a Claude Code account. It has to ask for one account by
  name, one that helpers and leads may use; taking the trust back stays with you,
  in **Accounts**.
- Settings has a page **This PC**: whether it stays awake while sessions work,
  also in Power, and the folders of the accounts and the library, which can
  still be changed in Accounts and in Library.
- **Check all** under **Settings → Updates** looks for new versions of Luna and
  of each CLI in every place, and installs the CLIs' new versions as **Check**
  does.
- Settings names the accounts helpers may not use, and the folders that keep
  how a new chat starts.
- A chat on This PC with Luna tools can look up how Luna is set when you ask
  it: which accounts get a skill, how many helpers you allow, which CLI version
  runs. It can also change some of it: keep the PC awake, copy on
  select, when helpers shorten a conversation, how many helpers a chat may have,
  which accounts helpers may use, and who gets a skill. What gives anybody more
  asks you first, as one list with one click. Each change is in Luna's log.
  **Settings → Helpers → Let chats read and change Luna's settings** turns it
  off, for chats already open too.
- Library: a shared hook goes to accounts in Docker environments too, each ticked
  on its own, also while the environment is stopped. The page says that it runs
  there only once the environment itself does. An environment has to be updated
  first.
- Shared hooks: keep a hook and its script in the library once and tick the
  accounts of This PC that get it, for Claude Code and Codex alike (**Library →
  New → Shared hook…**). Nothing runs before you have seen the exact commands
  and the script to its end and let it run. Each edit asks again.
- **Share…** on a hook your accounts have already makes it a shared one, in the
  place of the equal hooks they have.
- The uninstaller asks before it removes anything while shared hooks are still
  in your accounts, since they go on running without Luna.
- A chat whose finished report ends on `AWAITING OPERATOR` or `QUESTIONS: 1`
  (or more) shows as waiting for you, in the list, its pane and the status bar,
  with a notification, and Ctrl+Shift+W goes to it. A chat that works on with a
  question open stays working, with the number of questions beside it. Your
  next message ends it, or **Clear question** in the chat's menu. It keeps
  neither the PC awake nor "off when done" waiting. **Settings → New chats**
  holds the texts and turns it off.

### Changed

- Accounts is a list and a page for each account, in place of one long page of
  cards. The page starts with a sentence on how the account stands and the
  button that state calls for.
- **Add account…** asks for the CLI, the place and the name in a window of its
  own and shows which folder Luna makes.
- Where things went: **Agents may spawn sessions on this account** is **Helpers
  and leads may use it**, and **Clear block** is **Let them use the name**, under
  **Names without an account**. **Edit settings** is **Edit…**, **Paste from...**
  is **Copy from another account**, **Sync now** is **Copy now** and **Copy on
  every start** is **Copy at every start**. **Change...** and **Default** of the
  accounts folder are in **Accounts folder** in the title bar, and both ask
  first.
- When a rename concerns Library rules or the switch for helpers, the answers
  are **Give them to the new name** and **Leave them with the old one**.
- The buttons that allow a held Docker request become available half a second
  after it comes up, and for a long one only when you have scrolled to its end.
- Luna removes the replaced, rejected and superseded Library versions it keeps in
  `library-conflicts`, `Review batch` folders among them, 30 days after the edit was
  decided, and names each in luna.log. Those already there have 30 days from the
  update. Days without Luna running may not count. An edit still waiting in Review keeps what it needs.
- Updating a Docker environment removes the image it was made of before, unless
  another environment or container may still need it. Luna looks at a kept one again
  every few hours.
- The user guide says how to copy a long command from a chat as one line: drag
  without Shift, and the CLI joins the rows it wrapped. When you copy several
  rows with Shift+drag, the pane now says they are copied as drawn and names
  the plain drag.
- **Stop**, **Update** and **Remove** of a Docker environment say that an open
  chat keeps them from working even when it is idle, and how to end it.
- Where an environment runs another version of Luna, so that this window cannot
  open its chats to end them, Luna says to stop its container in Docker Desktop
  before the update.
- A Docker environment's log now names each shared setting and entry, such as a
  skill's accounts, that was set in the environment and that settings from This
  PC replaced.
- Environments moved out of **Settings → General**. Settings keeps the folders
  Codex trusts in each and its CLI versions.
- An environment has one **Update**. It takes the place of **Update** and
  **Refresh**; **Finish the update** is what **Recover** was, and **Connect
  again** what **Attach** was.
- **Open** in New chat leads to the environment's page. New chat waits as you
  left it and is back when you close the panel, also after a look at Accounts.
- The folders and Docker networks an environment may use can be taken back
  however it stands, also after a removal broke off.
- Making an environment that failed can be tried again or taken off the list.
- On Windows, a copy of Luna that is not the installed one no longer updates
  the installed one: it says which folder that is in, before it downloads or
  stops anything.
- On Windows the uninstaller refuses to run as administrator, unless the
  account has no other rights (UAC off) and installed that Luna itself, and
  names what it leaves in place. Its box now says what it deletes, old web view
  data, and that chats, settings and logs stay.
- An update on Windows whose setup stops part way starts Luna again.
- Where Luna's folder has become a link or junction, the uninstaller removes
  nothing and says in which folder to run it.
- Buttons, capsules, badges, fields, checkboxes, switches, meters, menus and
  scrollbars now look as designed: crisper shadows and gloss, sizes and
  spacing that match, and a blue ring round what the keyboard is on.
- An action inside a line of text, such as **Show source** in the Library or
  **Open** in a chat's properties, is an underlined link.
- What only names a kind, a scope or a role is a quiet tag. Color on a badge or a
  pill tells a state, or which provider an account or a chat belongs to.
- A chat's properties have a button that copies the account's name.
- A resting chat's dot is a hollow ring.
- Settings has more room between its rows and a fine line that separates them.
- Library has one page for each skill and instructions file. A sentence at the
  top says who gets it, and boxes for accounts, sessions, places and folders
  under it change that. It replaces Placement, Files and System texts.
- A click on an account's box changes that account alone. A dash in a box means
  the account was chosen but does not get the item, with the reason beside it.
- **New** in Library asks for accounts, sessions and places before it creates
  the item.
- **Open in Library** on an account's page leads to that account's hooks.
- **Copy now** in Accounts asks first: it names the accounts that lose their
  settings and the one whose settings they get, what goes with them and what
  each account keeps, and says that it cannot be undone. The page said that a
  Codex account keeps its own hooks; those in `config.toml` are replaced.
- **Remove** of a project folder in Library asks when the folder has choices,
  and says how many skills lose theirs.
- **Delete** of a chat is red, as the other deletions are.
- When the Library waits for a yes before it takes copies out or replaces them,
  it says which skills and instructions, and in which accounts.
- Library Review shows the change itself first: the files an edit touches, then
  each change of a file by itself, with the lines around it. Sizes and SHA-256 appear only for a file with no
  text to show, or not in UTF-8. Review says in plain words where an edit was
  made, who made it and who asks for what, and why **Accept** or **Reject** is
  dim.
- Accounts and Library say "copy" where they still said "sync", and every hook
  event of both CLIs has plain words beside its name.
- Where Luna says that a file of This PC has to be corrected, a button opens
  that file.
- New chat has a new layout. The model, the effort and the permissions are
  always in view, also before you choose a folder. Permissions, Codex's
  sandbox and its approval settings are lists that say what each value means.
- Choosing a stopped environment in New chat no longer starts it. Its page has
  **Start**, and **Open** where it is in trouble.
- **Keep for** a folder keeps the one box beside it, not both.
- New chat lists folders by their own name, with where they are beside it.
- **Create** in New chat is now **Start chat**.
- New chat names the model a chat runs on when your settings files name none,
  such as **Default · Opus 5.6**, and lights the effort that model starts on.
  Both used to read **not set**. Luna still passes only what you pick.
- What Luna writes to a file for a session (a long message, a helper's answer,
  what a tool's answer has no room for) is in a folder of that session's own.
  Luna lets a Claude Code session read that folder without a prompt; any other
  file is up to the session's permission mode. A conversation begun before this
  change can also still open the files written until then, whoever they were
  for, until each is removed a week after it was written.
- Reading another session's messages gives the words of a long message it was
  sent, not the path of the file they are in.
- When typing gets no answer, `luna.log` says more about the wait: what ended it,
  what it waited for, whether the key reached the CLI's terminal, and how long
  Luna itself was not reading that terminal.
- **Library → Review** names what a changed skill can run or allow without
  asking, such as its allowed tools, and **Accept all** leaves such an edit for
  you to accept by itself. If the list of these does not fit in the window,
  **Accept** waits until you have scrolled to its end. A skill's page in the
  Library names the same.
- Sessions can no longer propose a skill's hooks or plugin files. You can still
  add them yourself, in the skill's folder. A proposal must also have front
  matter that Luna can read, and is told how to write it.
- When the settings of This PC cannot be written in an environment, its log says
  which step failed and why. A Docker command that runs out of time is named with
  its limit.
- Codex's trusted folders and the folders with Library rules of their own are no
  longer in the full list of settings a chat reads: it asks for them by name.
- What a chat reads of Luna's settings in one go is held to a size both CLIs take
  whole. It is told how much was left out.
- Settings is a list of six pages, each with a line on how its settings stand,
  in place of one long page. Each page starts with a sentence, and each setting
  says what it does, what its value means now and what Luna starts with.
- Where things went: **General** is **Window**, with **Window scale** as **Size
  of everything**, now a stepper, and **Play a sound** as **Sound with
  notifications**. **Chats** is **New chats**, with **Copy on select** as **Copy
  text as you select it**; **As the account has it** is **As set**. **Agents**
  is two pages: **Helpers**, with **Helpers per chat** as **Helpers at work in
  one chat** and **Delegates' auto-compaction** as **Shorten long
  conversations**, and **Trusted folders**, with **Trust hooks in trusted Codex
  folders** as **Run the hooks of these projects without review**.
- **Settings → Updates** says first what waits for you, and marks its line in
  the list. **Luna core** is **What runs your sessions**; **Roll back to** is
  **Back to**. Each CLI is named once, with a line for each place.
- **Restart** of what runs your sessions asks first, and says how many chats and
  helpers are working.
- The switch for Codex's hooks in **Settings → Trusted folders** also covers
  shared hooks on This PC: Codex runs the version you approved in Luna without a
  review of its own, in sessions Luna starts.
- Luna's window uses less of the processor while chats work: a chat that is not on
  the board no longer makes it draw, nor does output that changes nothing on
  screen, such as an animated window title. A pane whose text did not change is no
  longer laid out again when another one's does.

### Removed

- A chat list is now imported from Luna 0.6.31 or later only. Coming from an
  older version, first install Luna 0.31.0 over it with its installer and
  start it once, which imports the list, then update; do not go through a
  release from 0.6.32 to 0.19 on the way, or the old list is not read.

### Fixed

- Deleting the account whose settings the others copy clears that choice: a new
  account of the same name would have been copied over them. In a Docker
  environment the choice now follows a rename, as on This PC.
- When the accounts folder cannot be opened, Accounts says so, with **Try
  again**, where it kept reading.
- While Luna's settings cannot be read, Accounts and a chat waiting to start
  give that as the reason, where they waited for the list of accounts.
- A helper's request you allowed stays up until its answer is in, so an error is
  always told. It and a Docker request to remember say so when no answer comes
  within ten seconds.
- Ctrl+N no longer replaces a Docker request that is being saved.
- A chat no longer stays blank after you switch back to its board or its pane
  is attached again, in a Docker environment above all, and on macOS and
  Linux too. Luna now waits until the CLI has seen the new size before it
  sets the old one back, also for a pane that was attached before it was
  first drawn. If no full repaint comes, `luna.log` says so.
- The Environments panel says why a **Stop** was refused in plain words, and
  only for as long as it holds: the message goes once the work has ended, the
  environment has stopped, Docker is down or you ask for something else.
- While Docker Desktop does not answer, the panel says so once, over the list,
  without the output of Docker's command line.
- What Luna remembers of a chat, helper, environment or window that is gone goes
  with it, so a core left running for weeks does not grow. Removing or forgetting
  an environment also deletes the unsaved Library and account settings text kept
  for it.
- A helper stopped mid-turn is deleted after 72 hours idle, across restarts of
  Luna, where it used to stay until someone deleted it. A send goes on with it as
  before, and one spawned with `autoDelete: false` still stays.
- Of the Linux cores downloaded for Docker environments, only the current version's
  stays on disk. Instruction folders a crash left behind are removed.
- On Windows, a Claude Code chat on This PC whose theme is `auto` starts in
  Luna's light or dark and changes with it while it runs. Luna keeps one small
  file for it in the account's folder, `themes/luna.json`. `/theme` lists it as
  **Luna**, and any other theme you pick there still wins.
- New chat goes by Claude Code's own rule for whether a folder is trusted: it
  names the folder above, or the main checkout of a worktree, that Claude Code
  trusts it through, where it offered to trust the folder again. Where Luna
  cannot be sure, it says so rather than that Claude Code will ask.
- **Trust it on** an account works for a folder reached through a junction or a
  symlink, or on a drive written with a small letter: Claude Code asked all the
  same.
- Luna no longer changes the last digit of some numbers in `.claude.json` when
  it writes a setting there.
- Luna approves a Codex project hook that sets `onFailure`,
  `includeWorkspaceRoots`, or `additionalContextLimit` on an MCP tool, so Codex
  no longer skips it. An account's list of hooks says whether Codex waits for
  your review of one.
- Luna approves a Codex project hook that calls an MCP tool with a whole number
  in its `input`. Codex used to skip it.
- When something in a hooks file keeps Codex from loading it, Luna names the
  field that has a wrong value or is there twice.
- Shift+drag in a chat on Windows no longer runs two separate lines into one
  after the pane was resized.
- **Start** works on an environment that was stopped in Docker Desktop, instead
  of saying that the environment changed. This holds wherever Start is offered.
- An environment's update that is undone no longer ends half recorded because
  Luna or another program was reading the list of environments at that moment.
- **Finish the update** works on an environment that refused to stop for the
  update and still runs.
- The message of a failed environment update no longer has a doubled period.
- In Settings → Updates, **Go back** did nothing and did not say so when the
  environment it was asked about had stopped, or Luna's connection to it had
  been lost or made anew. The question now says which it was, or what else is
  being done with the environment or that it needs an update, and that nothing
  was changed.
- In a Codex chat in a Docker environment, Ctrl+C after selecting with the
  mouse copies the selection to your clipboard, as it does in Claude Code.
- In a Claude Code or Codex chat in a Docker environment, moving the pointer
  between selecting and Ctrl+C no longer stops the copy.
- Ctrl+Shift+C and Ctrl+Insert clear the selection they copied, as Ctrl+C
  does, so that the next Ctrl+C goes to the CLI.
- Session Properties shows the Copy on select a chat was started with.
- A file open in the viewer can be reloaded after Luna's core restarts, and
  the viewer says that it no longer sees later changes. A reload that fails
  keeps the text and says why.
- Uninstalling Luna on Windows no longer touches another copy: its sessions,
  its data in `%LOCALAPPDATA%\rm-luna`, its entry in Installed apps and the
  folder its next update goes to all stay. Where the uninstaller cannot tell
  whose that data is, it leaves it and says so. A copy of 0.31 or earlier that
  shares that data folder is not recognized: update and start it first.
- Setup reinstalls over the data an earlier uninstall kept, where it was,
  rather than refuse the folder or start empty in another one, also with the
  uninstaller's box ticked and after Luna moved to another folder. It also
  repairs an install whose uninstaller is missing.
- Neither the setup nor the uninstaller follows a junction inside Luna's folder:
  deleting and setting permissions stay within it. A file Setup cannot make
  private is named, and nothing is installed over it.
- Empty checkboxes, switches that are off, text fields and drop-down menus have a
  thin line round them, so they are easy to see in both themes.
- The name of a chosen row in a list is easier to read against its blue.
- Words on gray buttons in the dark theme, and on the chosen one of a row of
  choices, are easier to read. So are those on a blue or a red button under the
  pointer, and how full a chat's context is, in a pane's bar.
- Status dots are easy to see in the light theme.
- A name an agent chose stands out from Luna's own words in the dialog that asks
  you to allow something.
- Meters in the light theme are easier to see against their track.
- Dots, switches and radio buttons no longer have a square shadow.
- What went wrong is told in the text's color with a red dot before it: red words
  were hard to read in both themes.
- A click on a button in the Library no longer leaves a square behind it.
- A long account name stays inside its pill in a chat's properties.
- Library no longer reads "Nowhere" for a skill that only a folder in an
  environment gives. It names the folder and the environment, and says when an
  environment cannot be asked.
- In the dark theme Library's preview no longer has white cells, nor its source
  bright blue headings.
- The row picked in Library shows the ring round what the keyboard is on.
- Library says at once when Luna's own settings cannot be read, instead of
  showing that nobody gets anything and offering to take the copies out.
- The log no longer reports a slow key when a dialog lay over the chat or
  Luna's window was not in front.
- On Windows, a slow key's record in the log says how long Enter, an arrow or a
  shortcut waited for a busy window (`window_queue_ms`), which it left out.
- In Library Review a file's name with a long gap in it could look like a line of
  Luna's.
- When an environment waits for a yes before it takes copies out, Review names
  the account of each and leaves out copies that stay.
- The status bar counts every question, as the list of chats does. It left out
  the questions of chats counted as waiting.
- Examples in empty fields looked like typed values; they are dim now. The tick
  in Accounts' paste review is a checkbox like the others.
- Enter in the folder browser of an environment goes to the folder you typed
  instead of making a chat.
- The folders in New chat stay in alphabetical order. Clicking one no longer
  moves it to the top of the list.
- The rules Luna gives Claude Code for its own folders also hold where the data
  folder is reached through a link or has `*`, `[` or `]` in its path.
- While Luna's settings cannot be read, Settings says so and shows no values,
  where it showed the defaults or kept reading. A setting that could not be read
  can be tried again.
- A change of **Stay awake while sessions work** that could not be kept says why,
  in Settings and in Power.
- An empty box that takes no click can be seen in the dark theme.
- After Library, Settings, Accounts or a chat's properties closes, the keyboard
  goes back to the terminal it was in: Ctrl+N, Ctrl+- and the other keys work at
  once, with no click on a pane first. A dialog closed over a panel gives the
  keyboard back to the panel.
- A chat's state has the same color in the chat list, the status bar, a pane's
  title bar and a chat's properties: green working, yellow waiting for you, aqua
  background, a hollow ring idle.
- The model, effort, account, context and helper counts in a pane's title bar are
  cut short only when the bar has no room for them.
- A chat whose CLI starts by asking you something, such as Codex's review of hooks,
  either CLI's folder trust, a sign-in or Claude Code's report of a broken settings
  file, is shown as waiting for you, not as working. A Codex chat ready for its
  first prompt is shown as idle.
- A message an agent sends to a chat whose CLI starts by asking you something is
  held until you have answered, and no longer typed into the question. The same
  goes for Luna's notices.
- A message to a Claude Code chat that had an editor open no longer waits for good
  when the chat's empty prompt shows a hint Luna did not know, such as "Once
  fixed, send a message".
- An agent gets every answer of Luna's tools whole. Codex cut a long one in the
  middle, so a helper's report could lose a part of itself unnoticed. Now none
  is longer than both CLIs take, and one that would be says how much is left
  and how to read on, or names a file with all of it. That goes for a Library
  text over 60,000 bytes too, which an agent could not read before.
- When Luna's settings file cannot be read as Luna starts, no chat or helper
  starts and no account is offered until it can be. Before, Luna went on with
  its defaults: helpers could run on accounts closed to them, more of them than
  allowed, with skills kept from them. A line across the top of the board says
  what is wrong with the file, with **Open the file** and **Try again**, and work
  starts by itself once the file is repaired. If the damaged file is moved away
  or deleted, Luna asks before it goes on with its defaults, after a restart too,
  and a file that goes while Luna runs no longer resets the settings.
- A message an agent sends to a chat whose CLI has only just come up, or a notice
  from Luna, no longer stays unsent in the prompt when the CLI misses the Enter
  after it: Luna presses it again, as it does for any idle chat.
- Luna presses Enter a second time only while its own message still stands in the
  prompt, never into a dialog or a draft that came up meanwhile.
- An agent whose message a chat took without a turn being seen to begin is told so
  (`taken`), and has no reason to send it twice.
- **Update** is offered on a stopped environment also where only Luna's part in
  it is older, as after an update of Luna. Before, it went away once the
  environment was stopped, as its page had advised.
- After an update with a chat open in an environment, the bar at the top says
  how many sessions of This PC run in the older core and that its restart ends
  no chat in an environment. Environments says that its list comes once the core
  is restarted, instead of "Reading the environments…".
- **Restart the core** in that bar says why the core did not stop, as while Luna
  works on an environment. Before, the click seemed to do nothing.
- An environment's page no longer sends you to Docker Desktop where Docker is
  known not to be at fault, says so where a container is paused or port 2375 is
  exposed, and one you stopped is not said to have failed to start.
- A new Claude Code version is no longer rolled back because its first sessions
  ended on a refused sign-in (401) or a rate limit (429).
- A skill you take from an account, a role or a folder is hidden from sessions
  at once, also while its copies still wait in the accounts for your
  confirmation or could not be removed. Until now such a copy could show in
  sessions it had been hidden from before.

### Security

- Luna no longer approves a Codex project hook that has a field Luna does not
  know. The helper's result names the field, and you can review the hook in
  Codex. The account's list says that such a hook needs a review.
- In a folder that others on the PC can write to, the folders Luna makes for its
  Library, the CLIs it downloads and its notes for sessions are private from the
  moment they are made. They were so only from the next start of Luna's core.

## [0.31.0] - 2026-12-23

The Library says where each skill and instructions file runs, on This PC, in
environments or both, and accepts waiting edits in one step. Accounts lists
and edits an account's hooks. New chat shows each CLI's settings as its own
files have them, and Luna passes only what you pick: where no file sets a
mode or an effort, the CLI's own default now applies. A helper gets no more
rights than the session above it without your yes. After the update, press
**Update** or **Refresh** on each environment in Settings: its part of these
changes reaches it only then.

### Added

- **Hooks** on an account's card in Accounts lists the account's own Claude Code
  or Codex hooks and lets you add, edit and remove them. A change rewrites only
  that hook and keeps the rest of the file, comments included. A command whose
  script no longer exists is marked. Codex hooks say when Codex needs you to
  review them, when it does not load their file, and before a change what it does
  to each hook that takes another place.
- Ctrl+G in a chat on This PC opens the prompt in the editor from Settings,
  or in Notepad on Windows if none is set. Codex could not do this before.
  An editor that does not wait by itself needs its flag for it, as in
  `code --wait`.
- Sessions in Docker environments receive an explanation of how work there
  differs from This PC and which Host-read folders the environment can use.
  A current guest gets the environment text and facts before restoring
  helpers or opening its first chat. A resumed Codex thread can keep its
  previous instructions until compaction.
- When a helper needs more rights than the sessions above it can give (see
  Security below), Luna asks you by itself. A dialog shows all that your yes
  covers and how long it holds, who asks and for which helper, with **Deny**,
  a button to allow and the time left. It comes up over a popover; over a
  dialog you are working in, a line says that it waits. A desktop notification
  comes with it, for This PC also while Luna's window is closed. After two
  minutes without an answer the request is denied, and the session that asked
  is told why.
- Each skill and instructions file in Library has **Runs on**: This PC,
  Environments, or both, which is where everything you have starts. The place
  comes before accounts, folders and roles, so you can give all accounts one
  instructions file on This PC and another in Docker environments. Choose a
  file for one place beside one for both, and the one for both is still used in
  the other place. The lists show **This PC only** and **Environments only**,
  and Placement says where a file doesn't run in place of its reach. After
  going back to an older Luna, set the places again.
- **Session preview** in Library has **Place**: see what a session gets on
  This PC or in any of your environments. It also lists what is left out
  because it runs elsewhere, and the environment system text.
- Library Review has **Accept all…**: one confirmation accepts every edit
  that needs no look of its own, lists each item's files as Add, Update or
  Delete, and says which items stay in Review and why. Luna saves the
  previous versions in a folder of the batch's own under `library-conflicts`
  first, accepts nothing if Review or the reach changed since the list was
  shown, and on a failure stops and names the edits it accepted.
- A write to the library that was cut short no longer costs an item its
  copies in the accounts: Luna finishes it or puts the previous version back
  before it lays anything out. If it can do neither, layout pauses, and
  Library names the item, the reason and the way out, with **Try again**.
- The main window's status bar shows **Review N** while Library edits wait
  on This PC, and Luna sends one desktop notification when they have waited
  30 seconds with Luna in the background.

### Changed

- The warning that a sync can replace a child account's settings now also shows
  while the child is still the same as its parent, in Edit settings too.
- Luna passes an effort only when you chose one, or when a settings file or the
  catalog names one for the model. For a Claude model named by an alias such as
  `opus` it passes none unless you chose one. Otherwise Claude Code and Codex
  pick their own. Before, chats and helpers got `high`.
- An effort you or a helper's spawn chose is passed as given, and the CLI says
  whether it takes it. Before, Luna refused or changed one its list did not have.
- New chat shows model, effort and modes as the CLI's own settings files have
  them, under the CLI's names (`permissions.defaultMode`, `approval_policy`,
  `approvals_reviewer`, `sandbox_mode`), with the file or **not set**. Luna
  passes only what you pick. A new chat where no file sets a mode now runs in
  the CLI's own default instead of one Luna passes.
- A model you pick is passed by its full id, so the chat stays on that version.
  To follow a family, set its alias in Claude Code's settings.
- Codex's approvals reviewer and its sandbox are picked separately.
  `auto-review` and `read-only-net`, which were Luna's words, are gone. Chats
  saved with them run as before. An agent that passes them is told what to
  pass instead: `approvalsReviewer` and `networkEnabled` are new in
  `luna_session_spawn`.
- A Codex helper that names a model and no effort keeps the effort its config
  sets, instead of the model's own default.
- **Retry with danger-full-access** says which approval goes with it.
- Luna no longer checks a helper's model against a list before it starts: its
  CLI answers for it.
- `luna_account_get` lists models by full id, and gives null for a setting no
  file sets.
- Settings stays usable during Docker environment work. Reopen the window to
  see a create or update that the core still owns.
- First-time environment downloads show their phase, allow cancellation, and
  have up to an hour to finish.
- Codex helpers started without a mode, where no setting names one, run in
  `on-request` with `workspace-write`, and their approvals go to the session
  above them. They used to run in Auto-review.
- Buttons that cannot be pressed are gray in both themes, whatever they are
  for, with a label that can be read. The main ones used to stay blue.
- A chat has 32 places for its helpers at work by default, up from 16.
  A value you set in Settings stays as it is.
- Fresh Windows installs default to `%LOCALAPPDATA%\Luna`. Updates and
  reinstalls can recover the previous folder from the uninstall entry or
  the old default when the main record is missing or points to a deleted
  folder.
- Windows Setup checks for an occupied folder on the directory page so
  you can choose a different folder before installing. Silent Setup
  reports folder refusals to the caller's console when available.
- Library Placement shows which repositories it finds inside a folder, indents
  nested folders, and lets you move repository skill settings up to a shared
  project folder in one step.
- Library Placement lists each Docker environment's folders and lets you edit
  their skill settings using that environment's accounts and folder browser.
- Widening keeps a working Codex copy until its replacement is ready and
  keeps the original listing if preparation fails. Folder skills follow
  linked Git worktrees. Guest placement stays within `~/projects`, and
  skill renames carry folder rules to attached environments.
- A listed folder that does not answer when a session starts still keeps its
  excluded skills out, and gives none until it answers. Submodules and other
  repositories inside a linked worktree follow the project's folder too.
- Docker environments no longer receive a Library item that runs only on
  This PC, and an environment's edit in Review cannot delete, rename or
  replace one. **Accept all** leaves edits of one for you to review.
- Accepting an environment's deletion in Library Review also clears the
  item's placement, as deleting it on This PC does.
- Sessions no longer see a copy of a deleted or renamed skill while removing
  it waits for your confirmation.
- Library Review opens inside the Library window, in place of the tabs,
  with the pending items listed beside the one being read.
- Settings shows whether G-SYNC is off for Luna and offers **Turn off** where
  Luna can change the NVIDIA profile.
- Uninstall leaves shared NVIDIA profiles untouched. The NVIDIA Control
  Panel can change the setting again.
- On Windows, **Open in editor** uses Notepad for local files when the editor
  setting is blank or cannot be read privately.
- The chat list no longer shows a yellow usage strip under each target; the
  status bar keeps the usage meters.

### Removed

- The frosted title bar option and Windows backdrop effect.

### Fixed

- After a Claude Code update, Luna asks again which models an account has, and
  a chat or a helper on a name such as `opus` no longer runs at the effort saved
  for the model the name stood for before the update.
- One model in a form Luna does not know no longer hides the CLI's whole
  model list.
- Claude Code ignores `auto` and `bypassPermissions` in a project's own
  settings. New chat, `luna_account_get` and helpers now do too.
- The model and effort of managed settings are shown, for Claude Code its
  drop-ins included.
- Holding Ctrl (Cmd on macOS) in a terminal underlines path-like text and
  local file hyperlinks. Ordinary words no longer appear as file links.
- Ctrl+Z and Ctrl+Shift+Z use the verified typing undo shortcut in Linux
  and macOS chats, preventing accidental suspension.
- Ctrl+G pressed while a chat asks a question no longer keeps another agent
  from answering that question until it is closed.
- Luna presses no Ctrl+S on a Claude Code draft that may be on its way into
  the editor.
- New chat shows the mode Claude Code goes by where a settings file names one
  that does not exist: the one of the file below it.
- Copying text in a focused Docker chat puts the selection on the desktop
  clipboard when the CLI sends it immediately after your copy gesture.
  Guest output can substitute text during that window. The pane shows the
  counts and a clipped first line of what reached the clipboard.
- In a Docker environment, `docker pull`, `docker run` and Compose accept an
  image pinned by digest, such as `name:tag@sha256:...`, instead of refusing
  it as an invalid image name. The pull writes no tag, so the environment
  gains no claim on the tag in the name.
- Docker chats show no file links while holding Ctrl, since the file viewer
  can read only files on This PC.
- Environment chats, quick chats, helpers, and terminals expose the
  environment ID through `LUNA_DOCKER_ENVIRONMENT_ID`.
- Docker bind refusals identify the requested source and explain how to put
  temporary bind sources under projects.
- Docker chats paste short, readable paths for files and images copied into
  their environment.
- Short attachment paths use the original upload directory and file identities
  for publication, and cleanup survives guest device renumbering.
- Environment attachment copies expire after five days in both storage layouts.
- Interrupted attachment removal resumes on sweep, and damaged records no
  longer block pastes.
- Docker environments explain known unavailable Codex sandboxes up front.
  New chat disables unavailable options, and Quick Chat opens that dialog
  when its saved choice needs a sandbox. Settings Luna cannot resolve are
  left to Codex. Recognized namespace
  failures on create or resume leave the CLI version's rollback count
  alone and offer the window's explicit full-access retry.
- Starting a Docker environment no longer shows a red "Unable to verify guest
  control" for the first seconds, while its core is still coming up. If it
  does not answer within a minute, the error appears.
- Environments show progress during checks and a short startup grace.
  Persistent Docker startup failures show the probe error or recovery guidance.
- Successful host-read folder changes and network revocations no longer
  show an error in Settings.
- Host-read grants explain what containers can mount and why protected
  Windows folders are refused.
- Claude Code model catalogs keep their effort defaults and hints when they
  contain deprecated models. Disabled models stay out of the model picker.
- New chat highlights the folder it will use. When Luna needs you to pick
  a folder, New chat and Quick chat both wait for your choice.
- Pane menus show their last actions at the default window size. The
  environment's New folder form and Library review diff open in view on
  small windows.
- Luna keeps ordinary quit and restart messages out of its fault diagnostics
  and records confirmed Windows shutdown for its detached core.
- Docker environment polling avoids a redundant container lookup. Guest
  accounts reload when the link connects, and the log describes engine
  outages once when a guest is expected to run. An open attachment checks
  for guest faults after Docker returns.
- Slow settings saves distinguish lock acquisition from the write, and
  typing diagnostics identify time spent waiting for CLI output.
- Persistent guest attachment failures and interrupted helpers that stay
  stopped warn. A retryable attachment failure can take about 46 seconds
  to warn. The window allows up to 250 ms for the shutdown notice before
  reattaching. Control admission contention stays quiet for 60 seconds
  after a successful operation. Restart progress, including the automatic
  restart countdown, reports at INFO.
- A running Claude Code chat in an environment, or on This PC under Linux or
  macOS, with its theme set to auto, now changes its colors when Luna turns
  from light to dark or back, also when that happened while the chat was not
  on screen. Claude Code chats on This PC under Windows do not follow yet:
  Windows does not pass their question about the colors on to Luna.

- On a busy computer a helper's turn could end a moment too soon and lose the
  end of its answer. Luna no longer counts the time it spends on one part of
  the answer as silence from the CLI.

### Security

- An environment can no longer remove an image that This PC or another
  environment pinned by digest. Removing the environment's own tag of such
  an image used to delete the pin too. Remove these images from This PC.
- A session that does not run unrestricted can no longer give a helper more
  than it has. Starting a helper in `bypassPermissions`, or in the Codex
  sandbox `danger-full-access`, and allowing a helper's permission prompt now
  need a session that runs that way itself, or your yes. This holds at every
  level, and also when the mode comes from the account's or project's
  settings, or when Luna cannot read them. Denying a prompt needs nobody.
- An unrestricted helper is checked again at each turn. If the session above
  it no longer runs unrestricted, it goes on in its CLI's Auto. After a
  restart of Luna's core it does so only until its chat has come back
  unrestricted, and then has its own mode again. If its CLI says it runs
  unrestricted without that leave, its turn is ended with the reason.

## [0.30.3] - 2026-12-20

Containers in an environment can use tmpfs and named volumes nobody created
first, and refreshing an environment no longer flashes errors while all goes
well. After the update, press **Update** or **Refresh** on each environment in
Settings: the container changes reach it only then.

### Added

- Containers started in a Docker environment can keep folders in memory with
  `--tmpfs`, Compose's `tmpfs:` or `--mount type=tmpfs`.
- `docker run -v <name>:/path` in a Docker environment creates the named
  volume if it does not exist, as Docker does elsewhere.

### Fixed

- After Luna updates, a Docker environment whose core needs a Refresh now shows
  the Refresh or Update button by itself, without reopening Settings.
- Update, Refresh and Recover on a Docker environment wait up to 30 seconds
  for another operation on it instead of failing at once.
- Update, Refresh and Recover no longer show red errors for the connection
  they break on purpose. The environment says Updating, Refreshing or
  Recovering, then Connecting for up to a minute, and shows a real problem
  after that or when the operation fails.
- The message about a container setting refused in a Docker environment no
  longer names `LogConfig` beside the real one.

## [0.30.2] - 2026-12-19

Docker Compose projects come up in environments again, and a power cut no
longer costs Luna its settings or an environment its library record. After the
update, press **Update** or **Refresh** on each environment in Settings: the
Compose fixes reach it only then.

### Fixed

- A power cut no longer leaves Luna's settings, helpers, window preferences or
  library record as a file of zeros. An environment could lose its library
  record this way, and library changes then stopped reaching its accounts.
- Luna keeps a second copy of the library record and goes on from it when the
  first is damaged.
- Backups of edits the library writes over, and unsaved drafts in the
  editors, survive a power cut too.
- Docker Compose works in environments again. Containers on a project's own
  networks start, Compose's current version can create them, and a project
  with many volumes no longer fails with "proxy busy".
  A container created before the update that never started has to be
  recreated, for example with `docker compose up --force-recreate`.
- In an environment, `docker run` with a network or a named volume that does not
  exist says so and how to create it. Docker used to report a missing image.
- When an environment runs another version of Luna's core, its row in Settings
  names the button that replaces it, **Update** or **Refresh**. It used to
  ask for Refresh even when only Update was there.

## [0.30.1] - 2026-12-19

"Shut down when done" now goes by what each chat's CLI says is running, so
a process Claude Code keeps for itself no longer leaves the PC on all night.
Work you want the PC to wait for must run in the CLI's background, not
detached from it.

### Changed

- Only what a chat's CLI itself reports keeps the PC awake and an armed
  shutdown waiting: a turn, a background command, a subagent or a scheduled
  `/loop`. A process a command detached, such as `nohup npm run dev &`, no
  longer does, and neither does what a background helper's turns left behind.

### Fixed

- An armed shutdown no longer waits forever on a process Claude Code starts
  for its own use, such as its search server.

## [0.30.0] - 2026-12-18

Docker environments reach This PC only as far as you allow: they read the
Windows folders you list in Settings without asking, join a Docker network
the PC already runs once you approve it, and publish ports to loopback.
Git in an environment signs in through the GitHub CLI, and Ctrl+Backspace
deletes a word in every chat.

### Added

- Docker environments include Git LFS, and Git over HTTPS to GitHub uses the
  GitHub CLI's sign-in, so `gh auth login` is the only sign-in Git needs there.
- Each Docker environment has a host-read folder list in Settings. Read-only
  binds within granted Windows folders skip approval. You can remember
  eligible read-only requests directly in the approval dialog.
- Docker and Compose workloads can share the network of another container
  owned by the same environment when that container uses a non-host network
  namespace.
- An environment's container can join a user-defined This PC Docker
  bridge after approval. The review shows which services it can reach.
  Settings lists the remembered network grants and lets you revoke them.
  Names on a joined network carry the environment's prefix, and Compose
  can use an approved network as an external one.

### Changed

- Docker workloads in an environment publish to host loopback by default.
  Luna asks before publishing on another host address. Reach published
  services from the environment at `host.docker.internal:<port>`.

### Fixed

- Ctrl+Backspace deletes the previous word in chats in a Docker environment
  and on Linux and macOS, as it does on Windows.
- `docker volume rm -f` in an environment succeeds when the volume is
  missing or outside the environment.
- Luna tells Claude Code and Codex that every pane draws 24-bit color, so
  Claude Code in a Docker environment no longer falls back to a 256-color
  palette.

### Security

- Luna resolves Windows host bind paths before approval and blocks mounts
  that expose the user profile, Luna's data directory or CLI account folders.
- Writable Windows binds cannot overlap other host binds in Luna's
  environments. Docker start and restart requests recheck the original
  sources. Recreate containers whose host binds lack identity receipts.
- An incompatible sidecar stops serving Docker requests even when Luna
  cannot load its replacement.

## [0.29.0] - 2026-12-17

Docker environments are ready for everyday work: short `~/projects` paths,
Node, Go, Rust, Python and GitHub CLI inside, pasted screenshots and files,
and account settings you copy where you want them. Environments from 0.28
must be created again, so save your work from them before updating.

### Added

- Settings shows Codex trusted folders for This PC and each Docker environment.
  New environments trust `~/projects` by default.
- Running environments can open a terminal as `agent` on Windows.
- Docker environments include Node.js LTS, npm, pnpm, Python, pip, venv,
  uv, Go, Rust, GitHub CLI, C and C++ build tools, unzip, xz, SSH and mise.
  The agent's tool installs live in the environment's home volume.
- Paste a screenshot or copied files into a Docker chat, or drop files on
  its terminal. Luna copies them into the environment and pastes their paths.
  The terminal shows transfer progress and lets you cancel. You can keep
  typing, paste text or focus another pane while the transfer runs.
  Keys typed while Luna waits for the published paths follow the paste.
  Leaving the board cancels the transfer and shows a notice.
- Create a folder from the environment folder browser and start a chat in it.
- Chats with Luna tools and leads can read the Library and propose edits on
  This PC or in a Docker environment. Library Review shows who proposed
  the change and why, with the environment named for reported authors.
  A proposal reaches This PC only after you accept it.
- Paste selected Claude Code or Codex settings from an account on any
  connected target. Choose entries and review the exact changes before
  applying them. Luna masks values that may contain secrets.
- Luna records window freezes, slow typing and lost links in `luna.log`:
  when, how long, where the time went and how busy the PC was. These lines
  never hold typed text or terminal output.

### Changed

- **Environments created by Luna 0.28 cannot start in this version.** They
  stay in Settings for removal. Push or copy out the work you need before
  updating, then create a new environment.
- Chat menus show and copy both the Luna ID and the CLI session ID. The
  session ID item is disabled until its ID is known.
- Luna keeps sign-ins, settings, and projects across image updates and
  core refreshes in new Docker environments.
- Forget leaves Docker resources in place. On the original engine, Luna
  confirms the guest is stopped or absent before clearing its registration.
- Stop and Remove continue after Settings closes. The row shows progress
  and any failure, which also sends a notice.
- Environment paths use `~` in the window, with full paths available on hover
  and when copied. New chats in an environment start in `~/projects`.
- Account settings and parent sync are local to each target. Shared Luna
  settings and the Library still reach every environment.

### Fixed

- Docker approval prompts also open for environments with long names.
- Settings retries a failed environment status check and shows why actions
  are unavailable.

## [0.28.1] - 2026-12-17

Tab and Shift+Tab work in the terminal again: accept a Claude Code suggestion,
switch its mode, or queue a message in Codex. Luna also uses much less CPU
while chats are working.

### Fixed

- Tab and Shift+Tab reach Claude Code and Codex when the terminal has the
  keyboard, including on the first key in the peek.
- Shift+F6 takes you to Close from an Accounts sign-in terminal.
- Working chats show a steady green dot and no longer redraw the window
  continuously just to animate that dot.
- Typing and paging through terminal scrollback skip redraws when the screen
  stays the same.
- The Update panel opens without motion when Luna needs a choice about unsaved
  changes.

## [0.28.0] - 2026-12-16

Docker environments arrive: run Claude Code and Codex chats inside Linux
containers on Docker Desktop, side by side with chats on This PC in one
window. Codex 0.178.0's prompt is recognized again, and messages to Codex
chats no longer wait behind a draft that is not there.

### Added

- **Docker environments.** On Windows with Docker Desktop (VMM or WSL 2),
  create an environment in **Settings → Environments**. Each one runs its
  own Luna core in a container, with its own accounts, chats and work
  folder on Docker volumes. Luna connects to every running environment at
  start; start a stopped one from Settings, the sidebar or **New chat**.
  Settings offers a newer environment image when one is published and
  keeps the volumes and work when you update.
- Show chats from This PC and Docker environments side by side on one
  board. Each pane shows its target. New chat and Accounts follow the
  focused pane. Waiting and Ctrl+Shift+W cover all connected targets.
- Choose where to run a chat in **New chat**, with that target's own
  accounts, folders and models.
- Choose a connected target in Accounts to manage its sign-ins, limits
  and files. In an environment, Codex signs in with a link and a one-time
  code you open in your computer's browser. Before a rename, review the
  shared rules that use either name.
- Environments receive Luna's settings and the Claude Code and Codex
  settings parents from This PC. Settings shows which accounts are
  waiting, which failed and which options Luna skipped.
- Each environment has its own Library copy that agents there may edit.
  Review incoming changes on This PC and accept or reject each item; only
  your click accepts an edit, and Luna keeps the losing side of a conflict.

### Changed

- The sidebar groups chats by target and folder. Fold each target, see
  its connection and usage warnings, or start a stopped environment.
- Notifications and Docker questions name their target.
- Work in an environment keeps the PC awake and delays scheduled power
  actions. Tray Quit ends sessions in connected environments too and
  leaves the containers running.
- Codex chats and helpers trust new and edited project hooks on start and
  resume in trusted folders. Turn off **Trust hooks in trusted Codex
  folders** under **Settings → Agents** to review them again.

### Fixed

- Luna recognizes the Codex 0.178.0 prompt at Ultra effort and when Codex
  hides the lines around it. Messages and notices reach an empty prompt and
  still wait while you have a draft.
- Luna no longer holds back messages and helper reports after mistaking
  the footer below an empty Codex 0.177.4 prompt for a draft.
- On Windows, desktop apps started by a chat or helper no longer keep the
  PC awake or delay shutdown once the work ends.
- When a pane reconnects to a running chat, you can scroll back through
  earlier output Luna still holds.

### Security

- Sessions in an environment reach Docker only through Luna's filtering
  proxy. Binds outside the work tree, privileged or host options and host
  networking wait for your answer in Luna for up to ten minutes; other
  projects' containers and images are refused.
- Project files live on a separate volume from Luna's account data, so a
  work bind cannot reach signed-in accounts.

## [0.27.1] - 2026-12-14

Isolated Codex chats under a trusted root stop asking to review project
hooks, and Copy ID finds a chat for Luna's tools. The changes are listed
under 0.27.0, which was never published.

## [0.27.0] - 2026-12-14

Isolated Codex chats under a trusted root stop asking to review project
hooks, and Copy ID finds a chat for Luna's tools.

### Added

- Give another chat the ID from **Copy ID** to find or message a Claude
  Code or Codex chat. Luna's session search also takes the first eight or
  more characters and lists every chat that matches.

### Fixed

- Isolated Codex chats started under a Codex trusted root get the main
  checkout's hook approvals, so Codex no longer asks to review those
  hooks in every isolated chat, and keep them when the chat resumes in
  the same worktree. Outside a trusted root Codex asks as before.
- Codex helpers say why they skipped each project hook.

### Security

- Luna moves to serde_json 1.0.157, past two advisories in its JSON
  parser (RUSTSEC-2026-0649, RUSTSEC-2026-0650).

## [0.26.2] - 2026-12-04

Claude Code chats follow new output again, and the status bar counts
every chat and tells helpers apart from chats.

### Changed

- Claude Code chats follow new output again by default. If you set
  `autoScrollEnabled` in your Claude Code account settings, that choice applies.
- The status bar says “1 helper” or “N helpers” for running helpers.

### Fixed

- The status bar counts chats with background jobs after their turns end.
  Narrow windows hide the idle and background counts when they are zero.
- The waiting chat count acts like a button only when a chat is waiting.

## [0.26.1] - 2026-12-03

Every screen is redrawn to one design: Settings on one page, accounts
as usage pills, a chat list that folds away, compact pane headers, a
Library organized by account, and a viewer for files an agent points at.
The changes are listed under 0.26.0, which was never published.

### Fixed

- The release build compiles the Library's Overview and layout problems
  buttons. 0.26.0's build stopped on them, so 0.26.0 was never published.

## [0.26.0] - 2026-12-03

Every screen is redrawn to one design: Settings on one page, accounts
as usage pills, a chat list that folds away, compact pane headers, a
Library organized by account, and a viewer for files an agent points at.

### Added

- `luna_guide_get` has a `moving` topic: how to carry a chat's work to another
  account, its helpers and worktrees included, so a session can prepare the
  move without the user's guide.
- Edit a Claude Code account's settings.json or a Codex account's
  config.toml from Accounts. Luna checks and formats the file, keeps the
  latest unsaved edit, and asks before saving invalid text.
- Set an editor command in Settings to open files directly from the
  read-only file viewer.
- On Windows 11, turn on **Settings → General → Frosted title bar** to blur
  the desktop through the top bar. The rest of the window stays opaque.
- Skills and role-specific instructions support reaches such as
  `["all", "!claude/home"]` to cover every account except one.
- An older Luna treats selectors starting with `!` as matching nothing.
- Open Session Properties from a pane menu or a chat list row to inspect
  identity, launch settings, activity, MCP, and the library settings Luna
  applied. The launch command is redacted before the window receives it.
- Ctrl-click a terminal file path (Cmd-click on macOS) to open it in a
  read-only viewer with numbered source, line highlighting, rendered
  Markdown, Find, and a reload when the file changes on disk.

### Changed

- Accounts groups usage cards and shared settings by provider. Change
  the accounts folder from the same panel.
- Successful launch handovers, planned exits, routine core replacements, and
  event-loop recovery now appear as info in the Luna log.
- The window's controls are glossy Aqua gel in Gruvbox. Checkboxes,
  toggles and steppers are drawn, fields are sunken, the selected row is a
  full-width bar, and every scrolling area has an Aqua scrollbar. Windows
  and macOS follow the system's reduced-motion setting. The light theme is
  deeper, with a warm background and clearly shadowed buttons.
- Library groups placement by account scope with a session preview that
  explains each decision. Files and System texts have tabs of their own.
- Library shows automatic layout status and prompts separately for a paused
  removal or a replacement library folder.
- The Files editor has Source, Split, and Preview modes. Placement controls
  support keyboard navigation.
- Open Accounts, Library, and Settings from the title bar's Menu. Account
  meters stay in view while you work.
- Settings scrolls through General, Chats, Agents, and Updates on one page.
  The navigation follows the section in view.
- Delegates use their CLI's auto-compaction settings by default. A Custom
  limit starts at 400,000 tokens when selected.
- Pane headers show separate working and waiting helper counts, a clickable
  launch-folder chip, and pills for model, effort, account and context. Narrow
  panes move details and Minimize into the pane menu. Copy ID, Rename and
  Delete are available in that menu at every width, and Close stays in the
  header. Press Shift+F6 to reach the pane controls from the keyboard.
- The status bar shows an orange Claude Code pill or a gray Codex pill
  for each account, with one usage meter and all reported limits on hover.
  **+N** opens the accounts that overflow the row.
- Background helpers show separate working and waiting counts. The yellow
  pill opens the list directly to helpers that need an answer or permission.
- The chat list pins from the top left or folds to a strip of status dots.
  Hovering opens it over the board. Chat names shorten with an ellipsis
  and keep their full names in tooltips. The selected row and the one
  under the pointer offer Rename and Delete, and a right-click menu adds
  Copy ID with a short ID hint. Use F6 to focus the sidebar and Tab to
  move through its rows and actions.
- Multiline terminal backgrounds have rounded outer corners.
- Claude Code keeps its scroll position on a Luna delivery or your own submit.
- The window is now painted in Gruvbox's hard contrast, light and dark, with
  every color taken from its palette. The dark theme is darker: the title
  bar, the pane bars and the board behind the panes are near-black instead
  of gray. What is selected is Gruvbox's faded blue, and the terminal's 16
  colors follow Gruvbox's own terminal scheme.

### Removed

- Listed library folders now control skills on both CLIs. Library instructions
  apply by account and role. Luna logs old folder choices on first load in each
  process and drops them on the next successful settings save.

### Fixed

- The user guide's steps for going on with a chat on another account no
  longer say a new chat cannot wait on the old one's helpers, and warn that
  deleting a Claude Code chat can remove the worktree it ran in.
- Luna pauses library layout when the configured path points to a different
  folder and waits for confirmation before replacing or removing copies.
- While a replacement waits for confirmation, sessions use bundled role
  texts and keep hiding installed skills according to their role.
- Invalid account instructions reaches preserve the affected copies until
  repaired. Each reach can be repaired separately.
- Luna keeps every account copy when the library goes missing and shows the
  problem in the library window and on Sync.
- Luna asks for confirmation before removing every skill or instructions
  copy. An unreadable ownership ledger pauses layout so copies keep their
  ownership records.
- Small usage readings stay inside the rounded meters in the status bar and
  Accounts panel.
- Showing a desktop notification no longer lets the window's own paints,
  hover checks and input run in the middle of it. They hit the window busy
  and were dropped (a missed frame, a hit test that fell back, a lost
  click or key), which the log showed as "RefCell already borrowed" errors.

## [0.25.0] - 2026-12-01

Luna has a new look: warm Gruvbox colors in both themes and glossy,
rounded controls that light up under the pointer, in every window.

### Changed

- The window and its terminals are painted in Gruvbox, warmer and with more
  contrast in both themes; terminal text a CLI paints too faint is raised to
  7:1 against its background (4.5:1 for dim text).
- Every control is drawn from one set of parts: buttons, menus, drop-downs,
  lists, fields and boxes to tick are rounded and glossy, with a glass
  highlight; what is chosen or main is aqua-blue, what deletes or closes is
  red. Boards and layouts are one segmented control each, panes are rounded
  cards, and the title bar shows Luna's icon.
- Buttons, segments and rows light up under the pointer and sink while
  pressed, easing in and out; a dialog fades in, a question over a panel
  comes down as a sheet, and the status bar's panels rise into place.
- The status bar's counts are always capsules, **+ New chat** sits at the
  foot of the sidebar, and folders in it open with a triangle.
- The background helpers popover opens at what opened it: under a pane's
  helpers tag, or over the status bar's background count, and a click
  outside it closes it. Each helper is a card with its state and how long
  its turn has run, its model, effort and account, what it is doing now,
  its question, the start of its task (a click shows more), the jobs it
  left running and whose it is.
- A pane's title bar shows the chat's folder right after its name, and the
  folder is the last of the details to be cut short.
- The tray icon's tooltip says only that the PC is held awake and by how
  many sessions, as the power chip does, instead of listing them.

### Fixed

- On Windows, opening or closing an overlay such as NVIDIA's (Alt+Z) no
  longer lets the desktop show through parts of Luna's window.

## [0.24.1] - 2026-12-01

Deleting a chat no longer keeps you waiting: the dialog closes at once
and the chat leaves in the background while its CLI quits.

### Changed

- Deleting a chat closes the dialog and takes the chat off every board and out
  of the list immediately. Luna finishes deleting it in the background and
  shows a notice if the deletion fails.

## [0.24.0] - 2026-12-01

Quitting, updating or restarting Luna keeps a Claude Code chat's
worktree, a lead hears its helpers while its own subagents work, a chat
that exits on its own stops what it left running, and a helper's
leftovers no longer keep the PC awake after a core restart. This update
is still run by the old Luna: before installing it, give each Claude
Code worktree chat a change git sees, such as a new file at its root.

### Added

- A send to a Claude Code helper that is inside a tool call (a long command,
  a subagent) says so in its result, `behindTool`: which tool, since when it
  has run, and that a send with `interrupt: true` asks to stop the turn instead.
- The user guide says how to go on with a chat on another account by hand, and
  what stays behind: its helpers on the old account, its scratchpad where it was.

### Changed

- The spawn tool and the agents' guide say that `constraints` bind a helper and
  everything under it for good, so they are for invariants; a ban for one task
  goes in the prompt.
- The agents' guide names `LUNA_SESSION_ID` as the session id for a project's
  scripts on both CLIs; the CLIs' own session variables are not Luna's to promise.

### Fixed

- Luna shows provider-blocked Claude Code accounts with the reason, skips
  them when choosing accounts, and refuses new chats and helpers on them
  until a model replies again. Account refusals cannot trigger a CLI rollback.
- A chat that exits on its own stops the background processes it left in its job.
- Codex chats and helpers run project hooks from their first start under
  Luna's trusted roots. A new session can pick up hook edits. A helper's
  spawn result lists untrusted project hooks.
- On Windows, Luna can list the processes a helper left running across a core
  restart and release its awake hold once they exit.
- A lead hears of a helper's answer while its own background subagent runs
  shells or monitors of its own. Before, the end of one of those kept the
  lead from its notices until its next turn ended, which could be hours.
- A notice that says a helper's job is running names what that job holds
  when the notice goes onto a lead's input or into a chat, including a notice
  that waited for its lead's turn to end, rather than what was read when the
  notice was put together. A job that cannot be listed then is said to run,
  with no names.
- Low-contrast terminal text in 24-bit or 256-color output, including
  Claude Code's question title, stays readable in both Luna themes.
- Luna leaves quarantined lock files at their existing names and logs a
  link to a one-time repair when Windows denies a data folder ACL change.
- The Windows repair backs up exposed managed CLI folders intact so Luna
  can download fresh copies under a private data root.
- Windows Setup refuses an elevated launch before it writes install files.
- An elevated Luna refuses to begin a Windows update before stopping sessions.
- Quitting Luna, updating it or restarting its core no longer removes a Claude
  Code chat's worktree and the worktrees nested in it: Luna ends Claude Code
  with a signal that runs its exit hooks and keeps the worktree, and the chat
  resumes in it at the next start. This holds from the next update on: the
  update from 0.23.0 or earlier is run by the old Luna, which quits Claude
  Code the old way. Before it, give each worktree chat's worktree a change
  git sees (a new file at its root that git does not ignore, a changed file or
  a commit): Claude Code then asks, and the old Luna keeps the worktree.
- Deleting a running Claude Code chat whose worktree is clean lets Claude Code
  finish removing it instead of killing it halfway after 10 seconds. The
  dialog closes at once, a notice says whose worktree is being removed, and
  Luna waits for it before quitting; an update waits until it is done. A chat
  deleted while not running keeps its worktree.

## [0.23.0] - 2026-11-25

Pane title bars show the folder a chat was started in, Ctrl+Tab skips
boards with no chats, and an account's quota notice comes once, when its
window crosses 90% or 95%, rather than to every chat that starts a helper
on it.

### Changed

- Contributors record changelog entries in separate files. The release bump
  collects them into the new version's notes, so branches can record their
  changes without editing the same section of the changelog.
- Ctrl+Tab cycles through boards with chats in their sidebars. The title
  bar buttons still open empty boards.
- Pane title bars show the chat's launch folder after the account, with
  the full path on hover. Chats in worktrees show their worktree folder.
- Quota notices go to top chats with live helpers on an account when its
  usage window crosses 90% or 95%. Starting a helper later on the same
  account no longer repeats the notice.

### Removed

- Removed the option to copy a source account's login with
  `test-accounts.ps1 clone`. Throwaway accounts get their own sign-in so a
  token refresh in a clone cannot sign the source account out.

## [0.22.0] - 2026-11-25

Panes stand apart in the dark theme and have a delete button, Claude Code
2.1.330 drafts are no longer lost when a notice arrives, and the "helper has
answered" desktop notifications are gone. Helpers start in Auto or
Auto-review, compact on their own, cost fewer tokens per notice and wake
their parent only when there is something to act on.

### Added

- **Delegates' auto-compaction** in Settings → Agents & trust → Helpers sets
  the token window for Claude Code and the token limit for Codex at each
  delegate CLI start. The 400,000-token default also applies to existing Luna
  settings files and overrides the account or project's `autoCompactWindow`
  or `model_auto_compact_token_limit` for delegates. Claude Code settings-file
  `env` and managed Codex config can still take precedence. Off leaves
  compaction to the CLI.

- A pane's context meter tooltip shows an estimate of the tokens the session
  can still take in before its CLI compacts on its own. Luna works it out from
  Claude Code's and Codex's settings for the session's model. A delegate's
  `luna_session_get` response can also show the estimate.
- A pane's title bar has a **×** button, after **...** and **_**, and its
  menu and the peek's a Delete row: all open the same Delete dialog as the
  sidebar's row, helpers listed, and nothing is deleted until it is
  confirmed. A bar under 310 px leaves the **×** to the menu, keeping **ID**
  and **_** down to 240 px as before. Let go of, the dialog gives the
  keyboard back to the peek it was asked from, where Esc closes the peek.
- A pane's menu opens over its title bar where there is no room below (a
  bottom pane on a low window), and scrolls where it does not all fit.

### Changed

- Luna wakes callers for fresh status reports, asks, failures, and one stall
  per task. Interim replies stay readable without starting a caller turn.
- Codex helpers read their configuration from the turn's own app-server
  before opening or resuming a thread. The read supplies connector switches,
  role instructions, and the context meter's compaction inputs. Helpers reset
  startup and tool visibility options for Luna's MCP server in the thread
  configuration. A connectors-off helper replaces any inherited Luna MCP
  header command. If Codex reports that Luna's server failed to start, the
  helper continues without Luna tools and records the failure in its log.

- The pane meter and session get diagnostics show the share of the CLI's estimated
  auto-compaction limit when known, or the model window otherwise.
  `context.window` gives the denominator and `context.basis` names it.
- Account quota, breaker details, folder-skills and places notices go to the
  person's chat at the top of the line. A lead still hears its delegates'
  outcomes, including failures on a usage limit.

- Luna notices use compact request headers, status tags and report pointers.
  The spawn result returns the ID and a same-folder count, and list rows show
  identity, state, turn count and ask ID. Session get details are opt-in via
  `include`. The guide index and delegation topics are shorter.

- A Codex project trusted in Luna is no longer trusted by `codex` outside
  it. Luna saves the approved project with the chat and passes trust on
  start and resume while the directory matches. Deleting the chat clears
  its grant. Trust already saved in the account still applies. Claude Code's
  trust choice is still saved for the account.

- The accounts guides list more of the options Luna passes at launch. The
  helper guide clarifies that both CLIs' helper memories stay off when
  connectors are enabled.
- Claude Code chats no longer copy a selection to the clipboard as it is
  made, as Codex chats and Luna's terminal already do not, and Settings ›
  Chats › Copy on select sets it for both CLIs: Off by default, On, or As the
  account has it. Codex is told at every start (`never`, `always`, or nothing
  for As the account has it). Claude Code reads it only from the account's
  `.claude.json`, so before each chat starts (and before its CLI runs, so a
  start that then fails may leave it set) Luna sets `copyOnSelect` there
  where it differs, under the CLI's own lock on the file; no other key's
  value changes, though the file is written out again, pretty-printed. As
  the account has it leaves the file alone.
- A Claude Code chat's status hooks now run the curl a Codex chat's do: by
  an absolute path, with no `.curlrc` and no proxy, the URL and the hub's
  secret in the chat's environment (`LUNA_HOOK_URL`) rather than in its
  settings file and on curl's command line, and no post for a notification
  Luna does not read. A hook that cannot post no longer stops anything: it
  ends 0 with empty stdout. On Windows, the shell may report a missing or
  killed curl on stderr. Claude Code 2.1.330 uses only stdout for model-facing
  success content. Chats of both CLIs get status hooks only with curl 8.3 or later,
  which Luna now asks it first. Luna's listener also takes the secret as a bearer
  token, and answers every hook it lets in with 204, one it reads nothing in
  too, rather than 400.
- Luna no longer raises a desktop notification when an unsent draft holds
  back a message or helper notice; the draft tag and balloon still show
  what waits.
- A lead, a helper started with Luna's tools, is no longer offered
  `luna_notification_send` and `luna_power_set`, nor the `scope` argument and
  the words of what `scope: "all"` reaches, and neither the guide nor an
  error it gets names them: it was refused all of them anyway, and the tool
  list took room in every request it made. Your chats are offered the
  same tools as before.
- In Claude Code, the six Luna tools a session seldom calls
  (`luna_run_list`, `luna_account_list`, `luna_account_get`, `luna_guide_get`,
  `luna_notification_send`, `luna_power_set`) now wait behind its tool search
  until the model looks one up; the tools that start, drive and read helpers
  stay loaded.
- A Codex helper now runs with Codex's memories off, connectors or not, as a
  Claude Code helper runs without auto-memory: it neither reads what the
  account saved nor saves anything for its later sessions, even where the
  account turns memories on.
- New chats and helpers default to Claude Code Auto or Codex Auto-review
  in `workspace-write` when their CLI config sets no permission mode.
  Explicit choices and managed modes take precedence. Chats save the
  choice from their first successful start for later launches. Unreadable
  or unsupported Codex settings still fall back to `on-request` with
  `read-only`. Unreadable Claude settings leave the mode to Claude Code.
- The dark theme's board is a muted teal (`#005050`, was black like the
  terminals), so the gap between two panes reads as a separator.
- A pane's title bar sets its details apart with " · ": "Opus · high ·
  Claude Code: backend · ctx 9%", where they ran together.
- Plain Claude Code chats use the CLI's prompt snapshot to keep the prompt
  cache warm. Role layers, Luna tools, library plugins, and named agents
  use a fresh prompt. A resume also renders fresh if it might replay an
  older snapshot containing Luna tools.
- The note after a task another agent gives a lead or a helper is one
  system text, `note`, in place of `note-lead` and `note-helper`, and says
  only what the role texts do not: some 42 tokens instead of 66, which a
  Codex lead or helper is given with every task. As a core starts, an
  override of `note` you already have stays, and your old ones go into
  Luna's backups; with none, your `note-helper` override becomes `note`'s,
  else your `note-lead` one, and the other goes into the backups. A folder
  without a `TEXT.md` is left as it is. Conversations begun with the old
  note still read without it.
- The lead role text no longer says nothing outlives a Codex lead's turn;
  it says nothing else wakes it.
- Library instructions for your chats only now reach them per session, on
  Claude Code and Codex alike, and are no longer kept in the accounts'
  `CLAUDE.md` and `AGENTS.md` with a "For chats with a person only" line
  before them: Codex leads and helpers read that file all the same. Luna's
  library pass removes unwanted account instructions only if they still
  match what Luna wrote. It keeps an edited copy, including a copy of an
  every-session entry that is no longer wanted, drops its ownership note,
  and logs the change once. Every session on the account reads the kept
  file until you remove it. If an every-session entry wants the same path,
  Luna recognizes an edited chats-only copy from its opening line or from
  the saved hash of that line plus the library text. With the line removed,
  recognition can fail if the matching text changed, was deleted, cannot
  be read, or the instructions folder cannot be listed. If recognition
  fails and the pass has a usable replacement, it backs up and replaces
  the edited copy.
  Once the old copy is gone, these instructions no longer reach chats you
  start outside Luna, nor Codex leads and helpers. Returning to 0.21 before
  0.22 saves settings can lay the chats-only copies out again at empty paths.

### Removed

- Luna leaves the MCP server name `luna` to Codex's config merge for chats
  and helpers. Codex reports any conflict from merging server settings.

- Helper context thresholds, their notice text, and the Settings control.
  `luna_session_spawn` still accepts and ignores `budgetPct` and `budgetTokens`.

- The `role-chat` system text. A chat of yours is now shaped only by your
  library (the instructions and skills whose **For** column takes chats) and
  the **Luna tools** box; role texts are for leads and helpers. Luna's own
  `role-chat` was empty, so a chat you never wrote one for gets exactly what
  it got before. An override you wrote at `<library>/system/role-chat/TEXT.md`
  is ignored from now on and no longer listed under System texts; Luna leaves
  the file where it is. To keep telling your chats what it says, put it in an
  instructions file whose **For** column takes chats. A Codex conversation
  begun with your override keeps it on a resume, until a compaction or a new
  chat; a Claude Code chat drops it at its next start or resume.
- The library's `claudeFolderCopies` setting, the way back to 0.19's folder
  skills for Claude Code: copies kept under Luna's `library-folders/` and
  added to each session with `--add-dir`, which an interactive Claude Code
  asks about at every start. A folder's skills reach a Claude Code session as
  a plugin of its own, as they have by default since 0.20. A settings file
  that still has the setting loads as before, without it. The copies left in
  `library-folders/` are taken out at the library's next pass, one changed
  there since to the backups first, and the folders they leave empty go.

### Fixed

- Helper losses still reach the caller after its answer settles. A queued
  launch failure reports its own batch, and late transcript writes stay
  readable after the caller's notice expires.
- Codex chats show how many library skills stay visible when their command
  line runs out of room. Codex helpers also send the full hide list with
  their thread request and keep the capped command-line override.
- The user guide, the architecture pages, the threat model and the working
  docs described controls and behavior 0.20 no longer has (the helpers pill,
  the library's grid and Sync all, Codex helpers on `exec`, in-place updates
  on Linux and macOS, tests and files that are gone) and named controls
  otherwise than the window shows them. They now match the code.
- With Claude Code 2.1.330, a notice or send into a chat holding a draft no
  longer waits on it: Luna reads the CLI's new `draft stashed` mark again,
  puts the draft aside, types its text and gets the draft back. Before, it
  never saw the stash, held the text, and could put a draft aside over one
  you had stashed yourself, which lost yours.
- The Codex install check no longer requires `--add-dir` in `codex --help`
  and `codex resume --help`: no Codex launch passes it, so a release that
  drops it would have been refused for nothing.
- New Chat lists Claude Code's older models under **More…** again, after
  each family's current one, shows each effort level's hint as a tooltip,
  and marks the model a chat gets with nothing changed "· default", for
  Codex and Claude Code alike, as 0.19 did: the native window had lost all
  three.
- Enter in New Chat with its account or model list open closes the list, as
  Esc does, instead of making the chat on what was chosen before.
- Off Windows the power chip no longer offers Hibernate and Sleep, which
  always failed there with an error naming a Windows call; it offers
  Shutdown alone, and `luna_power_set` refuses restart, hibernate and sleep
  with "... on Windows only" before arming anything.
- The power panel said Shutdown and Restart close every session first. It
  now says what Luna does: it asks the system first, so that a refusal
  closes nothing, then closes every session in the time the system gives
  before the PC powers off or restarts. Restart's note no longer promises
  Luna starts again at sign-in: it is set to, or `luna.log` says why not.
  `luna_power_set`'s description no longer says sleep and hibernate close
  the CLIs; they leave them running.
- A Codex `config.toml` that does not parse is reported by its path, line and
  column, no longer with the line itself quoted, in a refused start and in
  what a start applied alike: the file may be a link to one that is not a
  config at all.
- A Codex helper without connectors in a project with a folder saved as
  untrusted no longer fails where that folder's `.codex/config.toml`, which
  Codex does not load, defines MCP servers (Luna named them to turn off, and
  Codex fails a run on a server it has not loaded) or does not parse. A
  project trusted or untrusted in `/etc/codex/managed_config.toml` counts as
  that file says, over the account's own word, as it does for Codex.
- On Windows, a Codex helper without connectors is no longer refused over a
  `managed_config.toml` in its account's folder, which Codex skips there, and
  Luna finds Codex's machine-wide config in the ProgramData folder as Codex
  does, whatever the `ProgramData` variable it inherited says.
- When a Codex helper's turn fails on a config that does not parse, what its
  parent is told keeps Codex's summary (the file, line and column, and what
  is wrong) without the line of the file Codex quotes; the settings sync
  names a broken parent config by its line and column alone.
- Deleting a chat waits for the core's reply before removing the row, so a
  session that is still shutting down no longer appears as an orphan. If
  the delete fails, the dialog shows the error and the chat stays listed.

### Security

- The core checks ignore rules for a linked worktree using a private Git
  directory with an empty index and object directory. A tracked path in
  an ignored directory counts as ignored. An absent sparse `.gitignore`
  from the index is not seen. A repository override of `core.ignoreCase`
  can differ from Luna's platform default. The core caps copied `info/exclude`
  and personal excludes at 4 MiB each. Ordinary Git may also
  take `core.excludesFile` from repository or system config. A scrubbed
  `GIT_CONFIG_GLOBAL` override or refused Windows network home makes ignore
  classification fall back to the checkout.
- Worktree classification verifies Git registration with bounded, no-follow
  marker reads and compares registered directories by identity, including
  Windows short names. Rollout matching and library skills can resolve aliases
  along explicitly configured accounts and project roots. On Windows,
  Luna checks that each target is on a local drive.
- `luna_account_get` and `luna_session_spawn` hold the `folder` they are
  given to the checks a window's folder gets, absolute with no `.` or `..`
  part and no device or verbatim prefix, before anything there is read or
  started; `luna_account_get` also refuses one in or above Luna's own
  folder, as a spawn does, and so the caller's own where none is named. A
  relative folder was taken from Luna's own folder. A blank `folder` is
  now none named, the caller's own.
- On Windows, neither tool takes a `folder` on a network share
  (`\\server\share`, `//server/share`, `\\?\UNC\...`): Luna would connect
  to the host an agent named and could hand it your NTLM credentials. Map
  the share to a drive letter and pass that; the folders you pick in the
  window are not affected. Nor does Luna look at a worktree's repository
  that the worktree's `.git` file names, at the folder a caller's shell is
  in when a helper is spawned with no folder named, or at a helper's
  saved working folder after a restart, unless it is a plain absolute path
  (no `\\?\`, `\\.\` or other device form) and on no share the folder it
  came from is not on already; and a spawn started afresh after a restart
  is held to the same checks as a new one. A helper spawned with no folder
  named into a worktree on a network share is not started afresh after a
  restart with `resumeOnRestart`; its caller is told why.
- The Codex model `luna_account_get` reports, and a spawn takes, from a
  config is passed on only where it reads as a model id (at most 256
  letters, digits and `-._:/@+`), not as whatever text the file holds.
- Starting a helper follows Claude Code's current permission mode or the
  spawn approval setting chosen at Codex launch. A chat's prompt is
  answered in its pane, and a lead's permission request is answered by its
  parent using the ask ID.

## [0.21.0] - 2026-11-23

Luna's window no longer makes a G-SYNC monitor stutter: on Windows Luna is
now `rm-luna.exe` and turns G-SYNC off for itself in its own NVIDIA
profile, as the driver does for browsers. 0.21 is installed fresh, not
over 0.20: see Switching from 0.20 in the user guide.

### Breaking

- 0.21 must be installed fresh: it does not update 0.20 in place. On
  Windows its exe is `rm-luna.exe` (was `luna.exe`), so that Luna can have
  its own NVIDIA profile with G-SYNC off: NVIDIA's "Luna" profile holds the
  name `luna.exe`, and the driver lets no other profile have a program of
  that name. Its registry keys are `HKCU\Software\rm.luna` and the uninstall
  key `rm.luna` (were `Software\luna\Luna` and `Luna`), its default folder
  and data fallback folder `rm-luna` (was `Luna`, `luna`; on Unix the temp
  fallback `rm-luna-<uid>`), its setup `rm-luna_<version>_x64-setup.exe`,
  the restart's RunOnce value `rm.luna`, the test build `rm-luna-test.exe`
  and the macOS bundle's executable `rm-luna`. 0.20's updater offers 0.21,
  but its setup stops with a message (exit code 2) and changes nothing, as
  it does while 0.20 is installed: uninstall 0.20 first. See
  [Switching from 0.20](docs/user-guide/updates.md#switching-from-020).

### Changed

- The names Luna leaves on Windows and in Codex accounts carry the `rm-`
  prefix: the core's named pipe is `\\.\pipe\rm-luna-core-<32 hex>`, the
  native window's frame property `rm-luna-frame-demand`, and the Codex
  plugin marketplace of the library's folder skills `rm-luna`
  (`plugins/cache/rm-luna/`, `-c plugins.<slug>@rm-luna.enabled=true`). The
  next library pass lays the folder skills out under the new name and takes
  out the copies it had noted under `plugins/cache/luna/`; the rest of that
  folder (manifests, empty folders) stays in each Codex account, inert, as
  nothing turns an `@luna` plugin on any more. Remove `plugins/cache/luna/`
  by hand after the switch.

### Fixed

- On release builds, Luna could not make its NVIDIA profile to turn G-SYNC
  off for itself, and 0.20.2 never got to ask about NVIDIA's "Luna"
  profile: driver 621.24
  refuses a comma in a profile's name, which Luna's had, and the window
  said G-SYNC could not be turned off (`NvAPI_DRS_CreateProfile`,
  `NVAPI_ERROR`). The profile is now named "rm-luna native window (G-SYNC
  off)" and a short code. Where Luna still cannot turn G-SYNC off, its hint
  names the running exe's file name rather than `luna.exe`.

## [0.20.2] - 2026-11-23

Luna asks before turning G-SYNC off in NVIDIA's own "Luna" profile, where
the driver lets it do so nowhere else, so its window no longer slows down a
G-SYNC monitor there.

### Fixed

- On a G-SYNC monitor, Luna 0.20.1 could not turn G-SYNC off for itself
  where the NVIDIA driver has its own "Luna" profile (driver 621.24 does,
  for a game of that name): that profile keeps any other from having a
  program named `luna.exe`, and the window only said "NVAPI error". Luna now
  asks: Turn off sets G-SYNC to Force Off in NVIDIA's "Luna" profile, which
  then also applies to any other program named `luna.exe`; Not now asks
  again at the next start; Don't ask again stops asking, and Settings,
  General turns the question back on. Luna changes only that one setting,
  never asks or sets it again, so a later change of yours in the NVIDIA
  Control Panel stands, and uninstalling puts it back as it was unless you
  changed it since. Where Luna still cannot turn G-SYNC off, the log names
  the NVIDIA call that failed and its status.

## [0.20.1] - 2026-11-22

Luna keeps its window from slowing down a G-SYNC monitor. You can adopt
orphan sessions again, New Chat remembers each folder's choices and starts
Codex in its own modes, and adding an account opens sign-in again. Luna
carries over your 0.19 sound, New Chat and theme choices, and recovers
when opening a helper as a chat is interrupted.

### Fixed

- On a monitor with NVIDIA G-SYNC, Luna, which draws only when something
  changes, slowed the whole monitor down to its lowest refresh, most of all
  maximized: everything on screen stuttered, also while maximizing,
  minimizing and closing it. Luna now turns G-SYNC off in its own NVIDIA
  profile for the copy of Luna you run, leaving NVIDIA's "Luna" game
  profile alone. It keeps any later change you make in the NVIDIA Control
  Panel. Uninstalling removes only what Luna added and tells you if the
  driver kept it from doing so. On any graphics card Luna keeps drawing
  at the monitor's full rate for a second after you type, click or scroll.
  Where the driver does not let Luna change the setting, a line in the
  window says so, and the user guide says how to set Fixed Refresh for
  Luna by hand.
- A chat's helpers were invisible in 0.20: its pane showed no count of them,
  and a chat whose turn was over while a helper still worked for it read as
  resting and counted nowhere. Its pane's title bar now says how many of its
  helpers work, are idle and ask (a click lists them), and the chat is in the
  background, and counted so, until its helpers have answered.
- The title bar's close, minimize and maximize buttons, and dragging the
  window by its title bar, did nothing on the first click after a terminal
  had drawn (it only took the keyboard off the terminal); they now act on the
  first click.
- Luna's guide for agents said a message sent to a working Codex helper waits
  for its next turn; it steers the turn under way, as the user guide says.
- New Codex chats use the approval and sandbox settings from your Codex
  configuration when Luna can read it. Chats saved in 0.20.0 with both
  checks bypassed switch to Codex's own settings the next time they start.
  To keep bypassing both in a chat, set approval to `never` and sandbox
  to `danger-full-access` again.
- New Chat's **back to …** restores the folder's starting choices for
  **Git worktree** and **Luna tools**, and **keep for this folder** remembers
  your changes there. The boxes pick up your 0.19 defaults again. If you
  rename the account New Chat starts on, it still starts on that account.
- New Chat marks signed-out accounts again. A failed usage check no longer
  makes an account look signed out there or in the status bar.
- The orphan line lists each running session that no chat reaches. Adopt
  one to bring its running terminal back into a chat, or end just that one.
- **Play a sound** in Settings controls whether notifications make a
  sound, and Luna brings over that choice from 0.19 once. Luna also brings
  over your light or dark theme if you haven't chosen one in 0.20, even
  if you've already run 0.20.0.
- **Add account** opens sign-in for the new account again, and clicking the
  accounts in the status bar opens Accounts. Luna refuses account names
  that end in a dot or a space.
- Refreshing usage in Accounts also updates the status bar and what
  agents see when they list accounts. An older reading can no longer
  replace a newer one, and an account you recreate won't show the
  previous account's limits.
- A folder's **+** in the sidebar opens New Chat in that folder. Drag the
  sidebar's right edge to resize it, and Luna remembers its width. Rest
  the pointer over chats, folders or icon buttons to see full chat
  names and session IDs, folder paths or button names.
- Drag the dividers between panes to resize them again. Each layout on
  each board remembers where you left its dividers. Ctrl+Tab and the
  other window shortcuts keep working after you leave a four-pane board,
  press Esc while renaming a pane, or move a peeked chat into a pane.
- The power panel shows a session waiting for an answer as waiting for
  you. The keep-awake note explains that such a session keeps the PC
  awake. Ctrl+Shift+W and clicking the Waiting count go to a chat that
  Luna shows as waiting.
- The update confirmation names the sessions the update will stop.
  An open **CLIs** page in Settings shows an automatic CLI rollback as
  soon as it happens.
- An armed shutdown no longer lets the PC fall asleep first. In 0.20.0
  Windows' own sleep timer could put the PC to sleep while Luna waited out
  the quiet window, so the shutdown, restart, hibernate or sleep never
  happened. Luna now keeps the PC awake from the moment you arm the rule
  until it fires or you cancel it. If the PC sleeps anyway, the rule waits
  out the whole quiet window again after the wake.
- Chats no longer ask twice to trust Luna's folders on every start.
- The library's selected skill or instructions have a **Copy name**
  button again. Esc closes the title bar's Menu. The guides and dialogs
  describe what Luna does in this version.
- If the window or core closes while you're opening a helper as a chat,
  Luna finishes opening it or gives it back to its agent when Luna
  comes back. If the core stops answering during the opening, it no
  longer holds up an update.
- Watching a helper keeps your place while you read earlier output.
  The helpers list shows which chat manages each helper and which chats
  are waiting on it.
- Once you take over a helper as a chat, its old access token can no
  longer act on its behalf, even if a request was already in progress.
- Deleting a chat just after the core restarts leaves chats that are
  still opening from helpers in place. Delete tells you if Luna's core
  isn't running. After a core restart in the middle of a helper's turn,
  Luna waits for the old process to end before letting it start a new
  turn.

## [0.20.0] - 2026-11-22

Luna 0.20 is a smaller Luna in a native window: no WebView2, no web page,
its own terminal, one font and a static, high-contrast look. Features that
real use did not carry are gone, handoff and worktree management among them.
Codex chats and helpers catch up with Claude Code's, each CLI stays on its
newest release and rolls back on its own when one fails, and whether a
session is still working now comes from what the CLIs themselves say. Your
chats come along from 0.19, which offers this update as usual.

### The native window

- Luna's window is drawn natively (GPUI) instead of in WebView2, with no
  JavaScript left in Luna. Title bar, sidebar, boards, status bar, the
  library, settings and accounts windows and every dialog are there, in one
  monospace font (Cascadia Mono, built in) and a retro, high-contrast look in
  light and dark, or as the system is. Nothing moves or blinks, and the
  window draws only when something changes.
- The terminal is Luna's own: full keyboard and mouse, selection, copy and
  paste (Ctrl+C copies a selection and interrupts without one), IME input,
  truecolor. Files pasted or dropped are typed in as their paths, and a
  picture on the clipboard goes in through the CLI's own paste key. A link in
  the terminal is plain text.
- Five fixed boards. A chat not on the board opens full screen over it;
  **To board** pins it and Esc closes it.
- The status bar counts chats working, waiting and in the background, shows
  each account's usage, and carries the update chip, the CLI update chip and
  the power chip. The tray has Open, Restart window and Quit; closing the
  window leaves the sessions running. A second launch brings up the window
  already open, and the window reopens where it was left.
- Every control stays in reach down to a 1366x800 screen at 200%.
- The window follows the display's scaling per monitor and, on Windows, the
  system's text size (Accessibility), as the 0.19 window did; **Window
  scale** in Settings (80% to 250%) and Ctrl+= / Ctrl+- / Ctrl+0 make
  everything in it bigger or smaller on top, the terminals included; a
  window too small for the scale is drawn at the largest that keeps every
  control in reach.
- Alt+1 to Alt+4 hold the chat in that pane up over the board, and the same
  key puts it back.
- Windows 11 x64 is the supported platform. The macOS build is experimental
  and not part of this release; Linux is not supported. Screen readers are
  not supported: the window has no UI Automation yet.

### What was cut, and why

Luna is meant as a light runtime for the CLIs. What real use did not carry
(three weeks of logs saw five automatic handoffs and no manual one), what
the CLIs now do themselves, and what policed the CLIs rather than serving
you is gone; each cut makes Luna smaller and easier to keep right.

- **Handoff**, entirely: automatic and manual handoff, moving a chat to
  another account, lead rotation and the `luna_session_handoff` tool. The
  CLIs' own compaction stays.
- **Worktree management**: Luna creates, inspects and removes no worktree,
  and `luna_session_spawn` has no `worktree` parameter: make the worktree and
  pass it as `folder`. A chat's worktree box stays, in git folders only, as a
  flag for the CLI. Worktrees 0.19 made stay on disk, yours now.
- **The privilege ladder**: Luna no longer ranks the CLIs' permission modes
  or holds a helper to its parent's. A helper runs in the mode its parent
  names, or the CLI's own default; "Allow helpers more permissions than
  their parent chat" and the helpers' default mode are gone. The CLIs' modes
  and sandboxes are theirs; Luna answers for its own hub, its tokens and
  which session may reach which.
- The CLI channels (Known-good and Latest), the known-good list, pins and
  **Mark bad**.
- The account recommendations, **What Luna applied** and the account config
  editor (the files open in your own editor). What 0.19 wrote into accounts
  stays there.
- The library's **Needs a look** and its diffs.
- The wait guard, **Codex hooks without asking**, the waiting marker and the
  activity sampler.
- Chat colors, **Even out**, dragging chats and panes, peek by the
  mouse's Back button, the F1 window, groups VI to X (their chats move to
  board V), clickable links in the terminal and the attachments store.

### Codex

- Codex helpers and leads run on `codex app-server`: a message sent during a
  turn steers that turn, Stop asks Codex to end the turn (and ends the
  process only if it does not within 5 s), and the helper's approvals and
  questions go to the parent that started it.
- Codex chats get Luna's status hooks, so they read working, waiting for you
  and done as Claude Code chats do; shells a turn left running are seen, and
  a helper stopped by a usage limit says so.
- Where nothing names an approval or sandbox, a Codex session runs on
  Codex's own defaults instead of Luna's former bypass of both. A config
  Luna cannot read starts on `on-request` with `read-only`.
- A helper started without connectors has every MCP server off, a project's
  and a plugin's included. The settings sync keeps each account's own hook
  trust.
- Each account's model list is its own, role texts too long for a command
  line are no longer refused, a resume stays with its account and thread,
  and library skills are hidden from a session by path, not by name.
- On Windows, a long message Luna types into a Codex chat (a send, a
  notice) arrives whole and is sent: Luna presses Enter only once Codex shows all of it.
- Codex's usage limits are asked of the network at most once in 10 minutes
  per account, as Claude Code's are; Refresh still asks at once.

### Claude Code

- A background helper's permission prompts and questions reach its parent
  over the CLI's own channel, Stop asks the CLI to end the turn before
  anything is killed, and a folder's skills come as a plugin made for that
  session.

### CLI versions

- Each CLI is kept at its newest release. When two of a new version's first
  three sessions fail soon after starting (a sign-in, a usage limit or the
  network does not count), Luna goes back to the version before, says so,
  and skips the failed one until a newer release is out. Settings → CLIs
  has **Check** and **Roll back**.
- The oldest versions this Luna runs: Claude Code 2.1.325 and Codex 0.169.0.
- On Windows a download is refused unless its programs carry the
  publisher's signature (Anthropic's or OpenAI's).
- What a CLI needs inside Luna (Claude Code's fullscreen renderer, Codex's
  notifications and copy-on-select off) is passed at every start and never
  written into your accounts.

### The library

- The library is the source of truth: a copy Luna laid into an account that
  was changed or deleted there is written back (the changed one backed up
  first), and files Luna did not write are left alone. Sync says what it
  wrote, what it took out and what it could not.
- The editor highlights Markdown, never overwrites a file changed on disk
  without asking, and offers back text not saved when the window closed.
  Skills can be renamed. The library no longer judges what a `SKILL.md`
  says.

### Power and liveness

- Whether a session is working comes from its CLI (hooks, session files,
  Codex's rollout) and from what its turns left running, no longer from
  measuring CPU or screen output. What cannot be told counts as active.
- Luna names a session's processes through their own handles instead of a
  snapshot of every process on the machine every 5 seconds, so an idle core
  does less.
- Keep awake holds while anything is active: a turn waiting for your answer,
  or a shell a turn left running for as long as it is there (there is no
  two-hour cutoff any more).
- "Shut down when done" fires only once no session has been active for the
  whole quiet window, then counts down a minute you can cancel, and starts
  nothing meanwhile. Better not to shut down than to shut down wrongly.

### Updating from 0.19

- 0.19 offers 0.20 through its update chip. It stops the running sessions,
  installs, and the chats resume in the new window.
- On its first start the window imports 0.19's chat list: chats, folders,
  panes and the new-chat choices. Chat colors, handoff marks and splits are
  not kept. The old list is left as it was.
- Settings, chats and helpers saved by 0.19 still load.
- From 0.20 on, an update that leaves the core as it is restarts only the
  window and keeps the sessions running; the installer never puts an older
  Luna over a newer one, says so when it cannot write all its files, and
  starts Luna again through the desktop, never elevated. Setups earlier updates left in
  `updates\` are deleted after an hour.

### Fixed

- After an update, the new window no longer waits on an old core still
  counting a helper's leftover processes as a session.
- An update no longer installs over a session started while the sessions
  were being stopped for it.
- On a fresh install, a chat opened before Luna has downloaded its CLI waits
  for the download, showing its progress, and starts by itself once it is
  in; a failed download is said in the chat with Retry. A helper spawned
  meanwhile waits for it too, ten minutes at most.

### Security

- The updater takes whether an update keeps the sessions running from the
  installer's signature, not from `latest.json`, which is not signed, and
  stops only the sessions its panel showed.
- The library's editor and deleting an account no longer follow a link or
  junction.
- Releases are signed by the release scripts with the system's OpenSSL,
  with no Node, Tauri CLI or other package's code in reach of the key.

## [0.19.0] - 2026-11-18

Nothing in Luna's window moves any more, so an idle window draws no frames,
and the window and the core do less as chats change: a chat waiting for you
turns orange instead of flashing. A link clicked in a terminal opens in the
system's default browser, and Settings → Links is gone. Luna is on the latest
toolchains and packages, xterm.js 6 and Tauri 2.12.6 among them, and its own
requests check certificates against the system's trust store. The terminals
no longer slow down the longer Luna runs, what waits in the core is bounded,
and a delete or the orphan sweep no longer removes a worktree another session
is in or starting into.

### Added

- A Claude Code chat can be started in auto mode: the new-chat dialog offers
  **Auto** (`--permission-mode auto`) beside Ask, Edits, Plan only and Bypass,
  and the pane's chip shows it. Claude Code then decides for itself, with its
  own review of risky actions: where that review cannot run it starts in its
  Manual mode, which asks, and an action the review cannot judge later on it
  refuses. Luna ranks such a chat where it ranks a helper in `auto`, above
  Edits and below Bypass, so its helpers run in `auto` or below; the rank
  follows the mode picked, and a start in Manual does not lower it. A
  settings file's `defaultMode: auto` now opens the dialog on Auto (it opened
  on Bypass) and starts a helper on the account's default in `auto` (it
  started in `bypassPermissions`), and a helper running in `auto` that you
  open as a chat keeps it (it took the account's default).

### Changed

- Luna builds on Rust 1.100.0, Node 26.13.1 (the current LTS) and pnpm 12.21.0,
  and its packages and crates are at their latest releases: among them
  xterm.js 6 with its WebGL and fit addons (the WebGL addon had been made for 6
  and run on 5.5), Vite 8, TypeScript 6, Tauri 2.12.6 with its plug-ins and
  jiff 1.0. Two stay behind: TypeScript on 6, as typescript-eslint does not
  support 7 yet, and sha2 0.10 and hmac 0.12, the digest stack wry still links
  into the exe.
- The terminals, a login window's too, look and type as they did: the
  scrollbar xterm.js 6 draws of its own is hidden, as the old one was, and Alt
  with an arrow key still sends what Ctrl with it sends, which xterm.js 6
  leaves to the app.
- Luna's own requests (the CLI downloads, the usage and model lookups, the
  sign-in refresh) go over the HTTP client the updater already uses, with its
  TLS, instead of a second one of their own. Certificates are now checked
  against the system's trust store rather than a list built into Luna, and the
  requests name themselves `luna/<version>`, but for three that keep the name
  they sent before: Codex's usage lookup says `codex_cli_rs`, and the lookup
  of Codex's latest release and the download of its checksums say `luna`. A
  certificate authority added to or removed from Linux's trust store reaches
  these requests when Luna restarts. The timeouts are as before, gzip is still
  asked for and undone, and no proxy is used, as before. A request that
  carries a token (the usage lookups, the model lookup, the sign-in refresh)
  follows no redirect: one comes back as the error it is.
- Nothing in Luna's window moves any more, so an idle window draws no frames:
  a chat waiting for you wears an orange title bar and status-bar field
  instead of flashing them, a working chat's dot keeps its color without
  pulsing and a background chat's is a ring, as is the status bar's dot
  beside the background count, a helper just spawned rings its chip for a few
  seconds
  without glowing, a button at work says so in words and goes gray instead of
  spinning (an account's refresh button says "Refreshing…"), and dialogs,
  menus, the sidebar and folders open and close at once.
  The terminals' cursors no longer blink unless the program in one asks for
  it: each blinking cursor redrew its terminal twice a second.
- The window does less as chats change: a change to one chat (its status,
  context, title, a handoff mark) re-renders its own row rather than the whole
  list, the status bar measures
  itself only when what it shows changes, the chat list is written to disk at
  most twice a second and without the chats' context (read again within
  seconds), and each session's output goes to its own terminal only. A new
  chat, its session id, worktree or account is still written at once, and a
  Quit or Restart window from the tray, or an update, writes what waits
  first and every change after it at once. Chats stored by an earlier Luna
  load as before.
- The window asks after all its chats in one call every few seconds rather
  than one call a chat, and the core reads a transcript's or rollout's end
  again only once the file has changed or a minute has passed.
- A session's screen is caught up with its new output rather than drawn again
  from up to 2 MB of it each time something looks at it.
- The power chip's state goes to the window only when it changes, not at
  every sample.
- The window's commands that only read files run off its main thread, and
  so do its log lines and the keystrokes it passes to the core, so a slow
  disk or a busy core no longer holds the window up. Keystrokes a core does
  not take are refused past 8 MB waiting, with an error, rather than held.
- A chat's handoff record is written to disk with the records free to be
  read, so the window's look at its chats no longer waits on that write.
- Each Codex chat's rollout is read under a lock of its own, so one chat's
  long read no longer holds up every other Codex chat's status.
- What waits in the core is bounded in bytes: a session's input (8 MB, then
  refused with an error until its CLI has taken it), its output on the way to
  the window (the reader waits, nothing is dropped), each window's queue
  (64 MB, then the window reconnects), text queued for a helper and text held
  for a person's chat (16 MB each, then a send is refused, saying why), and
  the Codex rollouts looked up by thread (1,024 kept).
- Dependabot opens no more pull requests: the crates, npm packages, pinned
  Actions and Docker images move by hand, in the project's own commits through
  the gate, and Dependabot only alerts on advisories, for the crates and at
  most the direct npm dependencies in `package.json` (GitHub reads neither the
  lockfile pnpm 12 writes nor Actions pinned by SHA; `pnpm audit` is what
  sees advisories for transitive npm packages)
  ([ADR-0029](docs/adr/0029-dependencies-move-by-hand.md)). The commit-message
  check holds every commit to the rules, with no exemption for Dependabot's.

### Removed

- Luna no longer chooses a browser for a link: a link clicked in a terminal
  opens in the system's default browser (a mail link in the mail app), and
  Shift+click does the same. Settings → Links, its default browser, its
  per-account and per-folder exceptions, the browsers found on Windows, your
  own browser command lines and a chat's remembered browser are gone. A
  settings file or a chat that still holds them loads as before, and the
  next write leaves them out.

### Fixed

- A chat terminal whose graphics context the WebView takes away (too many
  open at once) goes back to drawing without WebGL instead of staying blank,
  and closing a terminal no longer fails inside the WebGL addon.
- The terminals no longer get slower to draw the longer Luna runs: once the
  WebGL renderer's glyph atlas, shared by the terminals, had merged its pages
  (it grows with every new character and color seen), every frame of every
  terminal rebuilt all its cells; now each rebuilds once per merge. Nor does
  the atlas grow for as long as Luna runs any more: once full it starts over,
  as does its cache of drawn glyphs past 32,768 (or four times the cells of
  the largest terminal sharing it) and the colors it worked out for contrast,
  which kept the window's memory climbing with every new color seen. Luna
  carries the WebGL addon patched with xterm.js's own fixes until a release
  of the addon has them.
- Closing an account's sign-in window while its session is still starting
  ends that session once it has started, instead of leaving it running; a
  sign-in window opened again on the account meanwhile shows nothing of that
  session and starts its own only once it is gone, saying so when that takes
  over 15 s.
- The chats' status dots, and the status bar's, show in Windows' contrast
  themes, in the theme's colors, a background chat's as a ring: they were
  not drawn there at all.
- A panic in the core while it held its list of sessions no longer makes
  every later keystroke, resize, reattach and start panic too.
- A chat started again under the id of one being deleted waits for the delete
  rather than losing its registration, hooks file and Codex rollout to the
  delete's cleanup; and a worktree another session went into while the
  deleted chat was quitting is kept.
- Two saves of the chats' ties at once (`chat-ties.json`) can no longer leave
  the older of the two on disk.
- The window looks for a resting chat's saved title only under an account
  folder of Luna's, as its other commands that take one do.
- Writers at once can no longer queue more between them than a byte bound
  lets through, and one page log line longer than its 1 MB bound is written
  when nothing else waits.
- Keys a session does not take are said in its pane (`[keys not delivered:
  …]`), and the core's answer to a CLI's cursor query is never refused with
  them.
- A deleted chat is not started again by a pane that had not let go of it; a
  session killed and started again no longer hears the old one's exit; and a
  chat or helper starting in a worktree being removed with a deleted chat is
  refused, saying so, or keeps it.
- A handoff's threshold notice is queued only once its ask is saved, so the
  notifier no longer drops it as one that no ask stands for.
- A save of the chats' ties waiting behind another as the sessions are
  stopped no longer writes over what was saved before.
- Text joined to a helper's running turn on a stdin its CLI does not read
  counts against the 16 MB a helper may have waiting.
- A resting chat's saved title is looked for in the next round when a round
  stopped before it.
- A helper's delete with its worktree and the sweep of orphan worktrees keep
  a worktree a chat or helper is starting in, and refuse a start into one
  they are removing, as a chat's delete does.
- A Claude Code chat resumed into its worktree by name keeps that worktree
  from a delete or the orphan sweep from its start, not only once its CLI has
  said where it is.
- A session's exit said late, as the chat was started again, no longer marks
  the new session exited in its pane or in what agents are told: each exit
  carries its session's spawn number, and the pane takes only its own.
- Stopping the sessions waits for a save of the chats' ties under way, so
  nothing the stopping did is written after it.
- The sweep of orphan worktrees no longer offers or removes the worktree of a
  Codex chat or helper started with a new worktree before its first prompt,
  or of a Claude Code one started into an unnamed worktree, while Luna does
  not yet know which worktree is theirs.
- A chat's or helper's delete and the orphan sweep keep a worktree a session
  reached through a link or junction to its project, where they name it by
  its real path, and the other way about; on Linux a path in another case is
  no longer taken for the same worktree. The sweep does the same for a chat
  parked in a worktree and for a Claude Code session in a terminal, asks
  all of them again before each removal, and takes a path through a folder
  that no longer reads for in use.
- The sweep of orphan worktrees keeps a Codex chat's new worktree that its
  CLI made while Luna's own start waited, or while the wall clock was set
  back, by no clock at all, and asks again under its last look whether a
  session making one may have made it. The user guide says which sessions
  the sweep cannot see: Codex sessions Luna did not start, and Claude Code
  sessions started in a terminal after its last look or on a config folder
  that is neither Luna's nor the user's own.
- A session started or still running while every session is stopped for an
  update, a core leaving or the PC shutting down no longer lets the chats'
  ties be saved as the stopping left them before the process ends; they are
  saved again only once the update's install fails or the OS is seen to take
  the shutdown back, or, for an update that never came (the installer never
  started, or the window was gone mid-stop), 10 minutes after the stop. The
  window's word that the install failed, said while the sessions are still
  being stopped, takes effect only once they are.
- A session or helper started through a link to its project keeps its
  worktree from a delete by the real path even once the link is gone, and
  one that moved into a `.claude/worktrees` that is a junction elsewhere is
  found there; a start whose folder does not read is not let into a
  worktree while one is being removed, and one already on its way in has
  the removal keep the worktree, saying so; a Codex or Claude Code
  start making a new worktree keeps what its CLI may have made from the
  orphan sweep before its session is listed too. A start held off by a
  removal says why: the worktree it goes into is being removed, or a folder
  on the way does not read, so it cannot be told to be outside it.
- A Claude Code session killed long ago, whose registry entry stayed behind,
  no longer keeps worktrees from the orphan sweep; a folder that does not
  read keeps worktrees only from the sweep, not from a chat's or helper's
  delete; and starts elsewhere no longer have a delete or the sweep keep a
  worktree for want of a quiet moment to look.
- A chat's delete that keeps its worktree, another session being in it, says
  so on the status bar ("worktree kept"), and a helper's delete answers
  `worktreeLeft` with why, where both said nothing before.
- A start no longer waits for a delete or the orphan sweep reading a slow or
  dropped network drive.
- A pane or the login window whose session was killed while its reader was
  stuck is told the session ended, rather than left waiting on a dead one.

### Security

- A settings file's `defaultMode` that Luna does not offer a chat in no
  longer becomes Luna's stock `bypassPermissions`: `dontAsk` starts a helper
  on the account's default in `dontAsk` and opens the new-chat dialog on Ask,
  and a mode Luna does not know counts as `default`, which asks. A helper in
  `dontAsk` opened as a chat starts on Ask, not on the account's default.
- The new-chat dialog's Create waits until the account's settings files have
  answered, so a quick click no longer makes a Claude Code chat in Bypass, or
  a Codex one with no sandbox, before the files' own mode arrived.
- A link from a terminal is parsed before it opens and reaches the browser
  or mail app percent-encoded; one with a control character, longer than
  8 KB, a mail link asking to attach a file, or one that still holds a quote
  (the parser keeps one in a host) is refused, and the log gets
  no more of a link than the scheme of one refused, and none of the system's
  error about one.

## [0.18.5] - 2026-11-17

Luna no longer depends on chrono, which RustSec now lists as unmaintained:
it keeps its times with jiff, and reads and writes them as before.

### Changed

- Luna reads and writes its times with jiff instead of chrono, which RustSec
  lists as unmaintained (RUSTSEC-2026-0543); times are written as before, and
  `cargo-deny` no longer has to ignore the advisory.

## [0.18.4] - 2026-11-17

Luna now installs Claude Code 2.1.325 and runs nothing older. Only the
sessions above a helper send to it or answer it, and you can move a helper to
another of your chats from the window. A lead hears of its helpers while its
own background subagents run, a parent is told plainly when a helper's turn
left nothing running, and a helper's permission request reaches its parent
whole. An idle session no longer holds the PC awake when it comes into view,
asking for an account's models no longer signs it out, and an account whose
login is gone shows signed out everywhere, with Sign in.

### Security

- Claude Code below 2.1.325 no longer runs: the list's `minSafe` rises to it,
  and 2.1.323 leaves the list. 2.1.325 fixes a security issue in how
  zstd-compressed responses are decoded, and Bash permission checks where
  some compound commands ran without asking, an allow rule could run another
  program than the one it names, and some deny and ask rules did not apply;
  Luna's helpers run in `auto` and under allow rules. A version below it
  already current, held by "Use" or kept for rolling back is not started,
  the hold is dropped and the next pass installs 2.1.325; Settings refuses
  going back below it.

### Added

- The core moves a helper, with the helpers under it, to another of your
  chats on the window's word (`background_move`), never an agent's: the old
  chat is told once and owed nothing more by it, its later sends, answers,
  stops and deletes on it are refused naming the new chat, and the helper's
  next turn is told which chat it answers to. The move is refused, saying
  why, for a chat without Luna's tools, one below the helper's privilege or
  without places for it, one under which a helper would sit deeper than a
  spawn could put it, a lead or a helper, or while the helper is being
  opened, deleted or handing off. A helper's row says which chat is at the top
  of its line, which other chats wait on it, where it was moved from, and
  which chats were refused a write into it (ADR-0028).
- In the helper list each helper says who manages it and which chat its line
  hangs from, which of your other chats waits on it and where you moved it
  from; Move to chat… lists your chats, grays out the ones it may not go to with why,
  and moves it on your click; a chat refused a write into it, that it may move
  to, shows as "Move to <chat>?" under it, which opens the same dialog on that
  chat. Deleting a chat offers to pass each of its helpers to another chat, a
  chat that asked for it or waits on it picked to start with and kept; the
  moves come first, a refused one stops the delete, saying why, and a helper
  moved to another chat meanwhile is not deleted.

### Changed

- Claude Code 2.1.325 is on the known-good list, so the default channel
  installs it.
- Text and answers go into a helper only from the sessions above it: its
  chat, and a lead it works under. Another of your chats, even with
  `scope: "all"`, can still read a helper that is not its own and wait on
  it, but no longer send to it or answer its questions; it is told whose the
  helper is and that you can move the helper to it. A helper with no chat
  takes text from no agent. Your chats still send to and answer one another
  (ADR-0028).

### Fixed

- A helper's permission request reaches its parent whole: `ask.detail` in
  `luna_session_get` keeps the command (or path, or URL) up to 8 KB, where it
  was cut to 400 characters with no mark, and past 8 KB ends with `…` and how
  many characters were left out. The notice quotes only its start, marked where
  shortened and pointing to `luna_session_get`. `ask.source` says whether the
  helper itself asks or one of its subagents, where Claude Code says so. A
  Codex approval on a terminal's screen is read from every row its command is
  drawn on, down to its own options, not the first alone, and says so where the
  screen holds only part of the command. `ask.detailCut` counts the characters
  left out, and the notice shows a line break as `⏎`, not a space.
- A helper or lead that ends its turn with nothing of its own running (no
  job, subagent or helper of its own at work, no handoff of its own under
  way, nothing, a usage or context line included, on its way into it)
  no longer reads as busy: its parent's notice says "Nothing of its own is
  running: it will not go on unless you send to it", whatever its last words
  said it was waiting for, on Claude Code and Codex alike. The lead's role
  text tells it never to end a turn saying it is waiting unless something
  will wake it (a helper of its own at work; on Claude Code also a
  background task or subagent), and the guide tells parents that
  a helper's "waiting" proves nothing (#77).
- A Claude Code lead now hears of its helpers while its own background
  subagents run. Its CLI stays up for them after its answer, and Luna used to
  hold the lead's notices until they had all ended, which could take hours.
  The notice now goes in on the lead's stdin and is answered at once, for up
  to 3 hours after its answer, as long as a helper still owes it one (#73).
  One that comes while the lead's CLI is at a turn of its own goes in when
  that turn ends.
  Codex leads end with their turn, so nothing held theirs back.
- Bringing an idle session into view, moving the focus between panes, or
  any change to the panes' layout (a new chat, a split dragged, the window
  resized), no longer shows it as printing in the power chip nor holds the PC
  awake for about a minute and a half: what a session prints within a second
  of Luna resizing its terminal, or of the focus moving into or out of it, is
  taken for the CLI's redraw and no longer counts as output, nor starts a
  power-off's quiet window over. A turn at work still counts, and so does
  what a session prints in answer to keys, a paste or clicks in its terminal
  once that second has passed (a click that moves the focus starts one).
- Asking Claude Code for an account's models no longer kills the CLI while
  it may be saving a renewed token, which could sign the account out: the
  CLI renews a token close to expiry as it starts and saves the new one only
  after it has answered, and Luna killed it at the answer. Answered or not,
  it now gets up to 10 seconds to exit by itself first, what it leaves
  running is taken down after, and Luna waits for that, 12 seconds at
  most, when it quits, restarts, installs an update or is closed by
  Windows' Restart Manager. A CLI that hangs past those 10 seconds while
  saving can still be cut (#75).
- A Claude Code account whose login is gone no longer shows as signed in
  with "token refresh failed" and no way back: it shows signed out with its
  **Sign in** button, whether the CLI cleared its tokens in
  `.credentials.json` or the server turned down Luna's own refresh as
  `invalid_grant` (#76). On such a refusal Luna clears the tokens in
  `.credentials.json` as Claude Code does, under the CLI's locks and only if
  the file still holds the refused token, so helpers and moved chats no
  longer go to it, it stays signed out after a restart, and the refused
  token is not sent again; a file Luna cannot replace is left as it was, and
  its row says so. Luna no longer sends a refresh with an empty token. An
  account on hold, or any other refused refresh, stays a failed refresh. A
  Codex account with an empty token in `auth.json` reads as signed out too,
  and neither is picked for a helper; nor is a Claude Code account whose
  refresh token has run out.

## [0.18.2] - 2026-11-13

Luna now installs Codex 0.169.0, and Settings no longer offers a CLI version
below the minimum safe one: such a version says why instead.

### Changed

- Codex 0.169.0 is on the known-good list, so the default channel installs
  it.

### Fixed

- Settings → CLIs no longer offers **Use**, **Mark good** or **Roll back**
  for an installed version below the oldest safe one, which Luna refuses to
  run: such a version says "below the minimum safe version" instead.

## [0.18.1] - 2026-11-13

Luna now installs Claude Code 2.1.323 and Codex 0.168.0, and no longer runs
Claude Code below 2.1.323: that release fixes permission checks that could
let a session do more than its mode allows.

### Changed

- Claude Code 2.1.323 and Codex 0.168.0 are on the known-good list, so the
  default channel installs them.

### Security

- Claude Code below 2.1.323 no longer runs: the list's `minSafe` rises to it,
  and 2.1.319 and 2.1.322 leave the list. Before 2.1.323 a session started
  with `--permission-mode auto`, which Luna's helpers are and its sessions
  inherit, could start in a mode that allows more where auto mode was
  unavailable, and some `lsof` and `rm` commands skipped their prompts. A
  version below it already current, held by "Use" or kept for rolling back
  is not started, the hold is dropped and the next pass installs 2.1.323;
  Settings refuses going back below it.
- The `minimatch` npm package, which only the lint tools use, goes to 11 by
  a pnpm override, out of its globparts amplification DoS (vulnerable from
  7.0.0 to before 11.0.1). Nothing Luna ships carries it.

## [0.18.0] - 2026-11-13

Helpers can now lead: one spawned with Luna's tools works as a **lead**, with
its own instructions, delegates of its own and auto-handoff at 60%, while its
progress stops flooding the chat above it. Below your chats a session reaches
only its own helpers. Background subagents of a helper are no longer stopped
10 minutes after its turn, and docs/user-guide/context.md shows everything
Luna adds to a model's context.

### Added

- A handoff has a seventh section, **Skills to load first**: the skills the
  next conversation loads before its first reply, and why. The prompt that
  opens it says to load them first, and Luna's facts name the skills the
  conversation before was seen loading or reading, off its transcript
  (Claude Code's `Skill` calls that went through, the skills a person
  started with `/name`, and a `SKILL.md` read; Codex's `<skill>` blocks and a
  `SKILL.md` printed by a command its shell tool ran, the tool's result
  stating exit status 0, not one read inside a code-mode script, which the
  line says where it has none; not a skill's file the conversation also
  edited in its own folder, nor a skill loaded once the chat Luna asked
  called to hand off). A move's document
  carries the same line, the move's own ask left out, and the moved chat is
  told to load what it lists before its first reply.
- Settings → Agents & trust → Helpers: **Helpers per chat**, the places a
  chat's line of helpers shares, its helpers' helpers included (1 to 32,
  8 as before), and **Helpers' mode when not given**: the spawning chat's
  (the default) or the account's.
- `luna_session_spawn` and `luna_session_list` say how many places are in use
  on the caller's line, of how many, and how many under the caller
  (`places`). A helper refused a place hears only the sessions it can delete,
  and the chat at the top of its line is told with its next notice.
- `luna_session_get` on a helper in a worktree gives its last commit's
  subject and up to 20 lines of `git status --short`, for a parent its CLI
  keeps out of that worktree.
- A Claude Code helper may run in `auto` or `dontAsk`.
- Sessions have a role: your **chats**, **leads** (helpers started with Luna's
  tools) and **helpers**. Each is told of its role at the level of an
  instructions file, which outweighs a prompt note and survives a compaction:
  Claude Code reads it as a `CLAUDE.md` of Luna's, Codex in
  `developer_instructions` after its config's own value (ADR-0026).
- The library's **For** column takes any of the three roles. Instructions for
  some roles only reach each such session as Luna starts it, never through an
  account; several for one role all go, in name order. One that, with the
  others for its role, would not fit on a Codex command line is marked so.
- **System texts** in the library: what a lead and a helper are told of their
  role, the note after their tasks, and what a chat is told (nothing by
  default), each with Luna's own text and one override of yours, beside the
  handoff's instructions.
- `constraints` on `luna_session_spawn`: text the helper and every session
  under it are told last among their instructions, at every start and resume.
  They may only narrow the rest of a session's instructions: where they
  conflict, the stricter applies. A spawn adds to what its caller carries;
  nothing removes any. Shown in `luna_session_get`. A Codex helper you open
  as your own chat keeps them, with its role, in its conversation, and its
  **What Luna applied** says so; a new chat drops them.
- A lead whose delegates have all finished (its helpers answered, what its
  CLI ran in the background over) and that says nothing of it is woken by
  Luna, once per such end: "Your delegates have finished: …", a helper that
  answered within seconds of the lead's last turn too. Its parent hears of
  the turn that brings, what the lead wrote before included, or that it
  seems stuck if that turn says nothing.
- An answer that covers several requests to one session (a spawn and a send,
  two sends) says which is whose: requests are numbered per caller (the spawn
  1, each send one more, a `requestKey` named), the notice says it answers
  several, and the answer file, `luna_report_get` and `luna_session_wait`
  open each request's part with "Re request N".
- `expectReply: false` on `luna_session_send`: the helper's answer to it
  wakes the caller only if it opens on a status word or is a report of 400
  characters or more; it stays in the report.
- `budgetPct` on `luna_session_spawn`, and Settings → Agents & trust →
  Helpers: **Tell me when a helper's context passes** (50% unless changed, or
  never). Past it, every notice about the helper ends "(context N%)"; past
  85% a notice says so on its own, once.
- **Auto-handoff for leads** (Settings → Agents & trust → Helpers, on at 60%
  by default): a helper with Luna tools is offered `luna_session_handoff`, and
  past that share of its context, at the end of a turn, Luna asks it for a
  handoff. It goes on in a fresh conversation of its own as its turn ends, in
  the worktree it works in, with the same id, role, constraints and helpers;
  its parent hears of it with its next notice. A lead that can write no file
  goes on from a handoff Luna writes from its records. What its parent asked
  before is owed by the fresh conversation under the same request numbers,
  and notices about it give that conversation's context share. Its parent is
  not advised to replace it as its context fills.
- [What Luna adds to a model's context](docs/user-guide/context.md), linked
  from the README: every text Luna puts before a model (MCP instructions and
  tools, role texts and notes, skills, hook answers, notices, handoff and move
  texts, what Luna types in), who gets it, when, its size in tokens and how to
  change or turn it off, with totals by role. A unit test checks the page's
  sizes against the texts.

### Changed

- Luna adds less to a model's context. The MCP instructions no longer send a
  conversation to read two guide topics (~2,200 tokens) before its first
  spawn; they say where the guide is. Tool descriptions drop the lists of what
  they return (the guide has them), and the tool list is held to 9,000
  characters again. Notices drop the tails that named `luna_session_send` or
  `luna_session_stop` and "(its report picked by length)" (a read still says
  `reportGuessed`), keeping `luna_message_list` with `screen: true` only where
  a turn is quiet or stopped on a prompt Luna cannot read, and the breaker's
  line is shorter. The guard's refusal is shorter, gives one bash and one
  PowerShell way to a deadline (PowerShell's `timeout` only waits), and no
  longer names a skill Luna does not ship. The handoff's steps are said once, in
  `luna_session_handoff`'s answer: its description and the asks point there,
  and Luna's `session-handoff` instructions and `role-lead` text no longer
  repeat them.

- A lead's turns no longer wake its parent while its own helpers or its CLI's
  background work are still at it, a long interim report included, and it is
  never told "NOT done yet" of one: what it writes waits in its report for
  the notice that comes once they are done. Its answer to a send of the
  parent's still goes, and so does a message that opens on `DONE`,
  `BLOCKED`, `QUESTION`, `FAILED` or `PLAN`; questions, prompts, errors and
  exits as ever.
- `budgetTokens` on a spawn is deprecated for `budgetPct`: still taken, and
  read from saved helpers, as the share of the window it is.
- The notice that a helper has only idle processes left names what its
  transcript started them as (Claude Code's background calls, Codex's
  commands still running), not the processes alone.
- Auto-handoff ticked on a chat already past its threshold, or set lower than
  where it stands, asks as soon as the chat is at rest rather than at its
  next turn's end. Turned off before Luna typed its notice, the notice is
  not typed, even one Luna was about to type. Nor does it go in while a
  `/clear` or `/new` you just sent may still be on its way to the CLI, and
  one Luna cannot place in the conversation it asks waits without holding
  up the chat's other notices. A conversation a handoff began
  is spared until it has grown 5 points past where its first turn ended,
  however late it is first looked at: one handed off with Auto-handoff off
  and gone on since is asked once it is turned on, if it has grown so.
- A helper reaches only the sessions under it, one with Luna's tools
  included: `scope: "all"` is refused to it in every tool, as is any session
  outside its subtree (the person's chats, its parent, another chat's
  helpers), and it no longer sends desktop notifications or sets the PC's
  power. The person's own chats keep that reach
  ([ADR-0025](docs/adr/0025-a-helper-reaches-only-its-own-subtree.md)).
- A spawn that names no mode takes the spawning chat's own, or across CLIs
  the highest mode the chat's privilege covers, instead of the account's
  default; `settings.modeFrom` says which.
- The note after a task from another agent names nobody: it opens
  `[A note, not part of the task: …]`, no longer speaks of an operator, Luna or
  other sessions, and older notes still come off what a session was asked.
  Helpers are no longer started with `--append-system-prompt`.
- Library audiences of earlier versions read as roles: **Both** is every
  session, **Chats** your chats, **Helpers** leads and helpers. Instructions
  for your chats stay in the accounts with a neutral line saying whose they
  are; instructions for helpers leave the accounts and go per session.
- Instructions made every session's are refused also where the
  instructions already laid into accounts name each account they would reach
  as closely or more (`claude` and `codex` together cover `all`), not only
  where both name the same accounts: there they would reach nobody.
- **Upgrade note:** library audiences are saved so Luna 0.17 still reads the
  settings file: as **Chats** or **Helpers** where the roles match one of
  those (helpers being leads and helpers), the roles themselves beside that.
  Rolled back to 0.17, an entry for a set it has no word for (leads alone,
  helpers alone, chats with one of the two) is for every session, and
  instructions for your chats alone go into the accounts as 0.17 lays them
  out. Once 0.17 has saved the settings, 0.18 reads its words again: those
  sets come back as every session. Narrower sets do not survive a save by
  0.17; pick them again in 0.18.

### Fixed

- A handoff in a project whose `SessionStart` hook takes a while (a git
  sync) no longer gives up a minute after typing the new conversation's
  prompt while the CLI still holds it, nor types the whole prompt into it
  again once it is at work on it. The prompt counts as taken once Claude
  Code has queued it; where the settings give the CLI `SessionStart` hooks,
  the wait is up to five minutes; and a failure line whose prompt went in
  after all is dropped, the handoff recorded as through. A move's line is
  waited for the same way.
- A new Claude Code chat or helper opens on the effort Claude Code itself
  would use for its model. Claude Code keeps effort per model (`/effort`
  saves it under `modelSettings`), and the account's top-level `effortLevel`
  counts only for older models; Luna read only that one key, for every
  model. Each model now gets the level the settings files keep for it, else
  its own default, the dialog naming the file and key, and moves to it when
  another model is picked; `luna_account_get` gives `effortByModel`.
- A notice no longer says a helper "finished its turn without a reply" when
  it wrote something since its caller asked and only its last turn, on a
  notice of Luna's, wrote nothing: what it wrote comes with the notice.
- Text sent to a helper while a stop between its turns ended what it left
  running is no longer lost when the turn it was to start cannot start: its
  sender hears of it as undelivered with the next notice.

- A Claude Code helper's background subagents are no longer stopped 10
  minutes after its turn: Claude Code 2.1.319+ stops what a `-p` run left in
  the background that long after its input closed, unfinished and uncommitted
  work with it, and Luna closes a helper's input with each turn. Its turns now
  wait up to 3 hours for that work (`CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`, in
  "What Luna applied"), not forever, so a forgotten watcher cannot hold a
  helper for good. A helper that has answered but still waits on its
  background work is told to its caller after 30 quiet minutes, naming the
  commands, Monitors and subagents it waits on and the processes in its job.
  When the CLI stops that work, the caller's notice says so instead of "it
  has said nothing", across a restart of Luna's core too.
- A Codex helper's caller hears when `codex exec` interrupted the subagents
  the helper's turn spawned as that turn ended: Codex 0.167.2 stops them
  there, their work unfinished, and exits as if all went well. Luna read the
  turn as done and said nothing of them.
- In the new-chat dialog, a model picked now opens on the effort kept for it
  even where the level shown before was one it does not take, rather than on
  its catalog default, and keeps it when another folder is picked.
- Helpers spawned side by side with `worktree: true` in one repository no
  longer fail with "unable to stat just-written file": their worktrees are
  made one at a time.

## [0.17.0] - 2026-11-13

A chat can hand off to a fresh conversation whenever you ask: **Hand off now**
in its "…" menu has the chat write its own handoff and go on from it, and
auto-handoff only asks for the same at its threshold. Moving a chat to another
account has the chat write its document too; Luna's own is used only when you
pick it or a usage limit stops the chat.

### Added

- **Hand off now** in a pane's "…" menu: any chat with Luna tools writes a
  handoff and goes on from it in a fresh conversation, with no threshold set.
  Grayed with why where the chat could not answer; the core's refusal shows
  over the pane. The ask lapses 10 minutes after Luna types it, and asks
  nothing before; one Luna could not type within 10 minutes is withdrawn,
  saying so. The menu and the chip show it as the core holds it, across a
  window reload and with the chat's CLI not running.
- **Move to another account…** has the chat write its own document by
  default, for any chat with Luna tools. Luna's document from records is
  taken only when you pick it: before the ask, while it waits (**Use Luna's
  document now**), or after a failed ask (**Build from records**). It is
  picked for you only while a usage limit holds the chat, with the window,
  its reset and how old the usage reading is.
- A failed move ask says why, and offers **Ask again** where another ask may
  go through. The preview says who wrote the document.

### Changed

- Every helper is told to install nothing and change nothing machine-wide or
  in its account unless its task names it, and to give its caller the command
  instead.
- `luna_session_handoff` is listed to every person's chat with Luna tools,
  and answers only when the chat is asked: by Hand off now, by auto-handoff's
  threshold, or by a move. Unasked, it refuses. An ask holds only for the
  conversation it was typed into, a move's ask too, and a handoff called for
  there is given up, nothing cleared, if you start another conversation
  before Luna switches. The continuation goes only into the conversation
  Luna's reset opened: if you start one of your own as Luna resets, or
  Luna's core stopped mid-switch, and Luna cannot tell the conversation the
  chat is on is the one its reset opened, the handoff is given up with only
  its copy's path said there. A failure's line that carries the
  continuation is typed only while the chat is still on that conversation,
  else as a line naming the copy. A chat answering a move's ask that was
  since decided otherwise hears that the move is over, not that nobody
  asked it.
  Every such chat gets its private drafts folder at its start.
- Auto-handoff now only asks at its threshold; turning it off closes only its
  own ask. Its ask closes when the threshold re-arms. A move of the chat,
  asked of it or built from records, closes its ask and drops its notice not
  yet typed; it asks nothing while the move is under way, preview and all,
  and asks again once the move ends with the chat not stopped (before its
  stop step, or in a move that keeps it running), if it is still past its
  threshold. Hand off now is refused for the whole move too.
- A usage limit counts as holding a chat only until every window of its
  model is read after the stop and not full, or their resets pass. A Codex
  limit is judged by its own newest reading, not by another model's, and a
  model's own limit with no reading since the stop keeps the chat held; its
  reading is kept however old, a full one days from its reset included.

### Fixed

- A move whose ask for the chat's document failed no longer switches to
  Luna's document without a word.
- A move's instructions follow the person's handoff override in the library,
  under the move's own rules.
- A usage limit scoped to one model is judged by the model of the turn it
  stopped, not the one that answered last: a Codex chat switched to Spark
  stays held by Spark's full limit. A Claude Code chat, whose failed request
  names no model, is judged by the model that answered last, a `/model`
  switch included, before the model it was started on.
- A Codex chat watching a subagent (`/subagents`) no longer has its handoff
  ask closed as if it had left its conversation.
- Auto-handoff asks again once the person's ask that took its place lapses
  or is withdrawn, once a move that took it ends with the chat not stopped,
  and once it is turned on again, rather than leaving a chat past its
  threshold unasked.
- A failure's line carrying the continuation is looked at again with your
  keys held, right before it goes in, and waits while a key of yours since
  Luna's look may not have reached the CLI yet: a `/clear` or `/new` of
  yours just before no longer lets it into the conversation you started.
- A move of a chat you began withdraws your Hand off now still open, saying
  so in the pane and on the desktop, instead of leaving it to reset the chat
  mid-move; a move is refused while a handoff of the chat is under way, and
  no handoff is scheduled while a move is.
- A move's ask fails at once, saying why, when the chat goes on in another
  conversation, instead of waiting out its ten minutes; Ask again is offered.
- Two refusals and a desktop notice about the person's handoff ask no longer
  carry a run of stray spaces.
- Luna's document from records leaves out the turns its own ask opened in the
  chat.

## [0.16.0] - 2026-11-12

A CLI version can now be marked good as well as bad, and either mark taken
back; a pane's title bar is down to the buttons used often, with the rest in
its "…" menu. Claude Code 2.1.322 and Codex 0.167.2 join the known-good list.

### Added

- **Mark good** in Settings → CLIs: an installed CLI version this Luna does
  not list becomes one the known-good channel may install, on this machine.
  **Clear bad** and **Unmark good** take a mark back, also on a version no
  longer installed, now listed under the versions: a bad mark could not be
  undone before.
- A CLI version whose first three sessions all got past their start is
  tagged "first 3 sessions ok", and the log says so once.

### Changed

- Claude Code 2.1.322 and Codex 0.167.2 are on the known-good list, so the
  default channel installs them.
- A pane's title bar keeps only the "…" menu, delete, peek, take off the
  board and "Not waiting". Rename, chat color and What Luna applied moved
  into the "…" menu, which no longer repeats the buttons beside it; a
  double-click on a chat's name renames it.
- The awake hold is logged as INFO, not as a warning.

### Fixed

- A helper turn's log line no longer holds the chat's hook and guard secret
  (a Codex start passes its guard URL in a `-c` argument), nor the helper's
  identity line whole, which made up most of the log.
- The data folder's privacy check at start no longer takes what WebView2's
  Chromium adds to its own files (denies, and a grant to its network
  sandbox's capability) for a folder open to others, so a start no longer
  warns of them and takes them away for Chromium to add back.

## [0.15.0] - 2026-11-11

A chat can move to another account of its CLI when this one runs out:
"Move to another account…" in its "…" menu hands the work over in a document
you read and may edit before it goes, written by the chat itself or put
together by Luna from its records.

### Added

- **Move to another account…** in a chat's "…" menu: the chat goes on as a
  new chat on another account of the same CLI, from a document you read,
  may edit, and send. Luna writes it from the chat's records, or a chat with
  auto-handoff on writes it itself. Folders of accounts and Luna's own are
  cut out of it, secret-shaped strings taken out, and Send goes with exactly
  the text shown. A Claude Code chat in a worktree goes on in that worktree,
  its old chat stopped first; a Codex chat in a worktree does not move.
- A pane offers the move when its account is at 90% of a usage window, or a
  usage limit stopped its chat's last turn, Codex's included (read from its
  rollout).

## [0.14.0] - 2026-11-11

A chat whose turn is over but whose subagents, jobs or helpers are still at
work now reads "background", with its own dot and count. The library refuses
to write rather than go on unlocked, and renaming an account no longer loses
what Skills & instructions knew of its copies.

### Security

- The `rustix` crate goes to 1.1.6, out of RUSTSEC-2026-0486 (its xattr
  functions marked unwritten bytes as initialized for a zero-length buffer).

### Added

- A chat has a new state, **background**: its turn is over but a subagent, a
  job its turns started or a helper it awaits is still at work. Its dot is blue
  with a slow pulse, and the status bar counts these chats and names them on
  hover. A job idle for 2 hours stops counting, as it stops keeping the PC awake.

### Changed

- A Claude chat whose background subagent works after its turn has ended no
  longer reads "working": it reads "background".
- The list of running sessions says "background:" for what runs between turns.

### Fixed

- Skills & instructions: where Luna cannot lock its library (a disk that
  cannot lock files, a lock file in the way), changes, Sync all and a system
  skill's adoption are refused with the reason instead of going ahead
  unlocked, when the window and a starting session could undo each other's
  records. Sessions still start, without their pass, and the window still
  shows the library.
- Renaming an account no longer loses what Skills & instructions knew of its
  copies: changed copies stay changed rather than turning into someone else's,
  kept copies and places left out stay as they were, instructions meant for
  chats or helpers alone keep that line Luna's to take off, and Claude Code's
  copies for listed folders move to the new name. Deleting an account forgets
  its copies and places left out.

## [0.13.0] - 2026-11-11

Sync all in Skills & instructions makes every account hold what the library
says, in one click, and Luna now keeps track of copies a grid no longer wants.
A chat's title bar shows its helpers and what they are doing, with their list
on hover, and the new-chat dialog offers the Claude models each account may
pick, straight from Claude Code.

### Changed

- Skills & instructions: **Sync all** takes the place of Sync now and makes
  every account hold what the library says, putting back deleted copies and
  replacing changed ones (after a confirmation, backed up for 30 days); places
  left out stay out. With several copies deleted, **Put all back** above Needs
  a look restores them in one click instead of one row at a time.
- Skills & instructions: a copy no longer meant for its place but changed
  there is no longer forgotten after one note. It waits under Needs a look,
  with its differences, until you **Take out** (backed up for 30 days) or
  **Keep** it as your own; **Sync all** takes every such copy out too.
- A chat's pane title bar sums up its background helpers without a click: a
  pill by the name with how many work, are idle and ask (a "!" sign, not only
  a color), and the names of those at work as far as the pane has room, asking
  ones first. The bar's settings moved to its right, past the free space,
  and the name has a maximum width.
- The helper list opens on hover, on keyboard focus or on a click or tap, from
  the pane's pill and the row's count alike, in Working and Idle tabs, and
  shows each helper's last activity and the first line of its task.
- A narrow pane folds the recolor, rename, What Luna applied and delete
  buttons into a "…" menu.
- The new-chat dialog lists the Claude models each account may pick, as
  Claude Code's own `/model` does, instead of four fixed names: a new model
  family shows up without a Luna update, older versions are under **More…**,
  and the effort buttons are the chosen model's own (none for a model that
  takes no effort). Luna reads the list from the account's Claude Code cache,
  or asks Claude Code for it in the background without starting a turn, and
  never takes another account's. Helpers spawned through Luna's tools and
  `luna_session_list` use the same list. Codex already worked this way.

### Fixed

- Skills & instructions: two copies of one name backed up in the same
  millisecond (Sync all over several accounts) no longer share a backup
  folder, the second overwriting the first. A link or junction in an
  account's folder on the way to a copy (its `skills` folder, say) is refused
  rather than followed when Luna writes, replaces or takes out a copy there.

## [0.12.0] - 2026-11-10

Auto-handoff's instructions are now a skill Luna serves only to the chat that
turned it on, and the library's new System skills section lets you override
them. A Claude account can be signed in from Luna on Windows again, usage shows
only the windows the provider sent (no more "5 hours" at 0%), every dialog fits
a short screen, and the Wait guard has a default in Settings and is kept per
folder.

### Security

- The core keeps no credential. Through 0.11 every command to the core took
  a token from `core.json`, a file every process of yours could read, a CLI's
  sandbox included; on Windows a sandboxed command was refused at the core's
  loopback port, but the same command reached the core through any plain
  loopback forwarder (measured with Codex 0.167.0). The core now listens on an
  endpoint of its own, a named pipe on Windows and a socket in Luna's private
  `core/` folder elsewhere, and lets in only your processes that the OS marks
  unconfined: Codex's Windows sandbox is refused the pipe's open, and on Linux a
  process in another user namespace (Codex's bubblewrap sandbox), with
  `no_new_privs` set, or under more seccomp filters than the core is turned
  away. `core.json` holds the core's pid and the
  endpoint's name, nothing that lets anyone in
  ([ADR-0021](docs/adr/0021-core-endpoint-by-os-identity.md)).
- A core of 0.11 still running when this version starts is asked how many
  sessions it runs and, with none, to stop, as a core of another build always
  was; with sessions the banner asks you to restart it.
- Only a chat with Auto-handoff on is told of it. The agents' guide no longer
  has a Handoff topic or section, which every session with Luna tools could
  read, a chat's settings as another session reads them (`luna_session_get`, a
  listing) no longer show its threshold, and a session not offered
  `luna_session_handoff` that calls it all the same is answered as for a tool
  there is not. A session that reads the chat's conversation with
  `scope: "all"` still sees the notices in it, as it sees all of it.
- A chat writes its handoff in a private folder of its own in Luna's data
  folder, not the system's temp folder, which others may share; a Codex chat
  is given that folder to write in (`--add-dir`) where its sandbox writes at
  all, and one under a read-only sandbox is told it can write no file. Where
  a start cannot make that folder private, the chat is given and named none
  and writes its handoff outside Luna's folder; What Luna applied says why.
- Auto-handoff's records and copies in Luna's data folder are kept from
  anyone else who can write there (a data folder others share). Through 0.11
  `handoffs.json` was read through whatever link stood at its name, and a link
  planted at the `handoffs` folder or a chat's folder took the records and
  copies to a folder another user holds. Each folder on the way is now checked
  from the top down, a private folder of yours with no link or junction, before
  anything below it is read, written or given to a CLI; the records and a copy
  are read only as private files of yours, by their handle; and a switch, a
  fresh one or one a core restart took up, types nothing until the copy it
  points the next conversation at is the one on record (its SHA-256).
- The library's override of the handoff's instructions is served only as a
  file of your own making, not a second name of another file nor another
  user's file, and is read alone and no further than its 64 KB: nothing beside
  it in its folder, a FIFO or a large file, can hold up or swell the read.
- A skill of yours in the library named `session-handoff` is laid out nowhere,
  and a copy of it laid out before is taken out unless changed there since: in
  an account it would tell every session there of the handoff. Its row in the
  window says so and offers to make it the handoff's override; no new skill
  takes the name.

### Added

- The Skills & instructions window has a **System skills** section, apart from
  your skills, for the handoff's instructions: whose text chats are served
  (Luna's own with its version and hash, yours with its path, or yours that
  will not do and why), **Edit** (your override, starting from Luna's text),
  **Compare with Luna's** and **Back to Luna's** (your override into Luna's
  backups). It has no accounts, audience or folders: one override for everyone.
  Where the backups are on another drive and a save changes your override
  while it is copied there, it is kept aside in the library's `system/` folder
  instead, not served, and the section names where.

### Changed

- Auto-handoff's instructions are served by its own tool: `luna_session_handoff`
  without a file answers how to hand off, where the file goes, what Luna adds
  by itself, and the instructions for the file, Luna's own (built in) or one
  override of yours for every chat, `system/session-handoff/SKILL.md` in the
  library. One that will not do is not used, and the chat is told why. The
  first notice sends the chat to the tool; the firm one, near where the CLI
  compacts, carries the file's headings itself
  ([ADR-0022](docs/adr/0022-content-luna-serves-at-its-own-trigger.md)).
- A chat whose CLI compacted its conversation before a handoff, or that went on
  with a model of a larger window, is asked again once past its threshold, and
  its title bar chip reads **handoff N% · asked**, saying when in its tooltip;
  only a fall in tokens counts as a compaction there.
- The chat's What Luna applied panel says whose handoff instructions it gets,
  with Luna's version or the override's path and the text's hash, and warns of
  a `session-handoff` skill in its folder or account, which Luna never uses.
- The next conversation's prompt is made as it is typed, after the reset, not
  before; it names each helper's model, effort and transcript, quotes names and
  tasks as data, and says that approvals the handoff quotes hold as far as the
  user's quoted words go and no further. A file written to Luna's own
  instructions that lacks one of their headings is named in the answer, not
  refused. Each handoff on record keeps which instructions it was written by,
  the firm notice's checklist where that was all the chat had.

### Fixed

- The new-chat dialog's Wait guard started off every time, with no default in
  Settings and nothing kept for a folder. It now starts like the other boxes:
  from Settings → Chats (off unless you turn it on), or from the folder's own
  start, which "keep for this folder" now keeps it in, "back to …" restores and
  picking another folder resets. Ctrl+Shift+N takes the same start. On Codex
  the box shows off, and the chat starts without it, unless hooks run unasked.
  A folder's start kept by an earlier version leaves the guard to Settings.
- A usage window the provider did not send showed as 0%. Claude's usage
  endpoint stopped sending the 5-hour session window, and every Claude account
  then had a "5 hours" window at 0% with no reset, in the Accounts window, the
  status bar and what `luna_account_list` and `luna_account_get` give agents.
  A window that is not sent is now left out everywhere, the account choice of a
  spawn given a list included, which judges an account by the windows it has.
  A Codex answer with no window left no longer keeps the last ones on show,
  and neither the CLI's cache nor a Codex rollout stands in any more for a
  newer answer from Luna, which brought back a window that answer no longer
  had.
- A Claude usage row of a kind Luna did not know was dropped without a trace,
  so a new or renamed window vanished. It is now shown under the server's own
  name for it with its kind, "monthly (monthly_all)", and its kind is logged
  once. A Codex window of a length other
  than five hours or a week was already shown, named by its length; "1 day"
  and "1 hour" no longer read "1 days" and "1 hours".
- Signing a Claude Code account in from Luna works on Windows. The login
  window's session wrote its settings to `hooks\login:claude:<name>.json`, a
  name Windows refuses, and never started. A login now writes no file at all
  (its one setting, the core-folder deny, goes on the command line), and every
  file Luna names for a session spells the session's id as a name every
  volume takes. Codex's login wrote nothing of the kind and was not affected.
- A chat is no longer started in a folder its CLI cannot run in. A folder that
  no longer exists, or a Git worktree asked for outside a git repository (where
  Claude Code and Codex both exit at once), is said in the New chat dialog
  before Create, in the pane of a chat whose folder has gone, and to an agent
  spawning a helper there. Claude Code's `WorktreeCreate` hook, which makes a
  worktree without git, is let through when the account's or the project's
  settings name it; where it could come from a source Luna does not read (an
  enabled plugin, managed settings, a settings file or policy key it could not
  read), the dialog only warns.
- The CLI canary no longer blames a new Claude Code or Codex version for an
  exit that was not its doing. A session that ends on a cause outside the CLI
  (a worktree asked for outside a git repository) or that you or Luna stopped
  (a chat deleted or restarted, the sign-in window closed, a helper stopped)
  is not counted, and the next session is watched in its place. On the
  0.11.0 test build two chats in a folder outside git raised "2 of the 2
  sessions ... failed soon after starting" for Claude Code 2.1.319.
- On a short screen (1024×600, or a laptop at 125% or 150%) the bottom of New
  chat was cut off with no way to scroll to it, Create and Cancel included; at
  150% so were the buttons of a long confirmation (an update's notes with
  sessions running) and the bottom of the sign-in window. Every dialog now
  fits the window: its title bar and its buttons stay in view and the part
  between them scrolls. A long menu or popover (a chat's helpers, an
  exception's accounts, the browsers a link can open in) scrolls rather than
  run off the window, and one closes once a scroll moves its button away or
  the window is resized rather than stay over the wrong row. New chat's account list opens over the
  dialog, below its box or above it, wherever there is more room.
- In a chat's list of helpers, each helper's Delete stood past the list's
  right edge and "Open as chat" broke onto two lines; a helper's four buttons
  now fit its row, each label on one line.
- A Codex helper with Luna's tools was offered `luna_permission` beside them,
  a tool only a Claude Code helper's CLI calls (its permission prompts), so
  its model paid for a tool it must never use and could call it by mistake,
  which held an ask for its parent to answer. Only a background Claude Code
  helper is offered it now; from anyone else a call to it is refused as an
  unknown tool.

## [0.11.0] - 2026-11-09

Settings is a dialog of pages, each CLI follows a known-good or latest channel
you can roll back, a chat can hand itself off to a fresh conversation as its
context fills, and Luna changes nothing in a CLI's behavior without asking and
shows what it applied. Helpers always run in the background, and a library
skill or instructions file can be kept to your own chats or to helpers.
Breaking for agents: Luna's tools are renamed `luna_<resource>_<verb>`
(`luna_spawn` is `luna_session_spawn`, and so on), the old names only answer
with the new list, and visible helpers are gone.

### Breaking (for agents)

- Luna's MCP tools are named for the thing they act on and what they do,
  `luna_<resource>_<verb>`, sixteen of them: `luna_session_list`,
  `luna_session_get`, `luna_session_spawn`, `luna_session_send`,
  `luna_session_answer`, `luna_session_wait`, `luna_session_stop`,
  `luna_session_delete`, `luna_message_list`, `luna_report_get`,
  `luna_account_list`, `luna_account_get`, `luna_run_list`, `luna_guide_get`,
  `luna_notification_send` and `luna_power_set`. The old names (`luna_list`,
  `luna_sessions`, `luna_spawn`, `luna_send`, `luna_answer`, `luna_read`,
  `luna_wait`, `luna_kill`, `luna_delete`, `luna_guide`, `luna_notify`,
  `luna_power`) are gone: called, one answers with the tools there are now. A
  session already running keeps the old list until its CLI reconnects.
- A listing is compact rows, a page at a time, filtered before anything costly
  is read (`luna_session_list`, about 60-80 tokens a row); one session whole is
  `luna_session_get`; accounts are `luna_account_list` and `luna_account_get`;
  past spawns are `luna_run_list`, compact and limited.
- `luna_session_wait` returns the report by default, with how many other
  messages there are and a file of all of them (`reply: "all"` or `"none"`
  for the rest), and the terminal only with `screen: true`. `luna_report_get`
  gives the report alone, starts the helper's autoDelete count over, and with
  `ack: true` collects the answer so no notice follows.
- Arguments say their units: `timeoutSec`, `quietSec`; a read's left-out count
  is `rest`, its tool-call markers `toolCalls`; `luna_session_delete` takes
  `id` or `ids` and answers `already` for one deleted before.
- `luna_guide_get` takes a topic from a fixed list, the tools' names and
  `notices`, `restart`, `helpers`, and with none gives a short index. The
  instructions carry a short recipe for a safe spawn and name the two topics
  to read first; nobody is asked to read the whole guide any more.

### Added

- **Auto-handoff** for a chat with Luna tools, ticked in the new-chat dialog
  or the chat's What Luna applied panel with a threshold (70% of the context
  unless changed). Past it, at a turn's end, Luna asks the chat for a handoff
  file, with the steps and its sections, and a firmer second time near where
  the CLI would compact. On the chat's call of `luna_session_handoff`, offered
  to that chat alone, Luna copies the file, waits for the chat to be at rest
  (a draft holds it), types `/clear` (Claude Code) or `/new` (Codex) and then a
  prompt pointing the new conversation at the copy, with the facts Luna knows:
  helpers and their state, branches, answers owed, text not yet delivered,
  accounts, the chat's settings. Helpers, debts and notices carry on; the chat
  keeps its row, and a divider over its terminal opens the handoff and the
  conversation before. A switch a core restart cuts off is taken up where it
  stood; one that fails leaves the old conversation going, with a notice. See
  docs/user-guide/chats.md and ADR-0020.
- Each skill and instructions file in the library is for your own chats, for
  helpers, or for both (the default), picked in the Skills & instructions
  window's new **For** column. Claude Code sessions of the other kind are
  started without it (`claudeMdExcludes`, `skillOverrides`); Codex skills are
  turned off per run, and since Codex reads its account's `AGENTS.md` in every
  session, instructions for one kind are laid out with a line saying whose
  they are. What Luna applied lists what the audience kept from a session.
  See docs/user-guide/library.md.
- Luna's note to every helper also tells it what it still owes: to stop, before
  its turn ends, the background work it started that nothing needs any more
  (watchers, wait loops, dev servers; not helpers it waits on, nor what its
  task keeps running), keep each caveat beside the claim it limits, and send,
  push or post nothing outward unless its task asks.
- "What Luna applied" (the ⓘ button on a chat's title bar): everything Luna
  added to the chat's CLI at its latest start, grouped as your choice,
  runtime, boundary or workaround, each with its value and why, and what Luna
  wrote into the account (the folder's trust, the library's copies). Tokens
  and Luna's local addresses are never shown. A helper kept to Luna's MCP
  server and with its auto-memory off shows both as boundary items.
- **Watch** in a chat's helper list shows that helper's conversation,
  read-only and live: what its agent asked and what it said, tool calls marked,
  updating every second while it works. A long conversation shows its latest
  part, without very long entries such as a tool's whole output, and says so.
- Each CLI follows a channel, chosen in the new Settings → CLIs: **Known-good**
  (the default) installs the newest version this Luna release lists as checked
  with it (`src-tauri/cli-known-good.json`, which also names the oldest version
  allowed to run); **Latest** installs each new release, as before. A new
  version is run once offline before it is used (its version, every flag Luna
  passes in each command's help, Codex's hooks config) and marked bad if it
  fails. The first three sessions on a new version are watched; two that fail
  soon after starting bring a notice, a status-bar chip and **Roll back** in
  Settings. Nothing rolls back on its own. See docs/user-guide/updates.md and
  ADR-0019.
- Settings → CLIs lists the installed versions of each CLI, tagged current,
  previous, known-good, in use or bad, with **Use** to go back to one (its
  files checked against their checksums first, and held there until you
  follow the channel again) and **Mark bad**.
- `luna_session_get` shows the CLI version a session's process last started
  from (`cliVersion`).

### Changed

- The version before the current CLI is always kept, and so is any version a
  session still runs on: an update no longer sweeps them, which on Linux and
  macOS could delete a running Codex session's folder. Each Codex install now
  records every file's checksum, not only its size.
- The floor below which no CLI version is downloaded rises when a version
  becomes current rather than when it is downloaded, and Codex has one too.
- Settings → Updates shows Luna and the core; the CLIs moved to their own page.
- Settings is a wide dialog with its pages listed on the left (General, Chats,
  Agents & trust, Links, CLIs, Updates) and only the page scrolling, in place of one
  narrow column of ten sections. Every setting is a row with its control on
  the right and one line on what it does; what a change costs (helpers above
  their chat, a deleted worktree's uncommitted work, accounts moved by hand)
  stays in view, and the rest of each explanation folds into a "How … works"
  line. Help text is 12 px at the least and passes WCAG AA in both themes.
  Lists say when they are empty, link exceptions are added from a menu, and a
  browser's long command line can be shown in full or copied. The page list
  and the exception menu work from the keyboard, Tab stays inside the dialog
  and the focus returns to what opened it, and a draft on one page survives a
  look at another. See docs/user-guide/settings.md.
- Confirmation dialogs (deleting a chat, an update, a library change) take
  the focus when they open, keep Tab inside them, leave the window or dialog
  behind them unreachable until they close, and then give the focus back to
  the button that opened them. Enter on a focused Cancel now only cancels.
- Luna is a runtime, not a provider configurator (ADR-0016): it adds to a CLI
  what running it needs and what protects its own boundary, changes nothing
  else without the person's say, and shows what it applied.
  - The guard against endless waits is off in chats unless "Wait guard" is
    ticked in the new-chat dialog; helpers keep it. Chats with Luna's tools no
    longer get it by default.
  - The new-chat dialog asks "Trust this folder in <account>", unticked;
    unticked, nothing is written and the CLI asks itself. A chat an agent
    starts never writes trust (a Codex helper is trusted for its own runs).
    Quick chat opens the dialog for a folder the account has not trusted.
  - Codex: `approvals_reviewer="user"` only for helpers; `windows.sandbox` only
    when the account's `config.toml` names none;
    `check_for_update_on_startup=false` passed on every start and no longer
    written into new accounts (lines already there stay); a helper gets
    `--skip-git-repo-check` only outside a Git repository.
  - Claude Code: with the library's instructions, the other folders added to a
    session (Luna's notes folder, the library's skills folders, the user's own
    `additionalDirectories`) are no longer read as memory.
  - Chats that had the guard because of Luna tools are named in a notice
    once; a chat's ⓘ panel turns the guard on for it.
- **Breaking for agents:** every helper runs in the background. A Codex
  helper's `approval` is `never` (the default) or `auto-review`; one that asks
  a person (`on-request` and the like) is refused, as nobody is there to ask.
  `luna_session_spawn` answers with `id`, `settings`, `turnsEnded`, `sameFolder`, the
  worktree and `accountChoice`; `started`, `screen`, `ask`, `starting` and
  `warnings` are gone with the visible start that filled them.
- **Breaking for agents:** "Open as chat" hands a helper over to you for good.
  It becomes a chat of your own, a top-level row seated in a pane that keeps
  the wait guard until you turn it off: its agent can no longer send to it,
  wait on it, read it as its own, stop or delete it, and is owed nothing more
  by it. The agent hears so once, in a notice that outlives a restart. Text
  still queued for the helper is not delivered, and whoever sent it is told
  where it is. Luna asks before it does this, and while it opens the agent can
  neither stop nor delete it. An opening Luna cannot finish (the window closed
  midway and stays closed) gives the helper back to its agent after 15
  minutes, and the agent is told.
- Deleting a chat lists the helpers its agent runs with what each is doing and
  what its worktree holds. Ticking the box to take them along never stops one
  still at work, or drops a worktree with uncommitted work, by itself: each
  takes a box of its own, and Luna checks both again as it deletes. A helper's
  own Delete waits while it works and keeps such a worktree.
- Chats an earlier Luna ran as visible helpers are your own chats: their rows
  are no longer nested under the chat that spawned them, no agent can stop,
  delete or answer for them, and the guard notice names them too, as they now
  start without it.

### Removed

- **Breaking for agents:** `luna_session_spawn`'s `visible`; a call passing it is
  refused as any unknown argument is. With it go visible helpers, the chats an
  agent started in the window, and what kept them: the window's part in a
  spawn, carrying them on after a core restart, their nesting and reparenting,
  and the rule that one you typed into was never auto-deleted.
- **Breaking for agents:** `luna_session_answer`'s `keys` (raw keystrokes for a
  helper's screen); a helper has none, and a dialog in your own chat is yours.

### Security

- A Codex helper spawned without `connectors` is not started when its
  account's `config.toml` has an MCP server whose name Codex cannot turn off
  for one run (a dotted name such as `team.slack`): such a server stayed on
  while "What Luna applied" said the helper had Luna's server alone. The
  error names the server; rename it, or spawn with `connectors: true`. The
  servers a Codex helper keeps all the same, those of the project's
  `.codex/config.toml` and the plugins on in the account's and project's
  config as Codex merges them, are listed in
  the spawn's result (`mcpLeftOn`) and in "What Luna applied".
- Luna starts no CLI but its own managed copy. Before its first download had
  finished, or with that copy damaged, a session ran whatever `claude` or
  `codex` the system found on PATH, past the checks a managed version passes
  (its signature or checksums, the probe, the known-good list and its
  minimum). Now such a session is refused, saying whether the CLI is not
  installed yet or its copy is damaged; Settings → CLIs installs it again.

### Fixed

- A session starting while the update pass removed an old CLI version could,
  once that version was installed again under the same folder name, run from
  it under a lock no later pass saw, and on macOS and Linux a later pass could
  remove the folder it ran from. The lock files under `in-use/` now stay.
- A release that changed only the CLI policy (`cli-known-good.json`, its
  minimum safe versions) kept the core's fingerprint, so its window attached
  to the old core still running, which went on allowing the old minimum. The
  policy is now part of the fingerprint, and a test holds every file compiled
  into the core to it.
- A Codex helper spawned with `approval: "auto-review"` failed every turn
  after its first: `codex exec resume` refuses `--approve-for-me`, so its
  later turns pass the three settings that flag stands for instead.

## [0.10.2] - 2026-11-08

A security release for the agent tools and the app window: an agent reaches
only its own helpers unless it asks for every session, helpers start without
their account's connectors, the window's page can call only what it uses, and
no CLI runs with administrator rights. It also makes Luna's tools cheaper for
agents to use and fixes several ways a helper's report or a transcript was
misread.

### Security

- An agent can interrupt only its own helpers and theirs: `luna_send` with
  `interrupt: true` reached any session, so one agent could stop another
  chat's helper mid-turn, or a person's chat, and dismiss the question it was
  waiting on.
- Reading, waiting on, sending text to and answering a session that is not
  the agent's own takes `scope: "all"` in the call, and text so sent, an
  answer typed in as a message too, arrives opened `[From session <id> via
  Luna]` rather than as the user's own words.
- `luna_list` and `luna_sessions` list any session's state but give another
  session's question, permission request or task, and others' past spawns
  with their prompts and replies, only with `scope: "all"`.
- Helpers start with Luna's MCP server alone: no MCP servers or connectors of
  their account (claude.ai's Gmail, Slack and other tools that send and write
  in the person's name; Codex's apps and its account's `config.toml`
  servers), unless spawned with `connectors: true`, and Claude Code helpers
  with auto-memory off. A Codex helper keeps the servers of the project's
  `.codex/` and of plugins, which Codex gives no way to turn off for a run.
- Every `luna_*` tool refuses an argument it does not take, or of the wrong
  type, naming those it takes, instead of running on a default: `read_only`
  for `readOnly` spawned a helper that could write.
- The window's page reaches only what it calls, so a script injected into it
  would get no more: each app command is granted to the main window by name
  and refused to any other window or a remote page, plugins are cut to the
  calls the page makes (no menus, trays, new webviews or paths), the bridge to
  the core passes on only the 35 commands the page sends, each on its own lane
  (never the core's `shutdown`), and account and folder paths are checked
  where they come in: an account path must be an account folder Luna lists,
  reached through no link or junction and spelled as on disk, a folder a
  plain absolute path.
- Turning on Settings → Helpers → "Let helpers run with more privilege than
  the chat that spawns them" asks again in a system dialog, which the page's
  own calls cannot answer, and a yes counts only for the state it was asked
  about.
- No CLI runs with administrator rights. Luna started as administrator starts
  its core, and so every session and helper, with the desktop's ordinary
  rights and the user's own environment, not the elevated one's; where there
  are none (no Explorer, another account's credentials, User Account Control
  off) it starts no session and says to restart it normally. The core refuses
  sessions and helpers whenever it runs elevated, and a core an older Luna
  left running elevated is replaced or, with sessions, restarted on the
  banner's button; one whose rights cannot be read counts as elevated. An
  elevated core lets an ordinary window in only to stop it, past the check
  that otherwise turns away a client of lower integrity; a sandboxed one is
  still refused. Root is refused the same way on Linux and macOS, and the
  live tests refuse to run from an elevated terminal.
- The transcript readers, which take what a prompt-injected agent can write,
  are fuzzed: each provider's are pure functions of a file's bytes, held to
  golden readings of the fixtures, with a cargo-fuzz target each
  (`scripts/fuzz.ps1`) that also checks every text read comes out of the
  input, and that a line's length or depth costs no more than its bytes. A
  scheduled workflow runs them weekly.

### Changed

- `luna_list` names each account with its defaults and usage but no longer its
  models, Codex's catalog with every model's levels being most of what a
  listing cost an agent that lists often; `models: true` brings them back.
- A notice says which lines of its answer file are the report (`lines 1-N of
  M`), and `luna_read` with `report: true` gives the report alone, so an agent
  that wants only the report need not read everything else the helper said.
- `luna_guide` takes a `topic`: a word of a section's title gives that section,
  `all` the whole guide, and no topic its opening with the sections to ask
  for. The instruction sessions get says to read it whole before the first
  spawn; a lookup after that costs a section, not the whole manual.
- A notice ready for an agent that another of its helpers is still working for
  waits up to 20 seconds for that one's answer, so helpers finishing within
  seconds of each other wake the agent once, not once each.

### Fixed

- A Codex prompt that opens with a tag of its own, such as `<task>…</task>`,
  is a prompt again: `luna_read` and answers left out every user message
  starting with `<`, and with it the start of the turn that answered it. Only
  the blocks Codex itself puts there (its environment, skills, shell commands,
  interruptions and the like) are left out.
- `luna_answer` refuses answers to a question with no dialog that are one too
  few or too many, rather than send them as if they answered it.
- A command call whose timeout is past any clock (a Claude Code `Bash`,
  `PowerShell` or `Monitor` call, a Codex call's bound) made the time it is due
  wrap round to one long before the call, so a caller waiting on a quiet turn
  heard of it as hung without the call's own deadline holding the notice back;
  it is now due never, as an open call with a long timeout is. Codex token
  counts past 2^64 no longer overflow the total the answering model is found
  by. Both found by fuzzing.
- A Claude Code session's answer to a prompt the CLI put in itself (a
  background task's end) opens a turn of its own for a caller reading the
  conversation on from a cursor too, not only for one reading from the top,
  so the report it leads with is the newest when that prompt and its answer
  land in different reads.
- A transcript line that is not UTF-8 no longer ends the search for a chat's
  opening prompt (the name it goes by until the CLI titles it), in Claude Code
  and Codex alike: it is read as the conversation reads it, a stray byte as
  U+FFFD.
- A helper's notice led with the wrong report when its CLI started a short turn
  of its own after the real one (a background job's end it took up): the short
  line came first and the long report sank among the rest. Such a turn now
  leaves the report to the long message before it, and comes next as the last
  word.
- Helpers followed rules their account's instructions set for the person's own
  chat — one wrote its progress notes in the language set for "the operator".
  The note a helper gets now names the words such instructions use (the
  operator, the user, the person at this machine) and tells it to answer its
  caller in its task's language and form; a Claude Code helper gets the note
  after its first prompt too, not only in its system prompt.

## [0.10.1] - 2026-11-08

A security and reliability release; it also carries the changes of 0.10.0,
which was never published. Claude Code downloads are checked against
Anthropic's signed release, sessions are kept away from the key to Luna's
core, an interrupted CLI install is no longer mistaken for a finished one,
shutting the PC down or restarting it when done works again, and the
updater's signing key is kept out of the release build.

### Security

- Dependencies with published vulnerabilities are updated: rustls 0.23.46 and
  rustls-webpki 0.103.16 (TLS handshake fixes), webpki-roots 1.0.11 (distrusted
  emSign roots removed), zip 9 under the updater (tauri-plugin-updater
  2.14.1) and tokio 1.53.3 (an unsound `AsyncFd` constructor); among the build
  tools, Vite 7.3.7 and source-map-js 1.2.2.
- Every pull request, every change to master and a weekly run check the
  dependencies for advisories, licenses and sources (cargo-deny, `pnpm audit`),
  the history for committed secrets (gitleaks), and the code and workflows with
  CodeQL. `scripts/supply-chain.ps1` runs the same checks locally.
- The updater's signing key no longer reaches the release build. `tauri build`
  runs every dependency's build scripts, proc-macros and frontend tooling, and
  any of them could have read the key it was handed; the installer is now
  built unsigned and signed afterwards in a job of its own, which runs only the
  Tauri CLI pinned by `pnpm-lock.yaml`, without network, and checks the
  signature against the updater's public key before publishing it. The release
  still takes one approval, now given to the signing job. `release.ps1 -Local`
  signs the same way, builds an export of the commit rather than the checkout
  it signs from, and no longer runs the built exe to ask its core fingerprint.
  A key rotation's bridge release is checked against the old public key, given
  as `UPDATER_TRUSTED_PUBKEY`.
- Claude Code's release manifest is verified against its detached OpenPGP
  signature and Anthropic's release key, pinned in Luna, before the exe's
  checksum from it is trusted: whoever serves the download bucket can no
  longer hand Luna an exe of their own with a matching manifest. Codex is
  still checked only against the checksums of its own release.
- The signed manifest must name the version it was fetched for, and no Claude
  Code version below the highest signed one Luna has accepted (or below
  2.1.319 on a fresh install) is installed, so an old signed release cannot be
  replayed under the unsigned `latest` pointer. A signature is held to its
  signed creation and expiration times, and the release key to its expiry
  where the signature gives one.
- Sessions are denied the folder that holds the key to Luna's core, wherever
  their CLI can enforce it: Claude Code's file tools everywhere, and Codex's
  `read-only` and `read-only-net` sandboxes on Linux and macOS. A Claude Code
  session whose deny cannot be written does not start, rather than run without
  it.
- On Windows, where a Codex sandbox can still read that file, the core instead
  refuses the connection: it checks which process is at the other end of each
  loopback connection and turns away one running in a CLI sandbox (a restricted
  or contained token, or a lower integrity level) before it can present the
  key. A normal window is unaffected. Codex's `workspace-write` on Linux and
  macOS remains able to read the file; the threat model (F3) says why.

### Added

- The installer puts `THIRD-PARTY-NOTICES.txt` beside Luna, and each release
  publishes it too: the license texts of every crate and npm package Luna is
  built from, and where their source is; the Rust standard library's own
  inventory; and what the build tools and the installer add: Vite's helpers,
  NSIS and its Tauri plug-in, the WebView2 loader and the Visual C++ runtime.

### Changed

- `luna_power` disarms with the action `cancel`; `off`, its old name, still
  works.
- Release notes are made from this file: a release's notes are its version's
  section, the sections of every version since the last published release, a
  link to the full changes, and the commands and checksums to verify the
  download. The tag's message no longer carries them, and the update chip
  shows the section's opening paragraph.
- Commit messages follow one written-down form (CONTRIBUTING.md, "Commits"):
  a sentence of at most 72 characters saying what the change does, no type
  prefix, a blank line, then why. The commit-msg hook, the gate and CI refuse
  the rest; past commits stay as they are. A refusal says to commit again from
  the message, not to amend, and `amend!` commits are let through to be
  squashed, as `fixup!` ones are.
- Dependabot opens its grouped update PRs monthly instead of weekly, and leaves a
  new Node or Rust major to a hand-made migration.
- Tauri 2.12.5 and its plugins' latest releases; base64, dirs, getrandom and
  toml_edit moved to versions the rest of the tree already carried, which drops
  dirs 6 and toml_edit 0.22 from the build; vt100 0.18 for the screen a helper's
  output is replayed onto.

### Fixed

- A CLI install cut short (Luna killed or the PC off while Codex's package was
  unpacked) could be taken for a finished one on the next check: the executable
  being there was enough, so Codex ran without its sandbox helpers or from a
  truncated file. Both CLIs are now fetched into a staging folder, checked file
  by file against what their release publishes (Claude Code: sha256 and size;
  Codex: the package's sha256, then each file's size), given a completion
  record, and moved into place with one rename under a name no folder has, so a
  version a session is running is never touched. Only a version with its record
  counts as installed; ones installed before this are fetched again once. The
  files, the record and (on Unix) the folders are flushed to disk before the
  version is named current, and once Luna has installed this way a version
  without its record is never run. Sweeping old versions deletes nothing
  through a link or junction below them. Codex's package is unpacked with caps
  on its entries, its bytes as the tar reader writes them, each metadata record
  and the decompressed stream, and a link entry or PAX size override in it is
  refused.
- Shut down and restart when done turn the PC off again. Luna asks Windows
  itself, with the shutdown privilege turned on, instead of running
  `shutdown.exe`, which had been failing without a word; a refusal is logged
  with its Windows error.
- Windows is asked before any session is closed, so a refusal leaves every chat
  running, and a shutdown Windows records as canceled after the chats were
  closed brings them back where they were instead of leaving dead panes. One
  whose fate Windows does not tell leaves the chats closed and says how to bring
  them back, rather than reopening them under a shutdown still on its way.
- Windows' notice during the grace says that open programs are closed by force
  and unsaved work in them is lost, and so does the user guide.
- Shutdown winds Luna down the way restart does, so a chat parked mid-turn is
  not saved as finished.
- A restart that Windows refuses, or that is canceled, no longer leaves Luna set
  to start at the next sign-in.
- The release workflow failed at attesting the npm SBOM (`Unsupported SBOM
  format`): it was written without a serial number, which the attest action
  requires of a CycloneDX file. Both SBOMs now carry one and are checked for it
  as soon as they are made, and the attestations use `actions/attest` in place
  of the deprecated `actions/attest-sbom`.
- The release and test builds failed: `tauri build` refuses a Tauri crate and its
  npm package on different minor versions, and the notification plugin's crate
  had moved to 2.8 while `@tauri-apps/plugin-notification` stayed at 2.7. The
  package is on 2.8 now, and the gate checks every such pair in the lockfiles
  (`pnpm check:tauri`), so a bump to one side alone fails there.

## [0.10.0] - 2026-11-08

A security and engineering release. Agent tools now follow least privilege,
Luna's files are private from the moment they are created, and the build, tests
and releases run in CI. Everyday behavior is otherwise unchanged, apart from the
fixes below.

### Security

- A helper session can never hold more privilege than the session that started
  it, and only a session's own helpers accept its approvals and raw keystrokes.
- Text that a CLI would run as a command (a line starting with `/` or `!`)
  reaches a helper, visible or in the background, only when a full-access
  session sends it to its own helper.
- The app window runs under a strict Content Security Policy instead of none.
- Luna's data folder is made private when Luna is installed and checked again at
  every start, and files holding secrets are private from the moment they are
  created.
- A file in the data folder that someone else planted or replaced with a link
  is moved aside instead of being written to.
- On Windows, the install folder and the folders holding secrets get protected
  permissions of their own, and the installer resets only the permissions it
  owns.
- Secrets come from the operating system's secure random generator and are
  compared in constant time, and each chat's hook URLs carry a secret of their
  own.
- Claude Code receives its token for Luna's tools through the environment
  instead of a config file.
- Luna's local listeners cap connections before authentication, parse requests
  strictly and enforce time limits.
- A worktree path containing a line break can no longer forge a worktree
  record, and a Codex worktree is removed only from a Codex account's worktrees
  folder.

### Added

- A threat model and a vulnerability reporting policy (`SECURITY.md`).
- Documentation in `docs/`: a user guide by topic, architecture pages, decision
  records, notes on how each CLI behaves, and a development guide.
- A contributing guide, issue and pull request templates, and this changelog.

### Changed

- Luna is dual-licensed under MIT OR Apache-2.0.
- Releases are built, signed and attested by GitHub Actions from a version tag,
  behind a maintainer's approval, with SBOMs and checksums published beside the
  installer; `docs/releasing.md` explains how to verify a download.
- CI runs on every push on Linux and Windows: formatting, lints, type checks,
  the frontend's tests and build, and the Rust unit tests on both systems.
- Toolchains and build images are pinned to exact versions, and every build
  step's result is checked.
- The Rust code and the frontend are split into smaller modules along their
  natural seams, with no change in behavior.
- Test coverage grows: frontend tests, golden tests of how both CLIs are
  started, and a live suite against the real CLIs on throwaway accounts.
- The repository is written in US English, which a check enforces, and commit
  messages carry no AI attribution, which a hook and CI enforce.

### Fixed

- Worktrees in a folder written with 8.3 short names, such as a temp or profile
  folder under a long user name, are recognized, so helpers return to their
  worktree and Codex chats keep their history.
- Running Luna as the built-in Windows Administrator no longer finds the data
  folder open to others on every start.
- An elevated Luna no longer moves aside the logs and lock files it created
  itself.
- Enter in the account picker acts on the highlighted account, even after the
  list is reordered or that account is removed.
- A line break typed into an answer or note no longer submits it early and sends
  the rest as a separate prompt.
- Text sent to a background helper after its turn was stopped now starts the
  next turn instead of waiting indefinitely.
- A background helper whose queued messages were all refused no longer starts
  an empty turn, and the sender is told that its text was refused.

### Removed

- `ARCHITECTURE.md`, replaced by the architecture pages in `docs/`.
- The Russian README; the repository's text is in English only.

## [0.9.0] - 2026-11-04

- A folder's skills reach the sessions Luna starts in it, worktrees included.
- A turn that ends on a question to the user shows as waiting.
- 0.9.1–0.9.10 (to 2026-11-06): fixes and refinements.

## [0.8.0] - 2026-11-01

- Helpers survive a core restart, notice loops are broken, read-only Codex with
  network (`read-only-net`), helpers watched without reading them.
- 0.8.2–0.8.3: what a turn leaves running is named and no longer keeps the PC up
  for good; a Linux check.

## [0.7.0] - 2026-10-29

- Skills and instructions of your own, laid out into accounts and folders.
- 0.7.3: background helpers outlive the core; links open in the browser.

## [0.6.0] - 2026-10-15

- The Windows XP look, toned for reading all day; the sidebar slides out from the
  window's edge; Alt+digit peeks a pane.
- 0.6.11: sessions run in a separate core process.
- 0.6.23: background helpers; their questions reach the agent; Codex's sandbox
  works.

## [0.5.0] - 2026-10-15

- The shell redesigned: a task-pane sidebar, a full-width status bar, one icon set.

## [0.4.0] - 2026-09-24

- Agents: a session can spawn, drive and delete other sessions over MCP.
- Keep the PC awake while sessions work, and power off once they are done.

## [0.3.0] - 2026-09-17

- Codex as a second provider.

## [0.2.0] - 2026-08-14

- The installer is released with each version.
- 0.2.16: Luna ships, verifies and updates its own Claude Code binary.

## [0.1.0] - 2026-08-14

- First release: Claude Code sessions in panes, accounts with isolated configs,
  usage limits, worktrees, the updater.

[Unreleased]: https://github.com/nrubinmosin/luna/compare/v0.32.0...HEAD
[0.32.0]: https://github.com/nrubinmosin/luna/compare/v0.31.0...v0.32.0
[0.31.0]: https://github.com/nrubinmosin/luna/compare/v0.30.3...v0.31.0
[0.30.3]: https://github.com/nrubinmosin/luna/compare/v0.30.2...v0.30.3
[0.30.2]: https://github.com/nrubinmosin/luna/compare/v0.30.1...v0.30.2
[0.30.1]: https://github.com/nrubinmosin/luna/compare/v0.30.0...v0.30.1
[0.30.0]: https://github.com/nrubinmosin/luna/compare/v0.29.0...v0.30.0
[0.29.0]: https://github.com/nrubinmosin/luna/compare/v0.28.1...v0.29.0
[0.28.1]: https://github.com/nrubinmosin/luna/compare/v0.28.0...v0.28.1
[0.28.0]: https://github.com/nrubinmosin/luna/compare/v0.27.1...v0.28.0
[0.27.1]: https://github.com/nrubinmosin/luna/compare/v0.27.0...v0.27.1
[0.27.0]: https://github.com/nrubinmosin/luna/compare/v0.26.2...v0.27.0
[0.26.2]: https://github.com/nrubinmosin/luna/compare/v0.26.1...v0.26.2
[0.26.1]: https://github.com/nrubinmosin/luna/compare/v0.26.0...v0.26.1
[0.26.0]: https://github.com/nrubinmosin/luna/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/nrubinmosin/luna/compare/v0.24.1...v0.25.0
[0.24.1]: https://github.com/nrubinmosin/luna/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/nrubinmosin/luna/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/nrubinmosin/luna/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/nrubinmosin/luna/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/nrubinmosin/luna/compare/v0.20.2...v0.21.0
[0.20.2]: https://github.com/nrubinmosin/luna/compare/v0.20.1...v0.20.2
[0.20.1]: https://github.com/nrubinmosin/luna/compare/v0.20.0...v0.20.1
[0.20.0]: https://github.com/nrubinmosin/luna/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/nrubinmosin/luna/compare/v0.18.5...v0.19.0
[0.18.5]: https://github.com/nrubinmosin/luna/compare/v0.18.4...v0.18.5
[0.18.4]: https://github.com/nrubinmosin/luna/compare/v0.18.2...v0.18.4
[0.18.2]: https://github.com/nrubinmosin/luna/compare/v0.18.1...v0.18.2
[0.18.1]: https://github.com/nrubinmosin/luna/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/nrubinmosin/luna/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/nrubinmosin/luna/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/nrubinmosin/luna/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/nrubinmosin/luna/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/nrubinmosin/luna/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/nrubinmosin/luna/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/nrubinmosin/luna/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/nrubinmosin/luna/compare/v0.10.2...v0.11.0
[0.10.2]: https://github.com/nrubinmosin/luna/compare/v0.10.1...v0.10.2
[0.10.1]: https://github.com/nrubinmosin/luna/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/nrubinmosin/luna/compare/v0.9.10...v0.10.0
[0.9.0]: https://github.com/nrubinmosin/luna/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/nrubinmosin/luna/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/nrubinmosin/luna/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/nrubinmosin/luna/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/nrubinmosin/luna/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/nrubinmosin/luna/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/nrubinmosin/luna/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/nrubinmosin/luna/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/nrubinmosin/luna/releases/tag/v0.1.0
