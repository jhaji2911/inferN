use std::{path::Path, process::Command};

/// On macOS, build the Apple Vision OCR helper and ship it inside the app
/// (`bundle.externalBin` in tauri.macos.conf.json), so the embedded server can
/// read scans with no download and no script.
fn build_ocr_helper() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if !target.contains("apple-darwin") {
        return;
    }
    let source = Path::new("../../tools/ocr/ocr.swift");
    let output = Path::new("binaries").join(format!("aetherion-ocr-{target}"));
    println!("cargo:rerun-if-changed={}", source.display());
    let modified = |path: &Path| path.metadata().and_then(|m| m.modified()).ok();
    if output.exists() && modified(&output) >= modified(source) {
        return;
    }
    std::fs::create_dir_all("binaries").expect("create binaries/");
    let arch = if target.starts_with("aarch64") { "arm64" } else { "x86_64" };
    let status = Command::new("swiftc")
        .args(["-O", "-target", &format!("{arch}-apple-macos12")])
        .arg(source)
        .arg("-o")
        .arg(&output)
        .status()
        .expect("swiftc is needed to build the OCR helper (install the Xcode command line tools)");
    assert!(status.success(), "building the OCR helper failed");
}

fn main() {
    build_ocr_helper();
    tauri_build::build()
}
