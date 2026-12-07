fn main() {
    // The compile-time channel guard (work item #5): exactly one of the two
    // channel features must be selected, so a release can never ship an
    // ambiguous binary. build.rs runs for every cargo command, which makes
    // this the one place a no-feature build can be failed reliably.
    let stable = std::env::var_os("CARGO_FEATURE_STABLE").is_some();
    let volvox = std::env::var_os("CARGO_FEATURE_VOLVOX").is_some();
    match (stable, volvox) {
        (true, true) => panic!(
            "Ambiguous channel: build with --features stable OR --features volvox, not both"
        ),
        (false, false) => panic!(
            "No channel selected: build with --features stable or --features volvox"
        ),
        _ => {}
    }
    // Forward the CI publish version (X.Y.IID) to the crate: self_update
    // compares CURRENT_VERSION against the CMS-advertised version, so the
    // binary must carry the exact published version, not the manifest
    // placeholder.
    println!("cargo:rerun-if-env-changed=LAUNCHER_PUBLISH_VERSION");
    // rerun-if-env-changed disables cargo's default any-change rerun of the
    // build script; keep the embedded icon fresh on .ico edits.
    println!("cargo:rerun-if-changed=packaging/nsis/icons");
    if let Some(v) = std::env::var_os("LAUNCHER_PUBLISH_VERSION") {
        println!("cargo:rustc-env=LAUNCHER_PUBLISH_VERSION={}", v.to_string_lossy());
    }
    let icon = if volvox {
        "packaging/nsis/icons/jipipe-volvox.ico"
    } else {
        "packaging/nsis/icons/jipipe.ico"
    };
    // Embed the JIPipe icon into the Windows executable so the exe itself,
    // the taskbar, and Alt-Tab show the JIPipe symbol.
    //
    // Key off the *target* OS so this also behaves correctly when
    // cross-compiling. No-op for non-Windows targets.
    //
    // This is best-effort: the desktop/start-menu shortcuts get their icon
    // from the `icons\jipipe.ico` / `icons\fiji.ico` files that the NSIS
    // installer ships (see packaging/nsis/jipipe-launcher.nsi), so a missing
    // resource compiler on the build host must not break the release.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        match winres::WindowsResource::new().set_icon(icon).compile() {
            Ok(()) => {}
            Err(e) => {
                println!(
                    "cargo:warning=Skipping icon embedding into the .exe ({}); \
                     shortcuts use the shipped .ico files instead.",
                    e
                );
            }
        }
    }
}
