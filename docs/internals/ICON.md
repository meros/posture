# The icon

A tile that has tipped over by 15°. The column in it stays upright, whatever it stands on: a straight back.
The rest is glass.

[Poise](https://github.com/meros/poise) has the same tile, leaning the other way: what it holds stays level, like water. Side by side the two lean towards each
other, and each works alone.

| File | For |
|---|---|
| `dist/icons/posture.svg` | The icon in colour, installed as `posture` in `hicolor/scalable/apps` |
| `dist/icons/posture-symbolic.svg` | One colour, which follows the text, installed as `posture-symbolic` in `hicolor/symbolic/apps` |
| `docs/assets/icon-dark.svg` | A lighter tile, for a dark page such as the README in dark mode |
| `docs/assets/social-preview.png` | 1280 × 640, for GitHub's settings page: General, Social preview |

Posture's own notifications and the System page of its settings show it. `dist/dev.posture.panel.desktop` gives
it to Posture's windows, and is hidden from launchers.

## Drawing it

All on a grid of 64, where 16 px on screen is a quarter of it.

- **Tile:** 54 wide, corners of 14, turned 15° to the right around its centre. It reaches 2.3 from the edge.
- **Rim:** 6 wide. The glass inside has corners of 14 − 6 = 8, so that they are concentric with the tile's.
  Its other corners have a radius of 2.
- **Column:** from 24 to 40, a quarter of the width, so its edges fall between two pixels at every size that
  is a multiple of 16.
- **Light** comes from above, whatever the tile does.

| Colour | Top | Bottom |
|---|---|---|
| Tile | `#e8b040` | `#b8760f` |
| Tile, dark page | `#f2c258` | `#cc8a20` |
| Glass | `#fdf8ea` | `#f1e4c4` |

The symbolic file is the same drawing at a quarter of the size, on a grid of 16.

## Using it

Leave 8 of the 64 free on each side, an eighth of the width. Do not turn it, since the lean is the
point, and below 16 px use the name instead. On a background close to the tile's colour, use the symbolic
one.

The icon was drawn for this project and has the repository's [MIT licence](../../LICENSE).
