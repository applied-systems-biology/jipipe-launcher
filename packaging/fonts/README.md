# Launcher fonts

- `Ubuntu-VariableFont.ttf` — the UI font, registered as the primary
  Proportional family (`ubuntu-variable`). This is the upstream Ubuntu
  variable font (`Ubuntu[wdth,wght].ttf` from the `fonts-ubuntu` package);
  its **default instance is Regular (400)**.

  Why bundled: egui ships only *Ubuntu-Light* (weight 300). At the JIPipe
  font sizes (11/12/16 px) its hairline stems rasterize to faint gray —
  read as "broken antialiasing/subpixel hinting" (user feedback, work item
  #6). Regular weight fixes the stroke darkness; the family stays visually
  identical to the mockups.

  License: Ubuntu Font Licence 1.0 (see
  <https://ubuntu.com/legal/font-licence>) — redistributable with the
  launcher.
