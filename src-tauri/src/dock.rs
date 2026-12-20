//! Dock icon for the bare binary. macOS takes the Dock icon only from an app
//! bundle, so `make install` and the release tarball would show a generic one.
//! Inside `purr.app` this sets the same icon again, which is harmless.

use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::NSData;

const ICON: &[u8] = include_bytes!("../icons/icon.icns");

/// Call on the main thread (Tauri's `setup` hook runs there).
pub fn set_icon() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let data = NSData::with_bytes(ICON);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else { return };
    let app = NSApplication::sharedApplication(mtm);
    unsafe { app.setApplicationIconImage(Some(&image)) };
}
