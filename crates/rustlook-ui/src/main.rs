//! Rustlook: a native client for Outlook (Microsoft 365).
//!
//! Milestone M0 only proves that the GPUI stack builds and opens a window on Windows, Linux
//! and macOS. The three-pane mail UI arrives with milestone M3.

// No console window next to the app on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use gpui_kit::component::label::Label;
use gpui_kit::{
    App, AppContext, Bounds, Context, IntoElement, ParentElement, Render, Styled, TaskExt,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};
use rustlook_core::{APP_NAME, logging};

struct Shell;

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(Label::new(APP_NAME))
            .child(Label::new(
                "Native client for Outlook (Microsoft 365). Work in progress.",
            ))
    }
}

fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    }
}

fn main() {
    logging::init("info");
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            let options = window_options(cx);
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Shell)).detach_and_log_err(cx);
        });
}
