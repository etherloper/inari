//! Build-time setup:
//! - embeds the app icon and version info in the Windows executable;
//! - copies a vendored libmpv next to the built executable so `cargo run`
//!   works without installing mpv. Nothing links against it at build time:
//!   Inari loads it at runtime (see src/mpv/ffi.rs).

use std::path::PathBuf;

fn main() {
    embed_windows_resources();
    copy_vendored_libmpv();
}

#[cfg(windows)]
fn embed_windows_resources() {
    println!("cargo:rerun-if-changed=assets/icon/inari.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    // GPUI loads icon resource #1 for the window and taskbar; set_icon uses
    // that ID, so the same icon shows on the exe, window and taskbar.
    resource
        .set_icon("assets/icon/inari.ico")
        .set("ProductName", "Inari")
        .set("FileDescription", "Inari video player");
    if let Err(err) = resource.compile() {
        println!("cargo:warning=couldn't embed the Windows icon: {err}");
    }
}

#[cfg(not(windows))]
fn embed_windows_resources() {}

fn copy_vendored_libmpv() {
    println!("cargo:rerun-if-changed=vendor/mpv");
    let name = match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => "libmpv-2.dll",
        Ok("macos") => "libmpv.2.dylib",
        _ => "libmpv.so.2",
    };
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let source = manifest.join("vendor/mpv").join(name);
    if !source.exists() {
        return;
    }
    // OUT_DIR is target/<profile>/build/<pkg>-<hash>/out (or .../build/<pkg>/<hash>/out
    // in newer Cargo layouts); the exe lives in target/<profile>.
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo"));
    let Some(profile_dir) = out_dir
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(|build| build.parent())
    else {
        println!("cargo:warning=couldn't find the target directory from OUT_DIR");
        return;
    };
    let dest = profile_dir.join(name);
    let up_to_date = match (source.metadata(), dest.metadata()) {
        (Ok(src), Ok(dst)) => src.len() == dst.len() && src.modified().ok() <= dst.modified().ok(),
        _ => false,
    };
    if !up_to_date && let Err(err) = std::fs::copy(&source, &dest) {
        println!("cargo:warning=couldn't copy {} to {}: {err}", source.display(), dest.display());
    }
}
