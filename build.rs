fn main() {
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
        match winres::WindowsResource::new()
            .set_icon("packaging/nsis/icons/jipipe.ico")
            .compile()
        {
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
