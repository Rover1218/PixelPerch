// Embeds the Windows manifest (per-monitor DPI v2, long paths; the app
// icon). The manifest's processorArchitecture matches the target, so one
// source builds for x64 and ARM64 alike.
fn main() {
    println!("cargo:rerun-if-changed=res/app.manifest");
    println!("cargo:rerun-if-changed=res/pixelperch.ico");
    // Its DLLs come from System32 only: the setup runs in the downloads
    // folder, where anyone's DLL may lie, and asks for an administrator.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let store = std::env::var_os("CARGO_FEATURE_STORE").is_some();
    let rc = resources(store);
    embed_resource::compile(rc, embed_resource::NONE)
        .manifest_required()
        .expect("failed to compile resources");
}

/// Writes the manifest for this target into OUT_DIR and the rc that embeds
/// it next to the icon, and answers with the rc's path. The Store's package
/// gives the app its identity, so its manifest names no other package.
fn resources(store: bool) -> std::path::PathBuf {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let here = std::env::current_dir().expect("the project's folder");
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "amd64",
        Ok("aarch64") => "arm64",
        Ok(other) => panic!("no processorArchitecture known for {other}"),
        Err(_) => panic!("CARGO_CFG_TARGET_ARCH not set"),
    };
    let mut manifest = std::fs::read_to_string("res/app.manifest").expect("app.manifest");
    if store {
        // The Store's package gives the app its identity, so its manifest
        // names no other package.
        let kept: Vec<&str> = manifest.lines().filter(|l| !l.trim_start().starts_with("<msix ")).collect();
        assert_eq!(kept.len() + 1, manifest.lines().count(), "one <msix> line");
        manifest = kept.join("\n");
    }
    assert!(manifest.contains("processorArchitecture=\"*\"") || manifest.contains("processorArchitecture=\"amd64\""), "architecture token");
    manifest = manifest.replace("processorArchitecture=\"amd64\"", &format!("processorArchitecture=\"{arch}\""));
    let name = if store { "store.manifest" } else { "pixelperch.manifest" };
    std::fs::write(out.join(name), &manifest).expect("manifest");
    let path = |p: std::path::PathBuf| p.display().to_string().replace('\\', "/");
    let rc = format!("1 24 \"{}\"\n1 ICON \"{}\"\n", path(out.join(name)), path(here.join("res/pixelperch.ico")));
    let rc_name = if store { "store.rc" } else { "pixelperch.rc" };
    std::fs::write(out.join(rc_name), rc).expect("rc");
    out.join(rc_name)
}
