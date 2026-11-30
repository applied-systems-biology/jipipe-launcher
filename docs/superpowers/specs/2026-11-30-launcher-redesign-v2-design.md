# Launcher redesign v2 — update prompt, countdown, auto-update opt-out

**Date:** 2026-11-30
**Status:** Approved (decisions confirmed with Ruman Gerst in-session)
**Work item:** [RGerst/jipipe-launcher#6](https://asb-git.hki-jena.de/RGerst/jipipe-launcher/-/work_items/6)
**Design language:** [RGerst/figcraft-library-jipipe](https://asb-git.hki-jena.de/RGerst/figcraft-library-jipipe) (tokens + component spec)

## Intent

The launcher silently auto-updates JIPipe and itself and never asks. Work item #6
introduces an update prompt in JIPipe's design language: when a JIPipe snapshot
update is available, the launcher shows "A new update is available" with the
current/available versions, a changelog link, an auto-update checkbox, and a
5-second countdown that auto-starts the update unless the user cancels.

## Decisions (confirmed)

| Decision | Choice |
|---|---|
| Prompt scope | **JIPipe snapshot update only.** The launcher's own self-update stays fully automatic per the approved 2026-10-26 spec (tiny, invisible, never blocks the JIPipe flow). |
| First run (nothing installed) | **No prompt — auto-install** as today. A prompt about "updating" with nothing installed is wrong, and first run must stay zero-click for the target audience. |
| Update button style | **JIPipe primary button** (fill `parameter-action/highlighted` `#c4d6fb` light / `#212837` dark, radius 5, 1 px border in the fill color, black/white text by luminance, hover/pressed = fill × 0.7). Skip and Cancel are secondary (white fill, `border/default` stroke). The mockup renders all three neutral; the design language wins. |
| Countdown semantics | 5 s, runs only while the "Automatically update JIPipe" checkbox is on. Unchecking stops the countdown and persists `auto_update: false`; re-checking restarts it. After the user cancels a running download, the countdown stays disarmed for the rest of the session (no cancel loops). |
| Auto-update default | `auto_update: true` for existing configs (key absent → true), preserving today's behavior until the user opts out. |

## Behavior

- **Update available + installed version present** → `UpdateAvailable` prompt:
  - Header: JIPipe logo + "JIPipe" wordmark (variant subscript slot ready for #3, empty for now).
  - Heading: "A new update is available".
  - Info rows (icon + text): current version, available version, and — only when
    the API carries a changelog URL — "Read more about the update *here*" with a
    hyperlink.
  - Checkbox "Automatically update JIPipe" (persists immediately).
  - Buttons: **Cancel** (far left; close the launcher, no launch) — **Skip**
    (launch the installed version now, no update) — **Update (Ns)** (primary;
    starts the update immediately, or auto-starts at N = 0 while the checkbox is on).
- **Up to date / offline / error / downloading / extracting / launching states**
  keep their semantics, restyled into the shared chrome (header + footer).
- **Download cancel** returns to the prompt with the countdown disarmed
  (session-scoped); the checkbox itself is untouched.

## Preparation for #3

- `api.rs`: optional `changelogUrl` field on the CMS response →
  `SnapshotInfo.changelog_url` (absent on today's CMS → row hidden).
- `theme.rs` / new constants: product name ("JIPipe") and an optional variant
  name slot (None now; "Volvox" comes with #3) used by the wordmark, info rows
  and checkbox label.

## Design language compliance (figcraft-library-jipipe)

- Surfaces: window `#ebecf0` / `#26282b`; buttons white / `#1a1b1d` with
  `border/default` stroke, radius 5; primary per the table above.
- Text ramp: huge 16 (headings), large 14, normal 12 (body/buttons), small 11
  (footer/notes), tiny 10; link color `#67a5e0` / `#3459a3`.
- Checkbox accent = brand blue (`#65a4e3` family; egui `selection.bg_fill` =
  periwinkle `#a0bdf8`).
- Icons (ⓘ, download circle, search, ×, gear) are painted with egui
  primitives — **no new dependencies**.

## Constraints

- Window grows 480×320 → 520×420 (fixed, non-resizable as today) to fit the prompt.
- No new crates; no CI/packaging changes; worker/GUI message protocol extended,
  download phase extracted into `spawn_download_worker` so the check worker ends
  at the prompt.
- Existing behavior constraints from the 2026-10-26 spec stay binding
  (self-update never blocks; transient failure screen; pending-flag recovery).

## Out of scope

- Volvox branding itself (work item #3): name/logo stay standard JIPipe.
- Actual changelog content/URL from the CMS (the field is consumed once #3 ships it).
- Persisting "skip this version" (meaningless on a rolling snapshot channel —
  every snapshot is a new version).

## Left to the builder

- Exact egui widget composition for the painted icons, hyperlink and checkbox
  styling within egui 0.31.
- Test plan extension using the existing `render_shapes` headless harness
  (prompt content, changelog row presence, checkbox persistence, mockup state
  round-trip 9 → 10, countdown arithmetic).
