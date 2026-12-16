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
and only through the page you signed in to.

**Agents cannot send.** The local MCP server is off by default. Its tools read, search and
create drafts. They never send, delete or move mail.

## What Rustlook does not protect against

- Another program running as your user. It can read the cache and the browser profile, and it
  can connect to the local DevTools port while Rustlook runs (Linux and macOS).
- A compromised machine or browser.
- Changes on Microsoft's side. Rustlook relies on internal APIs of Outlook on the web.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private vulnerability reporting on this
repository ("Security" tab, "Report a vulnerability"). You should get an answer within a week.

Never include tokens, cookies or real mail in a report.
