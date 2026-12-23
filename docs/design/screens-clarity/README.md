# New chat, Accounts, Settings and Environments

How four screens look so that a person understands them without being taught
([#254](https://github.com/nrubinmosin/luna/issues/254)), as clickable static
HTML: open `screens.html` in a browser. The operator accepted the design on
2026-12-24, with these choices:

- **New chat** keeps model, effort and permissions in view, not folded away.
- The folders Claude Code trusts are on the account's page, not in Settings.
- **Environments** is a panel of its own in **Menu**, not a part of Settings.

It carries over the way of [the approved Library](../library-clarity/README.md):
a page says in a sentence what is so, the controls under it change that, a
problem is one line with what to press, and one word stands for one thing. The
controls are those of [ui-polish](../ui-polish/README.md), links are drawn as the
Library's README says, and `screens.css` is layout only.

The bar above the window picks a scene, a window size and the theme. It is not
part of the design, nor are links that end in "(mockup)". `data.js` holds
made-up data and the meaning of each CLI value; `new-chat.js`, `accounts.js`,
`environments.js` and `settings.js` hold the words and the rules.

## What a person comes for, and what stops them today

| Screen | They come to | How often | What stops them |
| --- | --- | --- | --- |
| New chat | Start a chat in a folder, on an account. The rest is mostly right as set | Many times a day | Up to nine blocks scroll in a 520 px dialog. Headings are config keys (`approval_policy`). **Isolation** holds two unrelated boxes. The line on top explains how Luna passes settings, not what will happen. An account's used-up limit shows only after the chat has started |
| Accounts | See which account has room and when a limit starts over | Many times a day | One long scroll of cards with six or seven equal buttons each, a red **Delete...** among them. One place at a time, behind **Target** |
| Accounts | Sign in, add, edit settings, rename, delete | Now and then | The same buttons. Settings shared by all accounts sit in the middle of the cards |
| Settings | Change one thing | Rarely | Four sections in one scroll. The heaviest, environments, comes first, under **General** |
| Environments | Make one, start one, get one going again | When needed, or when it breaks | They are rows in Settings, with **Attach**, **Refresh**, **Update** and **Recover** side by side |
| Settings | Get a CLI version back | When it breaks | CLI versions are those of This PC only |

"How often" is an estimate from what the screens are for; nothing measures it.

## The design

- **New chat.** The sentence says what **Start chat** will do and follows every
  choice. Folders and accounts are two lists side by side, each account with its
  fullest limit. What it runs on is one row per setting: a plain heading, the
  CLI's own word with its meaning, and where the value comes from. All of it fits
  at 1000 × 620 without scrolling; at 683 × 400 the rows under the lists scroll.
- **Accounts.** A list of every account in every place, each with its fullest
  limit. The page of one says whether it has room; then its limits, who may use
  it, its settings, hooks and trusted folders. **Rename…** and **Delete…** are
  under **More**.
- **Settings.** A list whose second lines already say how things stand. One part
  is open at a time.
- **Environments.** A list whose second lines say how each one is, with **!** where
  something is to be done. The page of one says its state in a sentence, with one
  main button, the one that state calls for; then what it holds and what of This PC
  it may use.

[ADR-0048](../../adr/0048-chats-run-on-the-clis-own-settings.md) holds: only what was
picked is passed, and it is marked "Just for this chat" with a way back. A value
Luna cannot know reads "not known", and the sentence says so too.

## Environments

| State | The page says | Main button |
| --- | --- | --- |
| None yet | What an environment is, and asks for a name | Create |
| Being made | Three steps: download its image, make it, start it | Cancel the download, in the first step only |
| Making it broke off | It is only half made, and why | Try again, under the same name |
| Running | That it runs; without an account, that it needs one | None, or Add account… |
| Stopped | Nothing in it runs; what it holds is kept | Start |
| Starting, being updated | That, and how long or what stays | None |
| Did not start | Why | Try again |
| An update is ready | That, and what stays | Update… |
| Another version of Luna in it | This window cannot use it until it is updated | Update… |
| The update did not work | It runs as before, and why | Update… |
| An update broke off | Its accounts and projects are safe | Finish the update |
| No contact | It runs, and Luna keeps trying | Connect again |
| Removal broke off | What is left in Docker, and why | Finish removing… |
| Docker is not running | One line over the whole panel | Check now, in that line |
| Updates could not be looked for; the list cannot be read | One line over the whole panel, and why | Check again, in that line |

The making has steps and no percentage, because Luna knows only the step.
**Open terminal** and **Stop…** stand beside the main button wherever it runs;
**Remove…** and **Forget…** are under **More**.

**The way there.** Menu reads Accounts, Library, Environments, Settings. The line is
there only where Luna offers environments (today Windows x64, in a build that
carries an image). Every other screen goes by one rule: a stopped environment has
**Start** right there, and one in any trouble has **Open**, which leads to its page.

| From | Stopped | In trouble |
| --- | --- | --- |
| New chat, **Where** | **Start ci-box** in place of the lists | The state in one line, with **Open dev-box** |
| Accounts, the heading of a place | **Start** | **Open**. An account's page also names its environment, as a link |
| Library, wherever it lists by place | **Start** | **Open**. Drawn here as a stand-in; its design gains only this link |
| Settings, **Trusted folders** and **Updates** | **Start** | **Open** |
| Sidebar, the group's heading | **Start**, as today | Its messages say "in Environments" where they say "in Settings" today |

**What Settings still says about environments:** the folders Codex trusts in each and
the CLI versions of each, because these are the same settings as This PC's and are
compared across places. A line in **Updates** leads to the panel for the updates of
the environments themselves. Nothing else.

## Words

| Today | Here |
| --- | --- |
| Target | Where; a place: This PC or an environment |
| Isolation | Git worktree; Luna tools |
| Create | Start chat |
| `permissions.defaultMode` | Permissions |
| `sandbox_mode`, `approval_policy`, `approvals_reviewer` | Sandbox, Asking, Who answers. The key stays in the line on the right |
| Agents may spawn sessions on this account | Helpers and leads may use it |
| Agent blocks without a local account | Names without an account |
| Parent account, Sync now | Shared settings, Copy now |
| Paste from... | Copy from another account |
| Move rules, Keep old name | Give them to the new name, Leave them with the old one |
| Blocked | Refused by Anthropic |
| Delegates' auto-compaction | Shorten long conversations |
| Attach | Connect again |
| Update, Refresh | Update. Both replace the container and keep its volumes |
| Recover, Resume removal | Finish the update, Finish removing |
| Image update available, Luna core refresh available | An update is ready |
| Host-read folders | Folders of This PC it may read |
| Approved network joins, Revoke | Docker networks it may join, Take back |
| Luna core | What runs your sessions |
| Roll back to X, Turned away | Back to X, X is skipped |

## Where each control went

### New chat

| Today | Here |
| --- | --- |
| Note on top | Gone: the sentence and the source of each value say it |
| Target; Start on a stopped one | **Where**. Choosing a stopped one shows **Start**; it no longer starts on the first click |
| Folder list, ×, Browse..., the browser of an environment | **Folder**, the same. The browser is a dialog; a folder opens with a click and **Use** takes the open one |
| Trust box, for the account or for the chat | Under the folder list. Already trusted: a line says so |
| Worktree that needs trust | A line with **Trust it** and **No worktree** |
| Account dropdown | **Account**, a list with limits, and **Add account…** |
| Git worktree, Luna tools; back to, keep for this folder | Two rows; **Back**, **Keep for shop** |
| Model, More…; Effort | The same; older models under a heading in the menu |
| Permission mode, approvals, reviewer, sandbox as radio lists | Menus: the face shows the choice and its meaning, the menu all of them |
| `network.enabled`, with read-only only | A tick beside **Sandbox**, the same condition |
| Origin line under each value | At the right of its row; in a small window, a tooltip |
| Errors and refusals | One line each, under the sentence |
| Enter, Ctrl+N, Ctrl+Shift+N | The same |

### Accounts

| Today | Here |
| --- | --- |
| Target | Gone: the list has every place, with **Start** on a stopped one |
| Add account with name and CLI | **Add account…**, which also asks where, and goes on to the sign-in |
| Sign in | On the page of an account that needs it. The sign-in window is the same |
| Limits, Refresh, Limit near, usage notes | **Limits**; the sentence and the list say what is near or used up |
| Rename..., Delete..., and their questions | **More** |
| Agents may spawn; Clear block | A switch on the page; the page of a name without an account |
| Edit settings: Check, Format, Save, Reload, Overwrite, Copy draft, kept draft, Save anyway | **Edit…**, all of it, with the same questions |
| Hooks dialog | The page lists the hooks. Editing is in the Library, one click away |
| Paste from..., and the offer after a sign-in | **Copy from another account**, in the same three steps; the offer is a line on the page |
| Parent account, Sync now, Copy on every start | The page **Shared settings**, shown from two accounts of one CLI up |
| Accounts folder: Change..., Default | **Accounts folder**, and in Settings, **This PC** |

### Settings

| Today | Here |
| --- | --- |
| Window scale, Play a sound, Editor, G-SYNC | **Window** |
| Git worktree, Luna tools, Copy on select | **New chats** |
| Helpers per chat, auto-compaction | **Helpers**, with the accounts they may not use |
| Trusted folders and their hooks, per place | **Trusted folders** |
| Luna: Check, Update...; core: Restart, Start | **Updates**. Luna's own **Check** is **Check all** |
| CLIs: Check, Roll back, installed, rolled back and turned away versions | **Updates**, one row per place |
| Process number of the core | The tooltip of its line |
| Environments | A panel of their own, below |
| Kept in Accounts, Power and Library: accounts folder, stay awake, library folder | Also in **This PC**: the same setting shown in two places |

What the PC does once all sessions are done stays in **Power** alone: it is armed
for one time, not a setting.

### Environments

| Today, in Settings | Here |
| --- | --- |
| Name and Create | The empty page; later **New environment…**. Off while one is being made, and without Docker |
| Cancel download | **Cancel the download** |
| This PC's row | Gone: it said only that This PC is connected |
| Start, Stop, Open in Terminal | **Start**, **Stop…**, **Open terminal** |
| Attach | **Connect again**, shown when there is no contact |
| Update, Refresh | **Update…** |
| Recover | **Finish the update** |
| Remove, Resume removal | **More**, **Remove…**; **Finish removing…** |
| Forget | **More**, only where Luna offers it today |
| Buttons that are off, with the reason in a tooltip | Not shown: a page has the buttons its state allows |
| Host-read folders, Approved network joins | Two cards on the page |
| Delivery of settings and the Library | A row under **What it holds** |
| Errors of one environment, and "finished" messages | A line on its page; a notice when the panel is closed |
| Errors of the list, the status check and the update check | A line over the panel, with **Check again** |

## What the code needs

From the core, and it does not exist yet: list the folders a Claude Code account
trusts, and take one back (`hasTrustDialogAccepted` in its `.claude.json`). Today
the core only asks about one folder and marks it. The CLI writes that file too,
so taking one back needs the care marking has now.

From the window only:

- Environments: a new panel over the state and the commands Settings uses today.
  In the core only texts change. Those that send a person to Settings for an
  environment (the banner over a pane, the question about a held Docker request,
  the core's messages, the user guide) name the panel instead.
- CLI versions, **Check** and **Back to** for an environment: its core has the
  commands, and Settings asks This PC's alone.
- Accounts of all places at once: it reads one place at a time.
- Limits in New chat: the status bar's model has them.
- Hooks on the page: the read the hooks dialog makes today.

## Rules to build by

- The sentence and the controls come from one state. What stands on the screen is
  what **Start chat** passes, or what the CLI will read by itself.
- A menu opens in a layer of the window, so a scrolling dialog does not cut it.
- With more than four places, **Where** is a menu.
- Under 800 px, list and page are two steps with **List** to go back, as in the
  Library.
- The "used" figure is the fullest of an account's limits, yellow from 70% and
  red from 90%, as today.

## Contrast

[ADR-0036](../../adr/0036-gruvbox-aqua-look.md) asks 7:1 of text and 4.5:1 of text on
a fill; dots, meters, a link's line and the edges of what is ticked, switched or
typed in need 3:1. Measured in all 88 scenes at 1000 × 620, each word against the
pixels under it, about 3,800 places per theme. The lowest found:

| | Needs | Dark before | Dark now | Light before | Light now |
| --- | --- | --- | --- | --- | --- |
| Text | 7 | 5.2 | 7.7 | 4.2 | 7.3 |
| Text on a button, badge, notice or chosen row | 4.5 | 4.0 | 4.6 | 4.0 | 4.6 |
| Dots, meters, the line under a link | 3 | 1.4 | 3.8 | 1.0 | 4.3 |
| Edges of boxes, switches, menus' faces and fields | 3 | 1.1 | 3.5 | 1.6 | 3.1 |
| The label of a button that is off | 3 | 3.1 | 4.1 | 1.4 | 4.2 |

Not measured: a row, a button or a link under the pointer (only a menu's lit line
is), and the focus ring.

What changed is at the end of `screens.css`. Most of it is what the window does
already ([ui-polish](../ui-polish/README.md#where-the-window-differs-and-why)):
secondary text instead of dim, a dot before words in the text color, deeper dots and
meters in the light theme, a plain gray button when it is off. Three things the
window's kit does not have yet, and they would show on every screen:

- a thin line round an empty box, a switch that is off, a field and a menu's face;
- the chosen row's blue starts deeper, as the menu's lit line does;
- a gray button is a little less light at its bottom edge in the dark theme, and so
  is the chosen part of a row of choices in both.

## Not drawn

- The Power panel, Luna's update questions, the system's folder picker and the
  Library's hook dialogs: they stay as they are.
- Rare states of an environment: another Docker engine, a replaced volume, a
  missing receipt, a name taken in Docker, a layout from an older Luna. Each is
  the environment's page with its own sentence and the button it has today.
- Lists while they load, and G-SYNC where it cannot be read.
- Tooltips and keyboard order: as today.
