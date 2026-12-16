//! Rustlook: a native client for Outlook (Microsoft 365).

// No console window next to the app on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    rustlook_ui::run();
}
