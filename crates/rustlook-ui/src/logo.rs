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

/// Shows the logo in the Dock. A packaged app gets it from its bundle; run from Cargo, the
/// Dock would otherwise show the icon of a plain executable.
#[cfg(target_os = "macos")]
pub fn show_in_dock() {
    use objc2::{AnyThread as _, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let data = NSData::with_bytes(include_bytes!("../../../assets/logo/rustlook-512.png"));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        // Safety: called on the main thread, with an image that lives as long as the app
        // holds it.
        unsafe {
            NSApplication::sharedApplication(main_thread).setApplicationIconImage(Some(&image));
        }
    }
}

/// Elsewhere the icon comes from the executable (Windows) or from the desktop entry
/// (Linux).
#[cfg(not(target_os = "macos"))]
pub fn show_in_dock() {}
