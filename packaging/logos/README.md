# Launcher logos

All files come from the JIPipe logo set (`~/Dokumente/Logos/`, v3 branding).

## Header lockups (with the wordmark baked in)

Drawn by the header at a 100 px height at each asset's native aspect ratio,
tone-matched to the theme. The wordmark is part of the PNG — the code never
retypes it.

- `jipipe-v3.png` — light-theme header lockup (1024×291).
- `jipipe-v3-dark.png` — dark-theme header lockup (923×253; slightly
  different proportions than the light one).
- `jipipe-v3-volvox-svg.png` — **JIPipe Volvox** header lockup, light
  (1920×546). Bundled ahead of work item #3; unused by code until #3 swaps
  the header asset (an asset change only).
- `jipipe-v3-volvox-svg-dark.png` — Volvox header lockup, dark (1731×474).

## Window icons (square marks)

Window icons follow the OS square convention — the header does *not* use
these.

- `jipipe-512-v3.png` — the current window icon (512×512).
- `jipipe-512-v3-volvox.png` — the future window icon of the Volvox variant
  (512×512), bundled ahead of work item #3.

The old AppImage icon (`../appimage/jipipe-launcher.png`) remains in use by
the packaging scripts and is kept as the pre-v3 fallback.
