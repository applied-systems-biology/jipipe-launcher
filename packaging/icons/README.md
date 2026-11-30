# Launcher icons

Bundled from the JIPipe icon resources (user decision, work item #6):
`jipipe-core/src/main/resources/org/hkijena/jipipe/icons/{light,dark}/icons-{16,24}/actions/`.

## Sizes (no scaling at draw time)

- **16 px** (`light-16/`, `dark-16/`) — **buttons** (the button height is sized
  for a 16 px icon).
- **24 px** (`light-24/`, `dark-24/`) — **info/list rows** (the update prompt's
  version rows).

## Icons

| File | Used for |
|---|---|
| `circle-info.png` | info row ("The current version is …") |
| `download.png` | download row / Update button (circled down arrow) |
| `search.png` | changelog row (magnifier) |
| `close-tab.png` | Cancel button (gray ×; 16 px only — no 24 px variant ships in JIPipe) |
| `gear.png` | Skip button |
| `reload.png` | Error screen Retry button |

`light-*` pairs with the JIPipe Light palette, `dark-*` with JIPipe Dark
(JIPipe itself switches icon tone per theme the same way).
