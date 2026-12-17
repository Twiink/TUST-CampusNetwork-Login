use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=windows/netmate.manifest");
    println!("cargo:rerun-if-changed=../../assets/branding/netmate-app.ico");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let manifest = manifest_dir.join("windows").join("netmate.manifest");
        let icon = manifest_dir.join("../../assets/branding/netmate-app.ico");
        let manifest = manifest.to_string_lossy();
        let icon = icon.to_string_lossy();
        winres::WindowsResource::new()
            .set_icon(&icon)
            .set_manifest_file(&manifest)
            .compile()
            .expect("failed to embed the Windows application icon and manifest");
    }
}
