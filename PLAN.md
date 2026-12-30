# Plan of Rustlook

Tracks the milestones, the decisions and the open problems. Updated at each milestone. The state
of the features, compared to Outlook, is in [ROADMAP.md](ROADMAP.md).

## Status

| Milestone | Content | Status |
|---|---|---|
| **M0** | Repository, study of rusty-teams, workspace skeleton, CI | **Done** (2026-12-16): private repository created, CI green on Linux, Windows and macOS |
| **M1** | Bridge: web engine, sign-in, session detection, `rustlook-dev whoami` | macOS: **done**, `whoami` checked on the real session, which survives a restart of the engine (checked from a cold start). Linux and Windows: engines validated in CI (WebView2 and Chromium on Windows), and **real trials made by the user** on their machines (2026-12-17) |
| **M1.5** | Discovery and documentation of the endpoints of Outlook Web, anonymized fixtures | **Done**: reads and writes checked on the real mailbox (folders, list, message, attachment, search, directory, draft, sending, moving, marking) |
| **M2** | Sync of folders and messages to SQLite | **Done** (macOS checked here, Windows and Linux by the user): first and incremental sync tested on fixtures, and a real read-only trial (22 folders, 584 messages in the cache) |
| **M3** | GPUI reading interface, from the keyboard | **Done** (macOS checked here, Windows and Linux by the user): folders, reading, read/unread, flag, archive, delete, move, from the keyboard; each request proven on the real mailbox. How real mail looks is still to be validated by the user |
| **M4** | Local (FTS5) and server search | **Done** (macOS checked here, Windows and Linux by the user): local search with operators and highlighting, completed by the server and merged without duplicates, checked on the real mailbox |
| **M5** | Writing: new message, replies, forward, drafts, attachments | **Done** (macOS checked here, Windows and Linux by the user): attachments through `CreateAttachment` (one per file, when sending, no duplicate after a failure), proven on the real mailbox on 2026-12-17 (`write-check --drafts --attachments --send-to-self --moves`: added, no duplicate, message to oneself received with its file). Replies and forwards made from the original on the server (decision 37), proven on the real mailbox on 2026-12-18. Drafts and sending proven on the real mailbox (message to oneself) |
| M6 | Real time and notifications (bonus) | **In progress**: notifications, sound, unread count and "Do not disturb" done (decision 43), tested in the test window, to be tried by hand on the three OS. Real time is left: mail is checked for every 30 s or 5 min |
| M7 | Read-only calendar (bonus) | **Built, tried on the real mailbox**: Calendar tab (day, work week, week), every mailbox together, details of an event, next event in the status bar (decision 44). Still to be tried with two real accounts |
| M8 | AI agents (bonus) | **Built, tried on the real mailbox**: local MCP server (reading folder by folder; drafts, sending, moving, deleting, each with its permission, all off by default), one-click setup of five clients, reply written by Claude Code or Codex (`w`). The one-click setup is still to be tried in each of the five clients (decision 39) |
| M9 | Packaging and finishing (bonus) | **In progress**: automatic releases on each push to `release` that carries a new version of `Cargo.toml`: tag `v<version>` created, then release published (`.github/workflows/release.yml`): `.dmg`/`.zip` of `Rustlook.app` (macOS arm64), `.exe` (Windows x64), AppImage, `.deb`, `.tar.gz` (Linux x64, Ubuntu 22.04), `rustlook-dev` for each OS, SHA-256 checksums, generated notes. Each push to `develop`, unless it only touches the documentation or the CI, publishes the same files as a pre-release `nightly-<date>-<time>` (UTC). **From v0.1.0 (2026-12-17) to v0.6.2 (2026-12-30), eight versions published**, 9 files each. macOS package started locally (ad hoc signature, icon, bundle); Windows and Linux files checked in form and content, not started on these OS yet. Updates from the app, stable and nightly channels. Apple signature ready in the CI, waiting for the certificate (`packaging/macos/SIGNING.md`). Left: Microsoft signature, `.msi` |

**Trials on the real mailbox (macOS, 2026-12-16).** Reads: `read-check` passes (owner, 22 folders,
list, body, embedded picture, server search, directory, sync). Writes: the user ran `write-check`
themselves with `--drafts`, then `--drafts --marks --moves`, then `--drafts --marks --moves
--send-to-self`; the four kinds passed, each effect read back in the mailbox. Only drafts created
by the tool and addressed to the user were touched; they are in Deleted Items. The first sending
trial showed that a sent draft stays a few seconds in Drafts (the tool and the engine have
accounted for it since).

**Linux trial prepared**: `scripts/linux-trial/run.sh` sets up a Linux desktop in Docker
(Chromium, a virtual screen seen in the browser through noVNC, on this machine only) to run
`read-check`, `write-check` and the app on a real session from a Mac. The image builds; the rest
has not run yet (the user put the Linux trial off).

**Windows and Linux (2026-12-17).** The user tried Rustlook for real on Windows and on Linux, on
their own machines, and reported success. The details of these trials (output of `read-check` and
`write-check`, engine used on Windows, Linux distribution) were not passed on; add them here when
they are. The CI compiles, tests and checks the engines on the three OS at each commit.

**Goal reached**: M0 to M5 work on Windows, Linux and macOS.

## What exists

- Cargo workspace of six crates: `rustlook-bridge`, `rustlook-store`, `rustlook-core`,
  `rustlook-ui` (binary `rustlook`), `rustlook-mcp`, `rustlook-dev`.
  Dependencies point one way: `ui -> mcp -> core -> (bridge, store)`.
- `rustlook-bridge`:
  - minimal CDP client (`cdp`) over a local WebSocket, or served by the engine itself;
  - Chromium engine (`engine::chromium`): finds Chrome, Edge, Chromium, Brave, isolated profile,
    `--remote-debugging-port=0` read from `DevToolsActivePort`, window visible for the sign-in then
    started again without a window (headless), clean stop, takes over a browser left by a run that
    crashed;
  - WebView2 engine (`engine::webview2`, Windows): native window on a thread of its own, CDP
    through the native API `CallDevToolsProtocolMethod`, no open port;
  - versioned injected script (`script/rustlook.js`): `__rustlook.call` does the `fetch` in the
    page and only returns `{status, a few headers, json}`;
  - call queue (`queue`): bounded concurrency, exponential backoff, respects `Retry-After` on 429
    and 503, a write is never replayed after a timeout;
  - `LiveBridge`: state of the session (signed out, signing in, signed in, expired), showing and
    hiding the window; `Bridge` trait and `MockBridge` for the tests;
  - refuses any URL outside Outlook Web and the Microsoft domains it uses;
  - redaction filter for secrets; the script of the page also erases any field whose name suggests
    a token before an answer leaves the page;
  - `engine::session_restore`: the session survives a restart of the engine (decision 16);
  - `owa`: `whoami`, folders (`FindFolder`), message list (`FindItem`), full message (`GetItem`),
    attachments, search, people, photos, card of a person (`personas`), invitations (`meetings`),
    calendar, settings of the mailbox (`settings`), writes (`write`: drafts, replies, sending,
    marks, moves, answers to invitations), EWS-JSON envelopes and errors; anonymized fixtures in
    `fixtures/owa/`.
- `rustlook-store`:
  - SQLite in WAL mode, migrations versioned by `user_version` (tested on an empty database, on
    each previous version and on a database that is too recent);
  - schema: `accounts`, `folders`, `messages`, `attachments`, `outbox`, `events`, `messages_fts`
    (FTS5, `unicode61 remove_diacritics 2`);
  - people of the mailbox (senders and recipients, those written to most first) to complete
    recipients offline; their photos (`photos`);
  - calendar (`events`, `event_details`, `event_ranges`), and the meeting of an invitation, kept
    with its message;
  - local search: words by prefix, regardless of accents and case, operators `from:`, `to:`,
    `subject:`, `has:attachment`, `is:unread`, `is:read`, `is:flagged`, `before:`, `after:`,
    matches highlighted;
  - local actions (read, flag, move, delete) that keep the counts of the folders up to date;
    old bodies are dropped.
- `rustlook-core`:
  - `html`: sanitizing (ammonia), then conversion to a tree of native elements (paragraphs,
    headings, lists, quotes, preformatted text, data tables, pictures); remote pictures are never
    loaded here, tracking pixels are removed; eight sample mails with the expected tree;
  - `source::MailSource`: what the sync expects of a mailbox; `source::Session`: opening the
    connection and signing in; `demo::DemoSource`: a mailbox in memory for the tests and the
    `--demo` mode;
  - `compose`: the message being written (`Draft`), reply, reply to all and forward with the
    original quoted, Markdown converted to HTML, reading of the recipient fields, checks before
    sending, attachments with a size limit;
  - `drafts`: draft saved on the server and mirrored in the cache, sending, discarding, reopening
    a draft as it was typed, completion of recipients (cache first, then directory);
  - `attachments`: downloaded on demand, file kept on disk, file name sanitized (it comes from the
    sender), list of the types the OS would run;
  - `html::highlight`: the words searched for, marked in a document;
  - server search (`search_server`): what the server finds joins the cache;
  - `owa_source::OwaSource`: the mailbox of Outlook Web through the bridge; it only writes what it
    is allowed to (decision 17); only mail folders are kept, the well-known ones first;
  - read-only engine (`MailEngine::read_only`): any action is refused before it touches the cache
    or the server;
  - `engine::MailEngine`: first sync, incremental sync, bodies on demand, preloading, dropping of
    old bodies;
  - `actions`: optimistic actions with an outbox, replayed in order, waiting while offline or with
    an expired session, undone locally if the server refuses;
  - `meetings`: the meeting of an invitation, and the answer given to it (decision 42);
  - `calendar`: events of a period and details of an event, read apart from the mail;
  - `update`: which version to offer, check and installation of the file (decision 35);
  - `config`: `config.toml` (theme, language, browser, allowed writes, sync, notifications,
    calendar, pictures, updates, MCP, keys);
  - folders of the app on each OS, logging with redaction.
- `rustlook-ui` (binary `rustlook`):
  - `mailboxes`: the mailboxes of the window, the one shown, adding and removing (decision 40);
  - `calendar`: the Calendar tab, which takes the place of the mail (decision 44);
  - `meeting`: the card of an invitation (decision 42); `person`: the card of a person;
  - `settings`: the Settings window, those of Rustlook and those of the mailbox (decision 36);
  - `notifications` and `chime`: new mail, sound, unread count (decision 43);
  - `shell`, `tray` and `instance`: what stays when the window is closed, the tray icon, the
    single instance (decision 38); `updates`: the updates (decision 35);
  - `agent`: the reply written by an agent, and the news of what agents changed;
  - three resizable panes (folders, virtualized list grouped by date, reading), status bar, light
    or dark theme, English and French;
  - everything from the keyboard: `j`/`k`, `Enter`, `g i`, `/`, palette `Ctrl+K`, keys that can be
    changed in `config.toml`;
  - list by message or by conversation (`Shift+G`): one line per conversation of the folder, `[`
    and `]` to go through its messages; actions then apply to the whole conversation in the folder;
  - local search with operators, words highlighted, completed by the server when the cache finds
    little or on `Enter`;
  - remote pictures load by themselves for colleagues only (can be changed, decision 34),
    otherwise on demand (`i`) or for a trusted sender (`Shift+I`), through a minimal HTTP client
    (`pictures`); `cid:` pictures of the message always shown; attachments opened by the OS (`p`),
    never run;
  - writing pane in place of the reading pane: `c`, `r`, `a`, `f`, `Tab` between the fields,
    `Ctrl+Enter` then a confirmation to send, `Esc` keeps the draft, files by picker or drag and
    drop;
  - `rustlook` opens the real mailbox (read and write, cache on disk, periodic check, sign-in
    screen, engine closed cleanly on exit); `rustlook --demo` opens an invented mailbox in memory;
  - tests that mount the real window and send real keys; `driver` feature to drive the app and
    take screenshots.
- `rustlook-mcp` (decisions 39 and 41):
  - MCP server on 127.0.0.1 (`server`, `auth`, `token`) and its ten tools (`tools`): mailboxes,
    list, message, conversation, search, attachment, draft, sending, moving, deleting;
  - `install`: one-click setup of Claude Code, Codex CLI, Copilot CLI, VS Code and Cursor;
  - `writer`: the reply written by Claude Code or Codex.
- `rustlook-dev`:
  - `paths`: folders used;
  - `engine-check`: checks the web engine of the machine on a local page, without an account;
  - `signin`: opens the sign-in window and waits for the session;
  - `discover`: logs the shape of the calls of Outlook Web (URLs, actions, header names, structure
    of the payloads), without any value or secret;
  - `eval`: evaluates an expression in the signed-in page and only prints the shape of the result,
    to explore Outlook Web without taking a value out of it;
  - `whoami`: the name and address of the owner of the mailbox;
  - `call`: replays read-only calls (closed list of actions) and only prints the shape of the
    answers;
  - `write-check`: tries the writes on a draft the tool creates itself, addressed to the owner of
    the mailbox, and reads the mailbox back after each step; each kind needs its option
    (`--drafts`, `--marks`, `--moves`, `--send-to-self`, `--attachments`, `--replies`,
    `--settings`, `--automatic-replies`, `--meetings`), which stands for the consent of the user.
    Run on 2026-12-16, 2026-12-17, 2026-12-18 (`--replies`) and 2026-12-26 (`--settings`);
  - `settings-check`: reads the settings of the mailbox and says which ones Rustlook understands,
    names and types only;
  - `render-page`: writes the page the web view would show for an HTML file;
  - `read-check`: reads the real mailbox as the app does (owner, folders, list of the inbox,
    calendar, bodies, sync in a throwaway cache) and says what worked, in numbers only, without
    changing anything; `--no-sign-in` gives up instead of opening the sign-in window.
- GitHub Actions CI: format, clippy, build, tests and `engine-check`. Linux, Windows and macOS
  matrix on each push and each PR, except for documentation alone (public repository: free
  runners). Release built and published when a new version of `Cargo.toml` reaches `release`. Path
  of a change: branch → PR to `develop` → PR from `develop` to `release`.

## Decisions

A summary of each decision. The details (context, options, consequences) are in local working
notes, which are not versioned.

1. **No token on the Rust side.** Every call goes through a `fetch` run in the Outlook Web page.
   rusty-teams borrows the tokens of the page to call from Rust: Rustlook does not.
2. **UI stack: `gpui-kit` 1.x**, a single dependency that brings GPUI 0.3 (official crate),
   `gpui-base` and `gpui-component` (virtualized list, resizable panes, input fields). It is also
   the stack of rusty-teams.
3. **Pinned toolchain: Rust 1.100.1** in `rust-toolchain.toml`, the same locally and in CI. The
   announced MSRV is 1.100, the only version tested.
4. **Redaction in two layers**: `rustlook_bridge::redact` for any text that leaves the bridge
   (errors, discovery log) and a `tracing` writer in `rustlook-core` that filters each log line.
5. **Storage: `rusqlite` with embedded SQLite**, WAL, one SQL migration per version of the schema.
6. **Folders**: local data folder of the OS, named `Rustlook` (cache, browser profile, logs);
   `RUSTLOOK_HOME` puts everything under one root for development.

7. **Our own CDP client** on `tokio-tungstenite` (about 250 lines), like rusty-teams, rather than
   `chromiumoxide`: all it takes is sending commands and receiving events, and the same channel
   serves WebView2, which has no WebSocket.
8. **Hidden browser = headless Chromium** (Linux, macOS; like rusty-teams). Visible only for the
   sign-in (`--app`), then started again with `--headless=new` and the user agent of a normal
   Chrome; started headless at once when a session is expected. Each restart keeps the session
   through the "crashed" mark (decision 16), checked by `engine-check` (window → headless → window
   → new headless start) and by `read-check` on the real mailbox (headless, everything passes).
   macOS files it under "BackgroundOnly": no window and no Dock icon. Off-screen does not work
   (macOS brings the window back on a screen). On Windows, the host window of WebView2 is simply
   hidden.
9. **Borrowing the session inside the page.** Outlook Web authenticates its calls with an
   `Authorization` header (MSAL token), without a "canary" cookie. The injected script watches the
   calls the page itself makes to `/owa/service.svc`, keeps eight session headers in a closure, and
   puts them on the calls of Rustlook marked `with_session`, only towards the origin of the page.
   Nothing is returned to Rust, logged or stored. A page counts as signed in as soon as it has made
   such a call. The engine starts on an empty page so that the script is in place before Outlook
   Web.
10. **The discovery log only holds shapes**: key names and types. Values never touch the disk,
    except a few protocol constants (`__type`, `Action`, `BaseShape`…).
11. **Mail rendering: a tree of native elements**, no WebView and no embedded HTML engine. The HTML
    is sanitized then reduced to a few elements that GPUI draws. Limits: none of the colors and
    fonts of the mail, columns laid out one after the other. Planned fallback: "Open in Outlook
    Web".
12. **Sync**: the N latest messages on the first sync, then page by page until a page with nothing
    new; only the inbox and the folders whose counts moved are read again. A real delta will be
    used if Outlook Web offers one.
13. **Optimistic actions through an outbox**: immediate effect in the cache, replayed in order,
    waiting without loss while offline or with an expired session, undone locally if refused. No
    sync while actions are waiting.
14. **A core independent of Outlook Web**: `rustlook-core` only knows the `MailSource` trait. A
    mailbox in memory (`DemoSource`) serves the tests and the demo mode.
15. **A single process per browser profile**, guaranteed by a file lock in the profile: a second
    Rustlook would take over the browser of the first one and close it on exit. The lock falls with
    its process, even after a crash.

16. **The session survives a restart by marking the last stop as "crashed"** (Chromium engine, on
    the three OS). Many organizations forbid "Stay signed in": the session then lives in session
    cookies, which Chromium writes to disk but only reads back after a crash or a session restore.
    Before each start, Rustlook writes `profile.exit_type = "Crashed"` in the `Preferences` of its
    own profile, and `--hide-crash-restore-bubble` hides the offer to restore. Rustlook neither
    reads nor writes any cookie. Ruled out: `--restore-last-session` (replaces the app window with
    a browser window) and the `restore_on_startup` preference (no effect in app mode).
17. **Writes opened kind by kind, and only once proven.** Five kinds: marks, moves, drafts,
    sending, attachments. The engine refuses an action whose kind is not allowed, before it touches
    the cache or the server. On Outlook Web, the app only grants the intersection of the settings
    (`[mailbox] writes`, everything by default, `[]` for read-only) and of the `PROVEN` list of the
    code. The five kinds have been there since the `write-check` trials of 2026-12-16 and
    2026-12-17. Only exception: the answers to invitations, allowed before their trial
    (decision 42).
18. **Windows: WebView2 by default, Chromium by choice.** WebView2 loses session cookies when it
    stops, whatever is done (crash mark, `--restore-last-session`, waiting 40 s before the stop:
    three trials in CI, same result). Making these cookies persistent from Rustlook would amount to
    handling cookies and going around a choice of the organization: ruled out. WebView2 stays the
    default engine (sign-in that persists when the organization allows it, silent sign-in through
    the Windows account otherwise, `AllowSingleSignOnUsingOSPrimaryAccount`). `[engine] kind =
    "chromium"` uses Edge or Chrome on Windows too, where decision 16 applies: checked in CI with
    Chrome.
19. **Writing in Markdown, converted to HTML when saving and sending.** GPUI edits plain text well,
    not rich text; Markdown keeps bold, lists and links on the keyboard, and gives a small and clean
    HTML. HTML typed in a message is sent as text. The Markdown of a draft is kept in the cache
    beside the draft, to reopen it as it was typed.
20. **Nothing leaves without a confirmation.** Sending goes through a single call of the engine
    (`send_draft`), which only the confirmation dialog triggers, unless the user gave agents the
    right to send (decision 39). A failed send leaves the draft and is never replayed by itself. An
    answer to an invitation is confirmed in its card (decision 42).
21. **The draft lives on the server**, in the Drafts folder, as in Outlook: saved 1.5 s after the
    last keystroke, with the calls queued so that two drafts are never created. `Esc` closes and
    keeps, discarding also deletes on the server.

22. **Remote pictures: an HTTP client of Rustlook's own, reduced to the minimum.** GPUI has none by
    default. `GET` over `http(s)` only, without cookie, credential or referrer, bounded size and
    duration, no address of the machine or of the local network. It only runs for the pictures that
    the setting of decision 34 allows, or that the user asks for. The only other network access
    outside the Outlook Web page is the search for updates (decision 35). Documented in
    `SECURITY.md`.
23. **An attachment is never run.** The types the OS would start (programs, scripts, installers,
    shortcuts) and files without an extension are only shown in their folder. The file name, given
    by the sender, is sanitized, and each attachment has a folder of its own.
24. **Server search merged by the cache.** The messages the server finds are added to the cache, in
    their folder; the local search runs again and gives a single merged result, with operators and
    highlighting. A server result never overwrites a message already in the cache (it may carry a
    local action that is waiting).

25. **Server search through the search service of Outlook Web** (`/searchservice/api/v2/query`),
    with the session of the page. `FindItem` with `QueryString` is accepted but returns nothing,
    and refuses several folders at once. The ids the search returns are those of the lists in
    another alphabet (`-` for `/`, `_` for `+`): Rustlook converts them back to recognize the
    messages already in the cache. Found by trying on the real mailbox.
26. **Attachments through `GetAttachment`** on the origin of the page (base64 content in the JSON),
    not through the download host of Outlook Web, which asks for a token.
27. **Recipients completed by the people suggestions of Outlook Web**
    (`/search/api/v1/suggestions`), after the people of the cache; only the name and the address
    are asked for. Checked on the real mailbox.

28. **Nothing is deleted for good.** Deleting moves to Deleted Items (`MoveItem`, or `DeleteItem`
    with `MoveToDeletedItems`); deleting a message that is already there does nothing on Outlook
    Web. Emptying that folder is left to Outlook.
29. **A sent draft lingers a few seconds on the server**: the engine remembers the drafts it has
    just sent and ignores them in the sync of Drafts for three minutes, so that they do not come
    back as not sent.

30. **The look of Outlook**: blue bar with the search at the top, command bar, Fluent 2 colors in
    light and dark, avatars, blue edge on unread messages, message on a card. Theme in
    `rustlook-ui/assets/theme.json`.
31. **Messages in the web view of the OS** (macOS, Windows; replaces decision 11 in part): HTML
    kept with its style by a second sanitizer, page without script or network (content security
    policy), pictures only as `data:` built by Rustlook, links to the browser. Native rendering
    kept for Linux, the tests and `[general] mail_view = "native"`.
32. **Photos of people**: `GetPersonaPhoto` of Outlook Web, read as binary by the script of the
    page (version 4, `binary` option, 2 MB at most). Kept in the cache (`photos` table,
    migration 4), missing ones included, for a week before asking again. Initials stay for those
    without a photo.
33. **Pictures of colleagues**: a sender the server calls internal (`MailboxType` = `Mailbox`) shows
    their remote pictures without asking, as in Outlook (logos of signatures); never in junk mail;
    `[images] remote = "ask"` stops it (decision 34). The others stay blocked by default. The list
    of Outlook Web says `OneOff` for everybody (25 out of 25 checked): only `GetItem` tells (12
    `Mailbox` out of 25), so it is read with the body (columns `sender_internal` and
    `sender_checked_at`, migrations 5 and 6); bodies already in the cache are asked for once more
    when opened.
34. **Settings window** (`Cmd+,` / `Ctrl+,`, cogwheel of the title bar): pictures from the web,
    theme, conversations, closing; each choice is saved in `config.toml` and applied at once.
    **Pictures from the web**: `[images] remote = "organization"` by default (safe: only
    colleagues load theirs without asking), `"ask"` or `"always"` (as Outlook does); never in junk
    mail; pictures attached to the mail always show.
35. **Updates from the app**: `stable` channel (the releases, by default) or `nightly` (the
    pre-releases), looked for at the start then every 6 h, installation and restart on a click.
    Never back to an older version, because of the schema of the cache.
36. **The settings of Outlook in Rustlook** (completes decision 34). The same window has those of
    Rustlook, saved in `config.toml` at each change, and those of the mailbox, page by page as in
    Outlook on the web, read from and saved on the server (`owa::settings`). Nothing leaves before
    "Save"; after the write everything is read again, and what the server did not keep is told.
    Automatic replies ask for a confirmation.
    - Rustlook follows the density and the lines of the list, when a message is marked as read,
      what opens after a move, the Bcc field. The others say that they only act in Outlook on the
      web.
    - What has an editor of its own (rules, signatures, categories…) has a link to Outlook.
    - Two more kinds of writes (decision 17): `settings`, in `PROVEN` since the `write-check
      --settings` trial of 2026-12-26, and `replies`, **not yet**: on Outlook Web the automatic
      replies are read-only.
    - `GetOwaUserConfiguration` would give almost everything at once, but its answer carries
      download tokens: never asked for.
37. **Replies and forwards made from the original**: `CreateItem` with `ReplyToItem`,
    `ReplyAllToItem` or `ForwardItem`, as `SaveOnly`; the draft is then changed and sent like the
    others. Rustlook writes the whole message (recipients, empty lists included, and quote): the
    server adds nobody. The version of the original is read again just before, since merely reading
    it changes it. The files of the original go along with a forward and are shown, but cannot be
    taken out. If Outlook Web refuses (original gone), the text is kept in a new message. After a
    breakdown or a timeout, the error is reported as it is: the next save may create a second
    draft, as for any new message. A forward saved without the files of its original says so in the
    pane, and sending stops once to warn. Standard EWS shapes, not captured; proven by `write-check
    --drafts --attachments --send-to-self --replies --moves`, run by the user on their mailbox
    (macOS, 2026-12-18): every step passed.

38. **Closing the window leaves Rustlook running, as a single instance.** The window is really
    closed, on the three OS; `AppState` stays, and a new window takes it up again (folder, search,
    open message). A single mechanism, tested without a screen, rather than hiding the window,
    which Wayland does not allow. It comes back through the tray icon, a second start or, on macOS,
    the Dock. Without an icon, or with `[general] close_to_tray = false`, closing quits: nothing
    may run without a way to find it again. That is why Linux goes through `ksni`, which reports
    that there is no notification area, and not through `tray-icon`, which keeps quiet about it. A
    message being written is saved first; if that is impossible, the window (or the pane, with Esc)
    stays and says so, and closing again discards it. **Single instance**: a lock in the data
    folder says who runs; the second start asks for the window through a Unix socket or a named
    pipe, then stops. While the first one is closing, it waits and then takes over. A failure here
    never keeps the app from starting. The demo is not concerned.
39. **AI agents: each right is separate and off by default.** The MCP server lives in the app (a
    single process per browser profile, decision 15), on 127.0.0.1, with a token kept in a file of
    its own and a check of `Host` and `Origin`. Reading is set folder by folder; saving drafts,
    sending, moving and deleting each have their permission, read again at each call and bounded by
    `[mailbox]`. Sending then no longer asks for a confirmation, at the request of the user; in
    return, an agent only sends the drafts it created since the start and that nobody opened, one
    by one, without a new try after a failure. Deleting stops at Deleted Items. The window tells of
    each change. **Written reply (`w`)**: the agent gets text and gives text back. Checked against a
    fake local API: Claude Code has no tool; Codex has no shell, web or MCP server, but keeps a tool
    that edits files (held back by its read-only sandbox) and sub-agents. Other agents are not
    offered, since the same could not be checked. Part of the code comes from rusty-teams (MIT,
    `crates/rustlook-mcp/LICENSE-rusty-teams`).
40. **Several mailboxes in one window, one shown at a time** (a choice of the user, rather than a
    common inbox or an instance per account; Microsoft 365 work accounts only). An `AppState` stays
    one mailbox; `Mailboxes` holds several, and the window follows the one that is shown. The first
    mailbox keeps its files in the data folder: no migration, no new sign-in. The others are in
    `<data>/mailboxes/<n>/` (cache, browser profile, attachments), and these folders are the list,
    without a copy in `config.toml`. Removing a mailbox first sets a `removed` mark, then erases;
    what is left goes at the next start. The first one cannot be removed: it is the one that runs
    the MCP server. **Never mix two mailboxes**: after each connection, the owner is compared with
    the one of the cache. If it is somebody else, the session is erased before any sync; a mailbox
    that is already there is not added twice. On Windows, the silent sign-in through the account of
    the system only serves the first one. The settings are common. The mailboxes that are not shown
    are checked at the background pace. A message being written is saved in its mailbox before
    switching to another.
41. **Agents reach every mailbox, or those the user picks** (at their request; completes
    decision 39). One server, one token; `[mcp] mailboxes` or `all_mailboxes` says which mailboxes
    exist for agents. At the start, only the first one: an added mailbox does not open by itself.
    The rights are common to the open mailboxes, the folders are picked in each. Each cache numbers
    its messages from 1: the ids given to agents therefore hold the number of the mailbox, so that
    a deletion never hits the message with the same number in another one. A new message has to name
    its mailbox as soon as there are several; a reply leaves from the one of the message. Removing
    a mailbox also removes its access, since its number may be used again.
42. **Invitations: a card above the message, and an answer in two steps** (at the request of the
    user, after Outlook on the web). The card says when, where, who organizes, what conflicts, and
    the answer already given; it also shows the answers received, with the time proposed, and the
    cancellations.
    - A button (or `y`, `t`, `n`) prepares the answer in the card: message, email to the organizer
      or not, another time. "Follow" is added when the calendar says that the meeting allows it
      (`IsFollowableMeeting`). Nothing leaves before "Send the answer": it is the confirmation of
      decision 20, without one more dialog. The form is in the card because the web view covers
      anything that would float over the message.
    - The answer leaves at once and does not go through the outbox, like a send: it is never
      replayed. After a failure, Rustlook asks to look at the calendar.
    - The details are read apart from the body (`GetItem` with every property, then
      `GetCalendarEvent` for the meeting of the calendar): if they fail, the message still opens.
      The cache keeps them. `GetItem` never gives the place, even when asked: only
      `GetCalendarEvent` does (seen on 2026-12-27 on real invitations).
    - Writes: `RespondToMeetingMessage`, the request of the reading pane of Outlook on the web,
      read in its public scripts on 2026-12-27 (they never send `AcceptItem`), and `CreateItem`
      with `RemoveItem`. Following is a `Tentative` answer with `Attendance` and `Mode` set to 3.
      `meetings` kind, in `PROVEN` since 2026-12-27 **before its trial**, by choice of the user:
      the only exception to decision 17.
    - The link to join comes from the sender: only `https` pages of Teams, Zoom, Google Meet and
      Webex get a button.
    - Agents cannot answer invitations.
43. **Notifications through GPUI, decided by the engine.** GPUI already knows how to show a
    notification of the system on the three OS: no dependency added.
    - The engine says what is new (`take_arrivals`): unread, in the inbox, received after the
      latest known message (give or take ten minutes), and unknown to the other folders. Never on
      the first sync. Kept apart from the sync report: a sync that fails after the inbox loses
      nothing.
    - `notifications` lives without a window and follows every mailbox. Nothing when the inbox
      concerned is shown in front; a single notification beyond three messages; taken back once the
      message is read, except on Linux where the protocol does not allow it.
    - The click finds the message by its server id, since macOS keeps notifications from one run to
      the next and the cache may give its own numbers again. A message being written is saved first.
    - The notifications of GPUI are silent: the sound is played by Rustlook (`chime`), and off by
      default because it does not follow the Do not disturb mode of the system.
    - macOS only shows notifications for the app started from its bundle, not by `cargo run`. The
      permission is asked for at the start, otherwise the first one would be lost.
    - An expired session is reported once: without it, no message would arrive any more.
44. **Calendar: a tab, and every mailbox together** (at the request of the user). The mail shows one
    mailbox at a time; an agenda is for knowing where one has to be, whatever the account. Each
    mailbox has its color, and hides on a click (`[calendar] hidden_mailboxes`, by number; removing
    a mailbox frees its number).
    - Read-only: no new write. Invitations are answered from the invitation (decision 42), events
      are created in Outlook.
    - Events are read by week, from Monday, with `GetCalendarView` on the main calendar, dates
      asked for in UTC. The current week and the next one are always followed, for the next event;
      the others when they are shown, at most every five minutes except with `Ctrl+R`.
    - The reading comes after the sync of the mail and apart from it: its failure is told in the
      calendar and never holds a message back. The cache (`events`, `event_details`,
      `event_ranges`) keeps what was read, and can tell an empty week from a week never read.
    - The keys of the mail do nothing while the calendar is shown: `e` or `#` would act on a message
      nobody sees.
    - Working days and hours, first day of the week and declined events follow the settings of
      Outlook that Rustlook already reads.
    - Agents have no access to it.

## Open problems

- **Windows without "Stay signed in" nor a Windows work account**: with WebView2, the sign-in is
  asked for again at each start (decision 18). The README says so and gives the setting that avoids
  it.
- **Files of a forward**: they go along with the message, but Rustlook cannot take one out
  (`DeleteAttachment` is still to be written and proven).
- **Writing the automatic replies is to be tried** with `rustlook-dev write-check
  --automatic-replies` and the consent of the owner of the mailbox. The trial refuses to start
  while they are on. Only then does `replies` become `true` in `PROVEN`.
- **Answers to invitations are to be tried** with `rustlook-dev write-check --meetings` and the
  consent of the owner of the mailbox. One cannot answer one's own invitation: another account has
  to send some first, with the subject "Rustlook write check" followed by `accept`, `tentative`,
  `follow`, `decline`, `propose`, `silent` or `remove` (the last one then cancelled). The trial says
  what was not tried. `write-check --clean --moves` also deletes these invitations: do not run it
  before the trial. The answers are already allowed in the app (decision 42): if a case fails, fix
  it or put `meetings` back to `false` in `PROVEN`. A first run, on 2026-12-27, found no invitation
  to try.
- **Calendar to be tried with two real accounts.** With one real mailbox, it works (tried by the
  owner). The `get-calendar-view.json` fixture is still written by hand.
- **A followed meeting, read again**: none was seen yet. If the server gives neither `Attendance`
  nor `ResponseMode`, the card will say "tentative" the next time it opens.
- **Marks and moves proven on a draft of the tool**, and deletion on received and sent messages:
  the same requests serve the other messages, but real use in the app is still to be observed.
- **Web view to be checked by eye.** The screenshots of the GPUI driver do not show it: its content
  is checked by `rustlook-dev render-page` in a browser, its position by the logs. Still to be
  confirmed by the user in the app, in particular the keyboard after a click in a message.
- **Draft written elsewhere**: reopened as plain text (formatting lost), and its attachments are not
  taken over.
- **Outlook Web redirects to `outlook.cloud.microsoft`.** The three hosts (`outlook.office.com`,
  `outlook.office365.com`, `outlook.cloud.microsoft`) are accepted and the calls use paths relative
  to the origin of the page.
- **Real tests on Windows and Linux.** Development happens on macOS. The CI starts the real engine
  of each OS on a local page (`engine-check`); what needs a real session is checked by hand on
  Windows and Linux, as on 2026-12-17, at each new write.
- **Update never played from end to end.** The versions have had it since v0.3.0: the trial is
  possible, from one published version to the next. The replacement is tested on temporary files
  (with `ditto` and `codesign` on macOS). Still to be tried by hand on each OS: a real update, the
  restart, and the `.deb` through `pkexec`, which was not run anywhere.
- **Several mailboxes to be tried with two real accounts**: adding, going from one to the other,
  restarting, removing, and on Windows the sign-in of the second account. The tests only use
  invented mailboxes. Each mailbox has its browser (about 230 MB measured for one on macOS). `o`
  opens Outlook in the browser of the user, without choosing the account.
- **Old toolchains on recent macOS.** On the development machine, Rust 1.96 and earlier no longer
  load proc-macros (the linker of the system is too recent). Hence the pinned toolchain.
- **Tray icon to be tried by hand** on the three OS: the tests cover closing, the return of the
  window and the hand-over between two starts, not the icon itself nor bringing the window to the
  front.

## Next step

What depends on the user:

1. Pass on the details of the Windows and Linux trials, to note them here.
2. Use the app on their mailbox (macOS) and report what is wrong: how mail looks, actions, writing,
   one-click setup of the AI clients.

Without waiting:

3. What follows is in [ROADMAP.md](ROADMAP.md), section "Next": start at login, then real time
   (M6). The calendar (M7) is still to be tried with two real accounts. A release is published by
   raising the version of `Cargo.toml`, then merging `develop` into `release`.
