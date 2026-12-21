//! Embeds `assets/app-icon/AppIcon.ico` into the Windows executable so
//! Explorer, the taskbar and Alt-Tab show the Editroom icon instead of the
//! default program icon.
//!
//! A no-op on every other platform: `embed-resource` is a build-dependency
//! only for Windows targets and the call is `cfg(windows)`-gated, so macOS
//! and Linux builds neither build the crate nor run the resource compiler.
//!
//! NOTE: `cfg!(windows)` in a build script is the HOST platform. Cross-
//! compiling from macOS/Linux with `--target x86_64-pc-windows-msvc` does
//! NOT embed the icon (the resource compiler is not available on the host);
//! only a native Windows build embeds it. See docs/PLATFORM.md §3.3.
//! (Not yet exercised on a real Windows machine.)

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app-icon/AppIcon.rc");
    println!("cargo:rerun-if-changed=assets/app-icon/AppIcon.ico");
    if cfg!(windows) && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon();
    }
}

#[cfg(windows)]
fn embed_windows_icon() {
    use embed_resource::{CompilationResult, ParamsIncludeDirs};

    let result = embed_resource::compile(
        "assets/app-icon/AppIcon.rc",
        ParamsIncludeDirs(["assets/app-icon"]),
    );
    if let CompilationResult::NotAttempted(reason) = &result {
        println!("cargo:warning=editroom-app: Windows icon not embedded ({reason})");
    }
    result
        .manifest_optional()
        .expect("compile assets/app-icon/AppIcon.rc into the executable");
}

#[cfg(not(windows))]
fn embed_windows_icon() {}
