//! What Windows shows about our programs, for both build scripts: the manifest (Per-Monitor V2
//! DPI awareness, so every coordinate is a physical pixel; UTF-8 code page; no elevation),
//! the icon, and the name and version in the file's properties and in Task Manager.

use std::path::Path;

/// `manifest` lies next to the program's `Cargo.toml`; `description` is the name Windows shows.
pub fn embed(manifest: &str, description: &str) {
    println!("cargo:rerun-if-changed={manifest}");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os != "windows" || env != "msvc" {
        return;
    }
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let dir = Path::new(&dir);
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        dir.join(manifest).display()
    );

    let icon = dir.join("../../brand/assets/wingmode.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon(&icon.to_string_lossy())
        .set("ProductName", "Wingmode")
        .set("FileDescription", description)
        .set("CompanyName", "Wingmode contributors")
        .set("LegalCopyright", "MIT or Apache-2.0")
        .compile()
        .expect("rc.exe from the Windows SDK makes the resources");
    #[cfg(not(windows))]
    let _ = description;
}
