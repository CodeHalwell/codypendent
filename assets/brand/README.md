# Codypendent identity

**Terminal Cat · Midnight** is the desktop default. The orange cat and its
terminal prompt sit on a dark navy tile. Midnight supplies the packaged app
icon, default sidebar mark and favicon. Users can also choose Ember, Petrol,
Cobalt, Lilac, Mint, Rose, Graphite or the original Fold.

## Artwork

- `terminal-cat/*.svg` contains the eight editable 1024 px square masters.
  Keep the paths and transparent outer margins aligned across palettes.
- `codypendent-icon-master.png` is the original, full-resolution Fold master.
  Keep this file lossless. Its gold, ivory and petrol planes come from the
  selected `codypendent-fold-concept.png` artwork.
- `codypendent-fold.svg` is the flat Fold symbol on transparent ground.
  `../../extensions/vscode/media/icon.svg` is its monochrome editor variant.

## Regenerate desktop assets

Use the desktop project's installed npm dependencies and put
`rsvg-convert` from librsvg on the path. From the repository root run

```sh
node apps/desktop/scripts/generate-icons.mjs
```

The script renders each SVG at 1024 px and uses the project's Tauri CLI
to generate the shipped sizes. A normal build uses the checked-in assets.

| Path relative to `apps/desktop` | Use |
| --- | --- |
| `src-tauri/icons/` | Packaged Midnight PNG sizes and macOS ICNS |
| `src-tauri/icons/variants/*.png` | 512 px native app icons |
| `public/icons/*.png` | 128 px in-app icons |
| `public/codypendent-mark.png` | 128 px default mark |
| `public/codypendent-favicon.png` | 32 px default favicon |
