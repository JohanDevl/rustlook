//! The logo of Rustlook: a letter sealed with a rust-coloured seal that has an eye. The
//! drawings are in `assets/logo` at the root of the repository (`rustlook.svg` is the
//! source); the app carries the few sizes it draws itself.

use std::sync::{Arc, OnceLock};

use gpui_kit::{Image, ImageFormat};

/// The letter and its seal without the blue tile, for the blue title bar.
pub fn mark() -> Arc<Image> {
    static MARK: OnceLock<Arc<Image>> = OnceLock::new();
    MARK.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/logo-mark.png").to_vec(),
        ))
    })
    .clone()
}

/// The whole logo, on its tile, as the Dock and the taskbar show it.
pub fn tile() -> Arc<Image> {
    static TILE: OnceLock<Arc<Image>> = OnceLock::new();
    TILE.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/logo.png").to_vec(),
        ))
    })
    .clone()
}

/// Shows the logo where macOS shows the app. A packaged app gets it from its bundle. Run
/// from Cargo, the app is a plain executable: the Dock is given the logo while the app
/// runs, and the executable gets it as its own icon, which is what the window overview and
/// the app switcher show.
#[cfg(target_os = "macos")]
pub fn show_in_dock() {
    use objc2::{AnyThread as _, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage, NSWorkspace, NSWorkspaceIconCreationOptions};
    use objc2_foundation::{NSBundle, NSData, NSString};

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(include_bytes!("../../../assets/logo/rustlook-512.png"));
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        return;
    };
    // Safety: called on the main thread, with an image that lives as long as the app
    // holds it.
    unsafe {
        NSApplication::sharedApplication(main_thread).setApplicationIconImage(Some(&image));
    }
    let bundled = NSBundle::mainBundle()
        .bundlePath()
        .to_string()
        .ends_with(".app");
    if bundled {
        return;
    }
    let Ok(executable) = std::env::current_exe() else {
        return;
    };
    let path = NSString::from_str(&executable.to_string_lossy());
    let done = NSWorkspace::sharedWorkspace().setIcon_forFile_options(
        Some(&image),
        &path,
        NSWorkspaceIconCreationOptions(0),
    );
    if !done {
        tracing::debug!("the executable could not be given the logo as its icon");
    }
}

/// Shows how many messages are unread on the icon of the Dock, nothing for none.
#[cfg(target_os = "macos")]
pub fn badge_dock(unread: i64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let label = (unread > 0).then(|| NSString::from_str(&unread.to_string()));
    NSApplication::sharedApplication(main_thread)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

/// Elsewhere the icon of the notification area says it.
#[cfg(not(target_os = "macos"))]
pub fn badge_dock(_: i64) {}

/// Elsewhere the icon comes from the executable (Windows) or from the desktop entry
/// (Linux).
#[cfg(not(target_os = "macos"))]
pub fn show_in_dock() {}
