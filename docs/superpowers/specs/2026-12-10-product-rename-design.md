# Product rename: "JIPipe" and "JIPipe Volvox" (launcher work item #12)

Date: 2026-12-10
Status: draft for approval

## Intent and why

Target users do not care that the product is "a launcher". The products are
named "JIPipe" (stable) and "JIPipe Volvox" (rolling) in the UI already; what
still says "Launcher" is everything around the binary: the macOS app bundles
in Finder/Dock/Applications, the Windows Apps & Features entry, the Linux
menu entries, the window title, and the download artifact file names. The
rename removes "Launcher" from every user-visible surface without breaking
the deployed fleet's self-update.

## Goals

- Users see "JIPipe" / "JIPipe Volvox" everywhere: Finder, Dock, menu bar,
  window title, Windows Apps & Features, Linux application menus, and the
  download artifact file names on GitHub Releases and the CMS.
- Deployed launchers keep self-updating across the rename without manual
  reinstallation.
- The 2.1.3 snapshot-handover chain keeps working.

## Non-goals

- No rename of the repository (RGerst/jipipe-launcher), the Maven/crate
  package names, or the CMS project slugs.
- No change to data directories (`JIPipeLauncher` / `JIPipeLauncherStable`)
  or instance directories (`snapshot` / `stable`): they are invisible to
  users and a migration would risk their installed JIPipe instances.
- No change to the CMS's internal artifact labels ("Launcher (macOS .zip)"
  etc.): they are the cross-version self-update contract, and the download
  pages already display launcher-free labels ("Portable", "App") derived
  from them.
- No exe file-name changes on disk or inside archives (see Decisions).

## Constraints (verified in code, 2026-12-10)

1. `self_update::artifact_name()` matches the CMS `name` label exactly
   ("Launcher (macOS .zip)" etc.). The labels are stable across versions.
2. Each running launcher has its artifact layout baked in at compile time:
   `MACOS_BUNDLE_NAME` selects the staged bundle inside the extracted update
   archive (`staging/extract/<MACOS_BUNDLE_NAME>`); the child it spawns is
   that staged binary. A renamed bundle inside the archive is invisible to
   every launcher built before the rename: their update apply fails.
3. The CMS (`jipipe-cms-website`, `GitLabSnapshotService.launcherName`)
   recognizes launcher assets purely by file-name family suffix:
   `jipipe-launcher-stable-<suffix>` (stable), `jipipe-volvox-launcher-*`
   or legacy `jipipe-launcher-*` (volvox). An asset with an unrecognized
   family is not listed at all - the CMS "latest" endpoint would return no
   downloads and self-update dies fleet-wide.
4. The volvox NSIS product upgrades legacy snapshot installs in place
   (install dir `JIPipeLauncher`, exe `jipipe-launcher-win64.exe`).
5. Rolling releases are self-updating (auto-update countdown on by default),
   so the fleet crosses a bridge release within days; users who skipped an
   offered version stay behind until the next prompt.

## Approaches considered

1. **Surface rename only** (display names, no file names): one release, no
   breakage, but Finder/Applications and download file names keep "Launcher"
   - the most visible surfaces stay wrong. Rejected: does not satisfy the
   work item.
2. **Full rename in one release**: simplest code, but breaks self-update for
   every deployed launcher (constraint 2) and removes the artifacts from the
   CMS (constraint 3) until the CMS ships. Rejected: worst user impact.
3. **Full rename via bridge release (picked)**: ship a bridge release that
   makes the updater name-agnostic, let the fleet cross it, then rename.
   CMS ships its widened matching first. Zero fleet breakage; the rename
   lands one release later.

## Design

### Phase 0: CMS widening (jipipe-cms-website, deploy first)

Extend `GitLabSnapshotService.LAUNCHER_ARTIFACT_KINDS` matching so both the
old and the new file families map to the same unchanged labels:

- new stable family: `jipipe-stable-<suffix>`
- new volvox family: `jipipe-volvox-<suffix>`
- old families keep matching (existing releases in the wild).

Labels stay "Launcher (...)" for now. Both flavors' listings work with old
and new launcher releases from the same CMS build. Covered by the existing
`ReleaseDownloadSchemaContentEntryTest` plus new family cases.

### Phase 1: launcher bridge release (this repo)

The macOS self-update chain learns to work with any bundle name:

- `self_update::staged_source` / `staged_child_image` locate the staged
  bundle by globbing exactly one `*.app` directory in the extract folder
  (falling back to the compile-time `MACOS_BUNDLE_NAME` constant), instead
  of requiring the constant verbatim.
- The `--self-update` child installs the staged bundle under its own name:
  `apply_macos_bundle` swaps the installed bundle aside and moves the staged
  bundle in at the staged bundle's directory name (renaming the installed
  bundle when the names differ), so a renamed archive lands as
  `JIPipe.app` on disk. Existing installs are therefore renamed in place at
  the first update after the rename release (maintainer decision: accepted
  one-time dangle of Dock tiles/aliases at the old path).
- `perform_update` returns the inner binary of the bundle actually in place
  (resolved from the applied path, not the old `--target` path); the
  hardcoded `Contents/MacOS/jipipe-launcher` joins in `self_update.rs` and
  `gui.rs` become derived from the resolved bundle (they are already wrong
  for the stable channel's inner exe name).
- Windows and Linux need no bridge: their staged executables keep their
  names in this design (see Decisions), and the update replaces the target
  in place.

The bridge release itself still packages the OLD names (phase 2 renames
them), so pre-bridge launchers can reach it normally.

### Phase 2: launcher rename release (this repo)

- `src/channel.rs`: `MACOS_BUNDLE_NAME` becomes `JIPipe.app` (stable) /
  `JIPipe Volvox.app` (volvox); `WINDOW_TITLE` becomes `JIPipe` /
  `JIPipe Volvox`. `PRODUCT_NAME` is already correct. The channel tests'
  pinned constants move with the values.
- `packaging/build-macos-app.sh`: bundle directory and CFBundleName as
  above; bundle IDs `org.hkijena.jipipe` (stable) and
  `org.hkijena.jipipe.volvox` (volvox); zip output names
  `jipipe-stable-macos.zip` / `jipipe-volvox-macos.zip`. Icon file names
  stay.
- `packaging/build-appimage.sh` + desktop files: AppImage output
  `jipipe-stable-linux-x64.AppImage` / `jipipe-volvox-linux-x64.AppImage`;
  desktop `Name=` becomes `JIPipe` / `JIPipe Volvox`, `Comment=` loses the
  word "launcher" (e.g. "Stable releases of JIPipe"). The tar.gz archives
  are renamed too (`jipipe-stable-linux-x64.tar.gz` /
  `jipipe-volvox-linux-x64.tar.gz`); their inner executable names are
  unchanged (nothing anchors the outer archive name: the updater downloads
  to a generic staged name, and the CMS phase 0 families cover the new
  outer names).
- Windows: `APPNAME` becomes `JIPipe` / `JIPipe Volvox` in the CI makensis
  invocations; installer outputs become
  `jipipe-stable-win64-installer.exe` / `jipipe-volvox-win64-installer.exe`.
  The portable zip outputs become `jipipe-stable-win64.zip` /
  `jipipe-volvox-win64.zip`. Installed exe names, install dirs, registry
  roots and uninstall IDs are unchanged (Decisions).
- `.gitlab-ci.yml`: artifact names and the publish job's file lists move to
  the new names; `publish_github_rolling` / `publish_github_stable` upload
  the renamed files. GitHub release titles lose "Launcher" as well
  ("JIPipe X.Y.IID (rolling)" / "(stable)") - the launcher releases live in
  their own repository, so the plain product title is unambiguous there.
- Residual GUI copy sweeps in `src/gui.rs`: "Updating launcher",
  "Launcher update failed", "Launcher update exited before completing"
  become "Updating JIPipe ..." style strings; the tests pinning those
  strings move with them. The NSIS `APPDESCRIPTION` becomes
  "Stable releases of JIPipe" / "Rolling releases of JIPipe (Volvox)", and
  the installer deletes the previous APPNAME-derived uninstall shortcut so
  in-place upgrades do not leave "Uninstall JIPipe Volvox Launcher.lnk"
  behind (same pattern as the existing REMOVELEGACYSNAPSHOTSHORTCUTS).
- Phase 1 also fixes the hardcoded inner-executable joins
  (`Contents/MacOS/jipipe-launcher` in `self_update.rs` and `gui.rs`) to
  derive the relaunched binary from the resolved bundle: they are wrong for
  the stable channel today (`jipipe-launcher-stable`) and are a prerequisite
  for any bundle-name flexibility.
- README: package table and download examples updated.
- Self-update compatibility relies on phase 1 (constraint 2) and phase 0
  (constraint 3). The 2.1.3 handover keeps working because the CMS labels
  and the bridge-era archives it consumes are unchanged (constraints 1, 4).

## Sequencing

- Phase 0 (CMS) may ship any time before phase 2's artifacts publish; it is
  backward compatible.
- **Phase 2 merges no earlier than 14 days after the phase 1 bridge release
  publishes** (maintainer decision 2026-12-10). Auto-update moves the fleet
  across the bridge within days; the hold is a merge-date convention (a note
  on the rename MR), not tooling. The stable channel needs no separate
  hold: it publishes from `stable` only via promotion, which already lags
  master.
- Sequencing with the file-association work item (launcher#13): #13 touches
  the same packaging files (Info.plist, NSIS, desktop files) and lands
  after phase 2, building on the renamed layout.

## Decisions (my calls, flag anything you disagree with)

- Keep all executable file names (installed, inside archives) unchanged:
  users never see them, and every one of them is an update-compatibility
  anchor. The macOS bundle directory is the one exception users do see.
- macOS rename-on-apply: the updater renames the installed bundle to the
  staged bundle's name (maintainer decision 2026-12-10). Accepted
  consequence: existing macOS users' Dock tiles, Finder sidebar items and
  aliases reference the old bundle path and dangle until they re-drag the
  app (one time, at the first update after the rename).
- Keep the CMS internal labels forever; they are contract, and the download
  pages already render launcher-free display labels.
- New bundle IDs as above; the old IDs die with the old bundle names.
  No settings are keyed by bundle ID (config lives in the data dirs).
- No data-directory migration.

## Risks

- Users who skipped the bridge release prompt: their next update apply fails
  with the visible update-failed screen until they reinstall manually. The
  prompt's Skip list resets for every newer version, and the 2-week dwell
  (Sequencing) bounds this window.
- The CMS phase 0 must deploy before the phase 2 artifacts publish;
  otherwise the renamed artifacts vanish from the CMS listing until it
  catches up. Mitigation: the phase 2 launcher pipeline and the CMS deploy
  are coordinated; the CMS change is backward compatible and can ship any
  time before phase 2.
- Rename-on-apply leaves existing macOS Dock tiles and Finder aliases
  dangling at the old bundle path until the user re-drags the app. Accepted
  (maintainer decision 2026-12-10): one-time, and the alternative (keeping
  the old install path forever) would defeat the rename on the most visible
  surface.

## What's left to the builder

- Exact glob semantics for `staged_source` (exactly one `*.app` directory;
  error surface when zero or several).
- Whether the phase 1 child rename also normalizes the aside'd old bundle's
  deletion timing (it must not leave two bundles behind on failure).
- Test placement for the bridge glob and the CMS family matching.
