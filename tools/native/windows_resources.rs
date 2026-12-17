//! All three Windows executables use icon resource 1. Only the GUI owns the DPI manifest.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=../../assets/branding/netmate-app.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let icon = dir.join("../../assets/branding/netmate-app.ico");
    let mut resources = winres::WindowsResource::new();
    resources.set_icon(&icon.to_string_lossy());
    if env!("CARGO_PKG_NAME") == "netmate-ui" {
        println!("cargo:rerun-if-changed=windows/netmate.manifest");
        let manifest = dir.join("windows/netmate.manifest");
        resources.set_manifest_file(&manifest.to_string_lossy());
    }
    resources
        .compile()
        .expect("failed to embed Windows resources");
}
