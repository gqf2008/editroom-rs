//! The application icon shipped in `assets/app-icon/` (upstream Editroom
//! AppIcon set, MIT; provenance in `assets/app-icon/README.md`).
//!
//! - macOS Dock when running the bare binary (`cargo run`): 512 px PNG handed
//!   to AppKit through `editroom_platform::set_macos_dock_icon_png` (the app
//!   crate itself stays `#![forbid(unsafe_code)]`). Inside `Editroom.app` the
//!   bundle's `AppIcon.icns` already supplies the icon.
//! - X11 window icon: `WindowOptions.icon` takes an `RgbaImage`; the 128 px
//!   PNG is decoded once when the window is created. GPUI 0.3.0 reads the
//!   field on X11 only (Wayland and macOS ignore it). It writes the property
//!   in one classic X11 ChangeProperty request, so 256 px (65,538 cardinals)
//!   overflows the 16-bit request length and leaves an empty property.
//! - Packaging (`scripts/package-*.sh` / `.ps1`) reads the same `app-icon/`
//!   directory for the `.icns`, the hicolor PNG and the `.ico`.

use std::sync::Arc;

/// 512x512 PNG for the macOS Dock (256 pt on a 2x display).
const DOCK_ICON_PNG: &[u8] =
    include_bytes!("../assets/app-icon/AppIcon.appiconset/icon_512x512@1x.png");
/// 128x128 PNG for the X11 window icon. The larger packaging/Dock icons stay
/// separate: this size keeps GPUI's single ChangeProperty request below the
/// classic X11 65,535 32-bit-unit request-length limit (including its header).
const WINDOW_ICON_PNG: &[u8] =
    include_bytes!("../assets/app-icon/AppIcon.appiconset/icon_128x128@1x.png");

/// Sets the macOS Dock icon for the running process (no-op elsewhere).
///
/// Call once on the main thread at startup. A failure is reported on stderr
/// but never stops the app from starting (the window and its icon still work).
pub fn install_dock_icon() {
    let applied = editroom_platform::set_macos_dock_icon_png(DOCK_ICON_PNG);
    #[cfg(target_os = "macos")]
    if !applied {
        eprintln!("editroom-app: could not set the macOS Dock icon");
    }
    #[cfg(not(target_os = "macos"))]
    let _ = applied;
}

/// The X11 window icon (`WindowOptions.icon`), decoded from the bundled PNG.
///
/// Returns `None` (with a stderr note) if the embedded asset cannot be
/// decoded; the window still opens with the default icon.
pub fn window_icon() -> Option<Arc<image::RgbaImage>> {
    match image::load_from_memory(WINDOW_ICON_PNG) {
        Ok(icon) => Some(Arc::new(icon.to_rgba8())),
        Err(error) => {
            eprintln!("editroom-app: cannot decode the window icon: {error}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_dock_icon_is_512_png() {
        assert_eq!(editroom_platform::png_size(DOCK_ICON_PNG), Some((512, 512)));
        let decoded = image::load_from_memory(DOCK_ICON_PNG).expect("decode dock icon");
        assert_eq!((decoded.width(), decoded.height()), (512, 512));
    }

    #[test]
    fn embedded_window_icon_fits_classic_x11_change_property() {
        assert_eq!(
            editroom_platform::png_size(WINDOW_ICON_PNG),
            Some((128, 128))
        );
        let icon = window_icon().expect("decode window icon");
        assert_eq!(icon.dimensions(), (128, 128));
        // ChangeProperty has a six-unit header before the property data.
        // GPUI 0.3.0 does not split the image across requests.
        let property_cardinals = 2 + icon.width() as usize * icon.height() as usize;
        assert!(property_cardinals + 6 <= u16::MAX as usize);
    }
}
