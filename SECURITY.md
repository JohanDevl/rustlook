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
- On Linux and macOS the DevTools port listens on `127.0.0.1` only, on a random port, and
  closes when Rustlook exits. On Windows Rustlook uses the DevTools API of WebView2, which
  opens no port.

**The mail cache is local.** Messages are cached in a SQLite database in your user data folder
so that the app starts instantly and search works offline. On Unix the folder is created with
mode `0700`. The cache is not encrypted by Rustlook: use full-disk encryption.

**No telemetry.** Rustlook only talks to the Microsoft domains that Outlook on the web uses,
and only through the page you signed in to. There is one exception, which you trigger
yourself: the remote pictures of a message.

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

**A message is shown in a locked-down web view (macOS, Windows).** To look as its sender
made it, a message is drawn by the web view of the OS. Before that, everything that runs,
submits or frames is removed from it, and the page it is put in allows no script and no
network access at all: its pictures are only ever data Rustlook fetched or the message
carried, and its links open in your browser. The view keeps nothing on disk.

**The session is kept by the browser, not by Rustlook.** So that you do not sign in at every
start, Rustlook tells its Chromium profile to restore the last session, the way "Continue
where you left off" does in a browser. Rustlook itself reads and writes no cookie. On Windows
with WebView2 this is not possible; see the README.

**Nothing is sent without you.** A message only leaves after you confirm it in a dialog. A
send that failed is never retried by itself.

**Agents will not be able to send.** The local MCP server is not built yet: nothing listens
today. It will be off by default, and its tools will read, search and create drafts, never
send, delete or move mail.

## What Rustlook does not protect against

- Another program running as your user. It can read the cache and the browser profile, and it
  can connect to the local DevTools port while Rustlook runs (Linux and macOS).
- A compromised machine or browser.
- Changes on Microsoft's side. Rustlook relies on internal APIs of Outlook on the web.

## Supported versions

Only the latest release gets security fixes. Fixes are not backported.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private vulnerability reporting on this
repository ("Security" tab, "Report a vulnerability"). You should get an answer within a week.

Never include tokens, cookies or real mail in a report.
