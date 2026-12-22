//! Platform shims for `editroom-app` that cannot live in the app crate itself.
//!
//! `crates/editroom-app` is `#![forbid(unsafe_code)]`. The macOS Dock icon for
//! a bare binary (`cargo run`, not the `.app` bundle) is set with
//! `-[NSApplication setApplicationIconImage:]`, an `unsafe` Objective-C
//! message, so that single call lives here behind a safe function. Every
//! `pub` item is pure Rust and tested on every platform; on non-macOS targets
//! the Dock call is a no-op returning `false`.

mod termination;

pub use termination::{
    TerminationDecision, TerminationHook, allow_next_macos_termination,
    install_macos_termination_hook, reply_macos_termination,
};

/// Width and height from a PNG's IHDR chunk, or `None` if `png` is not a PNG.
///
/// Pure Rust, no dependencies: [`set_macos_dock_icon_png`] uses it to refuse
/// bytes AppKit cannot decode before crossing into Objective-C, and tests
/// cover it on every platform.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if png.len() < 24 || &png[..8] != SIGNATURE || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

/// Gives the running macOS application a Dock icon from PNG bytes.
///
/// Returns `true` when AppKit accepted the image (macOS only, main thread).
/// On every other platform this is a no-op and returns `false`: Linux/Windows
/// take the icon from the window (`WindowOptions.icon`), the package or the
/// executable.
pub fn set_macos_dock_icon_png(png: &[u8]) -> bool {
    if png_size(png).is_none() {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        use objc2::AnyThread as _;
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;

        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let data = NSData::with_bytes(png);
        let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
            return false;
        };
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: main thread (proven by `MainThreadMarker`), and
        // `setApplicationIconImage:` is AppKit's main-thread setter; `image`
        // is a live NSImage for the duration of the call.
        unsafe { app.setApplicationIconImage(Some(&image)) };
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        // Linux/Windows take their icon from the window (`WindowOptions.icon`),
        // the package or the executable.
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Signature + IHDR length/type + width/height (big-endian).
    fn header(width: u32, height: u32) -> Vec<u8> {
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png
    }

    #[test]
    fn reads_png_dimensions() {
        assert_eq!(png_size(&header(512, 512)), Some((512, 512)));
        assert_eq!(png_size(&header(16, 16)), Some((16, 16)));
        assert_eq!(png_size(&header(1024, 1024)), Some((1024, 1024)));
    }

    #[test]
    fn rejects_non_png_and_zero_sizes() {
        assert_eq!(png_size(b""), None);
        assert_eq!(png_size(b"not a png at all, just bytes"), None);
        let mut jpeg = header(32, 32);
        jpeg[0] = 0xff;
        assert_eq!(png_size(&jpeg), None);
        let mut wrong_chunk = header(32, 32);
        wrong_chunk[12..16].copy_from_slice(b"IDAT");
        assert_eq!(png_size(&wrong_chunk), None);
        assert_eq!(png_size(&header(0, 32)), None);
        assert_eq!(png_size(&header(32, 0)), None);
        assert_eq!(png_size(&header(32, 32)[..23]), None);
    }

    #[test]
    fn rejects_invalid_bytes_deterministically() {
        assert!(!set_macos_dock_icon_png(b"not a png"));
    }
}
