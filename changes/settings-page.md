### Added

- Settings has a page **This PC**: whether it stays awake while sessions work,
  also in Power, and the folders of the accounts and the library, which can
  still be changed in Accounts and in Library.
- **Check all** under **Settings → Updates** looks for new versions of Luna and
  of each CLI in every place, and installs the CLIs' new versions as **Check**
  does.
- Settings names the accounts helpers may not use, and the folders that keep
  how a new chat starts.

### Changed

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

### Fixed

- While Luna's settings cannot be read, Settings says so and shows no values,
  where it showed the defaults or kept reading. A setting that could not be read
  can be tried again.
- A change of **Stay awake while sessions work** that could not be kept says why,
  in Settings and in Power.
- An empty box that takes no click can be seen in the dark theme.
