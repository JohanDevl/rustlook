# Rustlook

A native, keyboard-first client for Outlook (Microsoft 365), written in Rust with
[GPUI](https://www.gpui.rs/). It targets Windows, Linux and macOS.

> [!WARNING]
> Rustlook is an unofficial project. It is not affiliated with, endorsed by or supported by
> Microsoft. It relies on internal APIs of Outlook on the web, which can change or stop working
> without notice. Check that using it is compatible with the policies of your organization
> before you sign in with a work account.

> [!NOTE]
> Early development: the workspace builds and opens an empty window, nothing more yet.
> [PLAN.md](PLAN.md) tracks the milestones.

## Why

In many organizations a third-party mail client that uses Microsoft Graph with its own app
registration stops at the "Need admin approval" screen. Rustlook asks nothing of the tenant:

1. It opens Outlook on the web in a Chromium engine it controls, with a profile of its own.
2. You sign in there as usual: SSO, MFA, conditional access, whatever your organization requires.
3. The page then stays hidden and serves as the backend. Rustlook runs its API calls inside the
   page over the Chrome DevTools Protocol and only gets JSON answers back.

Tokens, cookies and passwords never leave that page. Rustlook does not read, log or store them.

The approach comes from [rusty-teams](https://github.com/danieldaeschle/rusty-teams), which does
the same for Microsoft Teams.

## Requirements

| OS | Web engine |
|---|---|
| Windows 10/11 | [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (part of Windows 11) |
| Linux | A Chromium browser: Chrome, Edge, Chromium or Brave |
| macOS | A Chromium browser: Chrome, Edge, Chromium or Brave |

## Build from source

Rust 1.100 or newer (MSRV). The toolchain is pinned in `rust-toolchain.toml`, so `rustup`
installs the right one by itself.

```bash
cargo run -p rustlook-ui                   # the app (binary `rustlook`)
cargo run -p rustlook-dev -- engine-check  # checks the web engine, no account needed
cargo run -p rustlook-dev -- --help        # the other developer tools
cargo test --workspace
```

Linux needs the GPUI build dependencies:

```bash
sudo apt install build-essential pkg-config libfontconfig-dev libwayland-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libx11-xcb-dev libxcb1-dev
```

## Workspace

| Crate | Job |
|---|---|
| `rustlook-ui` | GPUI desktop app, binary `rustlook` |
| `rustlook-core` | Models, sync engine, actions. No UI dependency |
| `rustlook-store` | SQLite cache, migrations, full-text search |
| `rustlook-bridge` | Web engine, DevTools protocol, Outlook on the web endpoints |
| `rustlook-mcp` | Local MCP server for AI agents: read, search and draft, never send |
| `rustlook-dev` | Developer tools |

Dependencies point one way: `ui -> core -> (bridge, store)` and `mcp -> core`.

## Security

See [SECURITY.md](SECURITY.md) for the threat model and how to report a vulnerability.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
this project by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.

Outlook, Microsoft 365 and Microsoft Teams are trademarks of the Microsoft group of companies.
