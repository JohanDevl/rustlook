# Security

Rustlook is in early development. This document describes the design every milestone is held
to; parts of it are not built yet.

## What Rustlook protects

Rustlook shows your work mail, so it handles two kinds of sensitive data: the Microsoft 365
session and the mail itself.

**The session never reaches Rustlook.** You sign in inside a Chromium engine (WebView2 on
Windows, an installed Chromium browser on Linux and macOS) that runs with a profile of its own.
Rustlook drives that page over the Chrome DevTools Protocol: it asks the page to run a `fetch`
and gets the JSON answer back.

- Rustlook does not read, log, store or forward tokens, cookies, passwords or authorization
  headers. The small script it injects never returns them.
- Rustlook makes no authenticated HTTP request of its own.
- Log lines and error texts pass through a redaction filter (`Bearer`, JSON Web Tokens,
  `Authorization`, `Cookie` and token-like parameters) before they are written. Unit tests
  cover the filter.
- The browser profile is used by Rustlook only. Your everyday browser profile is never opened.
- Each mailbox has a browser profile and a cache of its own. After each connection Rustlook checks
  who is signed in, before it synchronizes: if it is somebody else, it deletes that session. When
  Outlook on the web does not say who it is, Rustlook goes on.
- Removing a mailbox deletes its session, its cache and its attachments from this computer, at the
  latest when Rustlook starts again.
- On Linux and macOS the DevTools port listens on `127.0.0.1` only, on a random port, and
  closes when Rustlook exits. On Windows Rustlook uses the DevTools API of WebView2, which
  opens no port.

**The mail cache is local.** Messages and the events of your calendar are cached in a
SQLite database in your user data folder so that the app starts instantly and search works
offline. On Unix the folder is created with mode `0700`. The cache is not encrypted by Rustlook: use full-disk encryption.

**Notifications show mail outside Rustlook.** The sender, the subject and the first words of new
mail go to the notifications of your system, which may keep them and show them on the lock screen.
Your system has settings for that; **Settings > New mail alerts** turns them off.

**No telemetry.** Rustlook reaches your mailbox only through the page you signed in to, on the
Microsoft domains that Outlook on the web uses. It makes two other kinds of requests itself:
for the remote pictures of a message, and to GitHub for its own updates.

**Pictures from the web load only from colleagues, by default.** Loading a picture tells its
server that you opened the mail and gives it your IP address: newsletters use that to track
their readers. By default, only mail from colleagues (a sender the server reports as a
mailbox of your own organization's directory) loads its pictures without asking; other mail
shows none until you ask ("Show pictures", `i`) or trust its sender (`Shift+I`). Settings
(`Cmd+,` or `Ctrl+,`, or `[images] remote` in `config.toml`) offer "always", as Outlook
does, and "ask each time". Mail in the junk folder never loads its pictures by itself, and
pictures sent inside the mail always show: they reveal nothing.

Rustlook fetches those pictures itself, outside the signed-in page: no cookie, no credential
and no referrer goes with the request, only `GET` over `http` or `https` is made, and
addresses of your computer or of your local network are refused.

**Updates come from the releases of this repository, and only when you say so.** When it starts
and every 6 hours, Rustlook asks `api.github.com` for the latest release. GitHub sees your IP
address, as for any visit; the request holds no version, no identifier and nothing about your
mailbox. `[updates] check = false`, or the switch in Settings, stops these requests. `--demo`
and copies built from source make none.

Nothing is downloaded before you click. The file comes over HTTPS, and is installed only if its
size and its SHA-256 are the ones GitHub gives for it. Rustlook does not check who signed it: an update is
worth what a download from the releases page is worth, no more. Someone who controls the
repository controls both the file and its checksum. The Debian package is installed as root by
`apt-get`, after the system asked for your password.

**A message is shown in a locked-down web view (macOS, Windows).** To look as its sender
made it, a message is drawn by the web view of the OS. Before that, everything that runs,
submits or frames is removed from it, and the page it is put in allows no script and no
network access at all: its pictures are only ever data Rustlook fetched or the message
carried, and its links open in your browser. The view keeps nothing on disk.

**The session is kept by the browser, not by Rustlook.** So that you do not sign in at every
start, Rustlook tells its Chromium profile to restore the last session, the way "Continue
where you left off" does in a browser. Rustlook itself reads and writes no cookie. On Windows
with WebView2 this is not possible; see the README.

**Nothing is sent without you.** A message only leaves after you confirm it in a dialog, unless
you gave AI agents the permission to send. The answer to an invitation leaves after a second
click, on "Send the answer". A send or an answer that failed is never retried by itself. Agents
cannot answer invitations.

**The button that joins a meeting only opens known services.** The link comes from whoever wrote
the invitation: only `https` pages of Teams, Zoom, Google Meet and Webex get the button, which
says where it leads.

**AI agents get nothing until you allow it.** The local MCP server is off by default. Turned on
in Settings, it listens on `127.0.0.1` only. A request needs a random token of 256 bits and is
refused when its `Host` or its `Origin` is not local, so that a web page cannot reach it. The
token is in a file of its own that only your user can read (mode `0600` on Unix), and in the
settings of the agents you set up; it is never logged, and "New token" locks them all out.

- An agent sees only the folders you allow. Others answer as if they did not exist.
- With several mailboxes, an agent sees only those you pick; at the start, the first one. A
  mailbox you add stays closed until you open it, unless you chose "all mailboxes". The ids an
  agent works with hold their mailbox, so that a change never lands in another one.
- Saving drafts, sending, moving and deleting are four separate permissions, all off. They are
  checked at each call, and never go beyond what Rustlook itself may do in the mailbox.
- With the permission to send, an agent sends without a confirmation in Rustlook, but only the
  drafts it saved since Rustlook started and that you have not opened. If the send fails, the
  agent cannot try that draft again.
- Deleting moves to Deleted Items. No tool deletes for good.
- Rustlook tells you what agents changed: at once, or when its window opens again.

What an agent reads goes to its provider. Mail is also written by strangers, and a message can
hold instructions meant for the agent (prompt injection). Rustlook marks mail as untrusted,
removes invisible characters, and turns the pictures of an agent's draft into links, but none
of this is a guarantee. **An agent that may read and send can be tricked into sending your mail
to someone else.** Allow sending only with that in mind, and for as few folders as you can. The
same goes from one mailbox to another: a message in one could have an agent send what it read in
another one. Open to agents only the mailboxes that may meet.

**An agent that writes a reply (`w`) gets text and gives text back.** Rustlook starts Claude Code
or Codex in an empty folder, without your settings or your MCP servers, and hands it the
conversation. Claude Code (2.1.358) was checked to have no tool at all. Codex has no switch for
that. Version 0.174 was checked to have no shell, no web search and no MCP server; it keeps a
tool that edits files, held back only by its read-only sandbox, and one that starts sub-agents,
whose own tools were not checked. The reply opens as a draft. The text goes to the provider of
the agent.

## What Rustlook does not protect against

- Another program running as your user. It can read the cache, the token of the MCP server and
  the browser profile, and it
  can connect to the local DevTools port while Rustlook runs (Linux and macOS).
- A compromised machine or browser.
- Changes on Microsoft's side. Rustlook relies on internal APIs of Outlook on the web.

## Supported versions

Only the latest release gets security fixes. Fixes are not backported.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private vulnerability reporting on this
repository ("Security" tab, "Report a vulnerability"). You should get an answer within a week.

Never include tokens, cookies or real mail in a report.
