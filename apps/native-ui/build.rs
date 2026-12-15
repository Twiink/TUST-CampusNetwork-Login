use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=windows/netmate.manifest");
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let manifest = manifest_dir.join("windows").join("netmate.manifest");
        println!("cargo:rustc-link-arg-bin=netmate-ui=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=netmate-ui=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
