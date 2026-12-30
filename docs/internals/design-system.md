# Design system

Every surface takes its colour, type, space, shape and motion from one set of tokens, and its
widgets from one set of components. This page defines both, for anyone who changes how something
looks. The code and the lint cite its sections by number, so keep the numbering.

| Part | Where |
|---|---|
| the generator: inputs in, values out, no I/O and no GTK | `crates/tokens/src/` |
| the runtime that resolves the inputs and loads the stylesheet | `crates/ui/src/theme/` |
| the components | `crates/ui/src/ui/` and `crates/ui/data/css/components/` |
| the lint | `crates/ui/src/design_lint.rs` |

## 1. Principles

1. **The glass is the surface; nothing on it is glass.** One glass layer per surface. Tiles, rows,
   fields and menus inside a card are fills on it.
2. **Accent means "on", "selected" or "the primary action".** Nothing else has its colour, and a
   card has at most one primary action.
3. **Size and weight before colour.** The type scale carries the hierarchy, and colour stays free
   for state and status.
4. **Three levels of text.** `--fg` for names and values, `--fg-muted` for state, `--fg-faint` for
   metadata. Nothing in between.
5. **Status colour is for status.** Green means healthy, not decoration.
6. **Groups are set apart by fills and space, not lines.** Dividers belong inside lists.
7. **States are overlays of the content's own colour**, so they read the same over any backdrop and
   in either mode.
8. **A mode is a set of tokens and a tuning of the glass**, never a new shape.

## 2. Inputs

All tokens follow from a handful of inputs, set in the settings window under Look.

| Input | Values | Default |
|---|---|---|
| mode | `dark`, `light`, `auto` | `auto` |
| accent | `aqua`, `yellow`, `blue`, `purple`, `orange`, `red` | `aqua` |
| neutral | `gruvbox`, `slate`, `pure` | `gruvbox` |
| contrast | `standard`, `high` | `standard` |
| tint | `off`, `accents`, `full`, with the wallpaper's hues | `off` |

The Motion setting scales the durations (§3.8), and the wallpaper's brightness picks the ink of text
that stands on it (§3.3). `theme/inputs.rs` is the one place that resolves all of it into
`tokens::Inputs`, and `tokens::css` turns that into the stylesheet's variables. `POSTURE_MODE`
forces a mode.

**One process decides and the others follow.** The panel resolves the inputs, writes the result to
`$XDG_RUNTIME_DIR/posture/theme-<display>.json`, and only then sends the compositor its glass from
the same result. The lock screen, the polkit agent and the rest read that file and reload when it
changes (`theme::follow`), so text and glass agree. On the login screen the greeter decides, from
the system's settings file.

### 2.1 Auto mode follows the sun

`auto` is light once the sun is 3° above the horizon and dark once it is 3° below, and holds its
state in between, so it cannot flicker at dawn. The elevation is computed from the place set for day
and night (`theme/sun.rs`) and checked once a minute. The place is never guessed from the time zone;
without one, `auto` is dark.

A switch that the sun causes waits until the session is locked, or for ten minutes, so it seldom
happens in front of you. Choosing a mode yourself applies at once. The `daylight` settings can move
sunrise and sunset, or replace the sun with fixed times, and the night light follows the same day.

### 2.2 The wallpaper tint

With a tint, the hues come from the wallpaper. Only the hues: a colour's **lightness** is what its
contrast is made of, so every rule keeps it. Where a hue does not fit in sRGB, chroma gives way.

The sampler (`theme/wallpaper.rs`) offers up to four colours from the image, at least 30° apart and
each covering at least 2 % of it, ranked by area and chroma. It runs once per wallpaper, off the
main thread, and caches one line that every process reads. Three hues are taken from the image:

| Hue | How it is picked |
|---|---|
| primary | the colour chosen in the Look pane, by default the first one offered |
| ground | the hue with the most of the image within ±15°, if that is at least 20 %; otherwise the first one offered |
| secondary | the best other colour at least 45° from the primary, if there is one |

`crates/tokens/src/tint.rs` applies them:

| Family | What the tint does | Why |
|---|---|---|
| accent | every step takes the primary's hue | the accent setting keeps deciding how strong the colour is |
| categorical | all six turn by one angle: the first onto the primary, then at most 15° more towards the secondary | they stay as far apart as they were. Most wallpapers hold few hues, and six colours picked from one would collapse into a band |
| status | each turns at most 12° towards the nearest hue | red stays red |
| neutral | only with `full`: takes the ground's hue at a chroma of 0.010 to 0.025 | a cast and not a colour. A blue sky with a red boat gives blue-grey glass and a red accent |

A wallpaper without a usable colour leaves the tint off, and `off` is exactly the untinted set.

### 2.3 A change of inputs fades

A new mode, tint, wallpaper or accent fades in over `--motion-page`. The first stylesheet a process
loads never fades, nothing fades while the process has no window on screen, and with Motion off, or
GTK's reduced motion, the change is instant.

- **Layer surfaces cross-fade as pictures** (`theme/crossfade.rs`). The stylesheet changes once, at
  the start, and each window draws a blend from its last frame to its live content. Everything fades
  together, Cairo drawing included.
- **A process with any other window fades its tokens** (`theme/fade.rs`). The main provider gets the
  new stylesheet at once. A second provider above it holds only the colours that changed and steps
  them through OKLCH. Each step restyles every widget, so a step slower than 25 ms is followed by a
  frame without one, which leaves that frame free for input.
- **The glass** (`glass_fade.rs`) walks from the old material to the new one on the same curve, with
  a push every 8 ms from a thread of its own, so a slow GTK frame does not make it stutter. All
  pushes go through that thread in order, so the last value sent is the last value set. The tone
  fades by its strength and not by its number (§4).

## 3. Tokens

There are three tiers, all CSS custom properties on `:root`. **Rules in `crates/ui/data/css/` use
the semantic tier only.** Primitives are private to the generated file, and component tokens exist
only where no semantic token has the value (§3.9). Rust never reads the variables back; the values
it needs come from the same generator (`crate::tokens`).

### 3.1 Primitives: two scales of twelve steps

`--neutral-1` to `--neutral-12` and `--accent-1` to `--accent-12`, generated in OKLCH. **Each step
keeps its job in both modes**, so a rule written against a step is right in light and dark alike.

| Steps | Job |
|---|---|
| 1–2 | ground |
| 3–5 | component fills: rest, hover, pressed |
| 6–8 | lines: subtle, interactive, focus |
| 9–10 | solid: the accent itself, and its hover |
| 11–12 | text: secondary, primary |

**Neutral** has three anchors per mode:

| Neutral | dark 1 / 3 / 12 | light 1 / 3 / 12 |
|---|---|---|
| gruvbox | `#1d2021` / `#32302f` / `#ebdbb2` | `#f8f7f4` / `#ebe9e4` / `#282624` |
| slate | `#15181c` / `#262b31` / `#e3e8ee` | `#f7f9fb` / `#e6ebf0` / `#1f252b` |
| pure | `#141414` / `#262626` / `#ebebeb` | `#fafafa` / `#e8e8e8` / `#1f1f1f` |

Step 2 is halfway between 1 and 3. Steps 4 to 11 take their lightness at `0.05 0.10 0.17 0.26 0.40
0.52 0.66 0.83` of the way from 3 to 12; chroma and hue run linearly. Gruvbox's light anchors keep
its hue at a fraction of its chroma, because its own cream reads as yellowed paper when it is glass.

**Accent** is a pair, and step 9 is the pair's colour:

| | aqua | yellow | blue | purple | orange | red |
|---|---|---|---|---|---|---|
| dark | `#689d6a` | `#d79921` | `#458588` | `#b16286` | `#d65d0e` | `#cc241d` |
| light | `#427b58` | `#b57614` | `#076678` | `#8f3f71` | `#af3a03` | `#9d0006` |

Steps below 9 take the pair's hue, the neutral scale's lightness, and a chroma capped at
`0.02 + 0.012 × (step − 1)`. Step 10 is step 9 moved 0.05 in lightness, lighter in dark mode and
darker in light. Steps 11 and 12 have a lightness of 0.84 and 0.95 in dark mode, 0.42 and 0.30 in
light, with chroma capped at 0.10 and 0.05.

**On-accent** is white or the mode's ink, whichever reads better on step 9. If neither reaches Lc
60, `--accent-bg` drops to step 8.

**Status** is a fixed set per mode. Text on a status fill is white in both.

| | dark text / fill | light text / fill |
|---|---|---|
| success | `#8ec07c` / `#689d6a` | `#427b58` / `#427b58` |
| warning | `#fabd2f` / `#b57614` | `#9a5b04` / `#b57614` |
| danger | `#fb6a5a` / `#cc241d` | `#9d0006` / `#cc241d` |

**Categorical** colours mark identity and nothing else: the app a notification
came from. The text tone is then lifted to a lightness of at least 0.80 in dark mode,
or lowered to at most 0.50 in light.

| Slot | dark text / fill | light text / fill |
|---|---|---|
| 1 aqua | `#8ec07c` / `#689d6a` | `#427b58` / `#427b58` |
| 2 yellow | `#fabd2f` / `#b57614` | `#a06a0e` / `#b57614` |
| 3 blue | `#83a598` / `#458588` | `#076678` / `#076678` |
| 4 purple | `#d3869b` / `#b16286` | `#8f3f71` / `#8f3f71` |
| 5 green | `#b8bb26` / `#79740e` | `#6a6608` / `#79740e` |
| 6 orange | `#fe8019` / `#af3a03` | `#af3a03` / `#af3a03` |

### 3.2 The semantic tier

These are the only colour names a rule may use. Where two values are given, the second is for high
contrast.

| Token | Value | Use |
|---|---|---|
| `--surface-key` | `#32302f` at 0.50 | what a glass card paints so that the compositor finds its shape (§4). Never seen. Without glass: `--neutral-4`, opaque, or frosted `--neutral-1` at 0.82 |
| `--card-edge` | transparent | a card's 1 px border. Without glass: `--border-strong` |
| `--surface-raised` | `--neutral-4` | a surface with no glass behind it |
| `--scrim` | black at 0.20 in dark mode, nothing in light | the ground of a well and of an editor's canvas |
| `--fg` | `--neutral-12` | names, values, whatever is read first |
| `--fg-muted` | that at 84 / 88 %, light 92 / 88 % | state, secondary text |
| `--fg-faint` | that at 67 / 72 %, light 80 / 72 % | metadata, captions, placeholders |
| `--fg-disabled` | that at 40 / 45 % | text of a control that cannot be used |
| `--fill-1` | `currentColor` at 6 % | sections, fields and menus inside a card |
| `--fill-2` | `currentColor` at 10 % | controls at rest, selected rows |
| `--fill-3` | `currentColor` at 16 % | tracks, strong fills |
| `--fill-disabled` | `--neutral-12` at 8 / 16 %, light 10 / 16 % | the box of a control that cannot be used. Not `currentColor`, or the box would grey with its label |
| `--border-subtle` | `--neutral-12` at 8 / 16 %, light 10 / 16 % | card edges, dividers in lists |
| `--border-strong` | `--neutral-12` at 16 / 30 %, light 20 / 30 % | focused fields, outlined controls |
| `--focus-ring` | `--accent-11` at 70 % | keyboard focus |
| `--accent-bg` | `--accent-9`, or `--accent-8` (§3.1) | on, selected, the primary action, a slider's fill |
| `--accent-bg-hover` | `--accent-10` | its hover, where an overlay would muddy it |
| `--on-accent` | white or the mode's ink | text and icons on `--accent-bg` |
| `--accent` | `--accent-11` | accent text, 15 px bold and larger only |
| `--accent-tint` | `--accent-9` at 16 % | a quiet accent ground |

Status has `--success`, `--warning` and `--danger` for text and dots, the same names with `-bg` for
fills and with `-tint` for a quiet ground (the fill at 16 %), and `--on-status` for text on a fill.
Categorical colours are `--cat-1` to `--cat-6`, with `-bg`, and `-tint` at 30 %.

### 3.3 States, and text on wallpaper

One model serves every interactive widget. The overlay is a `background-image` over whatever
`background-color` the widget has, so one rule works on a fill, on the accent and on nothing.

| State | Treatment |
|---|---|
| hover | `--state-hover`, `currentColor` at 7 % |
| pressed | `--state-pressed`, `currentColor` at 16 % |
| selected | `--fill-2` or `--state-selected` (10 %); `--accent-bg` where selection is the point, as in a chip |
| focus | a 2 px outline in `--focus-ring`, offset 2 px |
| disabled | label `--fg-disabled`, box `--fill-disabled`, no overlay. A flat button keeps no box |
| disabled, but on | the control at half strength. A value that cannot be changed is still a value, so a toggle keeps its accent, and a switch or a slider fades whole |

Transitions name the real properties (`background-color`, `background-image`, `color`,
`outline-color`), since GTK cannot animate a custom property.

**Text on wallpaper** has no card behind it, so its tone follows the image and not the mode
(`crates/tokens/src/backdrop.rs`). The wallpaper sampler measures brightness on a 4 × 4 grid, and
the middle cells, where such text sits, decide:

- `--fg-on-wallpaper` is white or `#1d2021`, and `--halo-on-wallpaper` is the opposite, in four
  tight layers.
- The pair that reaches Lc 75 with the lightest halo wins, light ink first at a tie. A bright and
  busy image allows no more than 68.
- A layer is 0.20 to 0.50 opaque. When ink and mode disagree it is 0.05 to 0.105, because a
  denser halo would pass the compositor's threshold and be drawn as glass. The targets are lower
  there: 69 over a calm bright image in dark mode, 61 (calm) and 47 (busy) in light.
- Without a sample, the ink is white with the lightest halo.

**The lock's clock stands on a shade** (`ui::on_shade`): a black oval that fades to nothing, 0.13 at
its centre, with light ink and one wide text shadow at 0.12. A tight halo drew an outline around
every large glyph, and a glass plate read as a second card. Whatever on the lock is not a card has
to stay under 0.28, where the glass begins, and a test holds the shade and the shadow together to
that.

### 3.4 Type

| Token | Size | Weight | Use |
|---|---|---|---|
| `--type-hero` | 136 | 500 | the lock screen's clock, and nothing else |
| `--type-display` | 36 | 700 | the OSD's icon, a big number on a card |
| `--type-display-sm` | 28 | 700 | a greeting, a big number on a card |
| `--type-title` | 18 | 600 | a card's title; at 400, what you type in the launcher |
| `--type-title-sm` | 15 | 600 | a section's name |
| `--type-body` | 13 | 400 | rows, fields, running text; at 600, a tile's name |
| `--type-label` | 12 | 400, 600 | state lines, chips, buttons in dense places |
| `--type-caption` | 11 | 400 | metadata, timestamps, footnotes |

Sizes are in px. The weights are `--w-light` 300, `--w-regular` 400, `--w-medium` 500, `--w-strong`
600 and `--w-heavy` 700.

`--font` is Ubuntu Sans. `--font-display` puts the variable font first, so that display weights
render as drawn, and `--mono` is JetBrains Mono, for keys and code. Numbers that change in place use
tabular figures.

### 3.5 Space

A grid of 4 px with one half step. `tokens::space(n)` gives Rust the same values.

| Token | px | Use |
|---|---|---|
| `--space-1` | 2 | hairline gaps: a badge's padding, an icon and its dot |
| `--space-2` | 4 | inside a chip, between a label and its value |
| `--space-3` | 8 | between siblings in a row; a row's vertical padding |
| `--space-4` | 12 | a row's horizontal padding; between rows in a group |
| `--space-5` | 16 | a card's padding; between groups |
| `--space-6` | 24 | between sections of a large card |
| `--space-7` | 32 | around the content of a large surface |

### 3.6 Shape

**Corners are concentric.** A rounded thing inside a rounded thing has the outer radius less the
inset between their edges, borders included:

    R_inner = R_outer − inset

Corners that miss this look wrong without the eye being able to say why. So the radii are derived
from the insets, and the test `the_radius_ladder_is_concentric` holds them to it.

| Token | px | Derived as | Use |
|---|---|---|---|
| `--radius-pill` | 999 | half the height | every control: buttons, fields, chips, switches, sliders |
| `--radius-card` | 33 | tile + 12 gutter + 1 border | floating and solid cards |
| `--radius-tile` | 20 | `--row-height` / 2 | rows, tiles, groups, wells, menus; whatever sits in a card's corner |
| `--radius-thin` | 19 | `--bar-height` / 2 | thin glass: the bar, the OSD, the lock's capsules |
| `--radius-nested` | 16 | tile − `--space-2` | a fill inside a tile: a menu's items, a row in a section |
| `--radius-mark` | 6 | nests in nothing | a check box, a keycap, a swatch |

What follows from it:

- **A card has one gutter.** What sits in its corners stands `--space-4` in from the inner edge. A
  card may pad more where no fill reaches a corner, never less; a compact card saves space
  elsewhere.
- **A control in a card's corner is 40 px tall** (`Size::Large`), the settings' search field among
  them. A smaller one stands further in, at the card's radius less its own.
- **A control inside a tile is 32 px tall**, twice `--radius-nested`, one `--space-2` in from the
  tile's edge.
- **A drawing or a grid that ends a group** has `--radius-nested` at its own outer corners, whatever
  its pieces have between them. In the settings a test measures what stands in every group's corners
  (`what_stands_in_a_groups_corner_is_concentric_with_it`).
- **A scroll bar stands in the gutter**, not between the rows and it, where it would push the rows'
  corners out of line.
- **A rim that must take no room** is an inset `box-shadow` and not a border.

### 3.7 Elevation

Glass needs no shadow: its rim and refraction are its elevation. `--shadow-solid`,
`0 8px 32px rgb(0 0 0 / 0.45)`, is for a popup that has no glass behind it.

### 3.8 Motion

You pick a motion by what it means on screen, and the duration and curve follow. Two things that
mean the same move the same way on every surface.

| Token | ms | Curve | Means |
|---|---|---|---|
| `--motion-state` | 150 | standard | a control changes state: hover, press, colour, a check |
| `--motion-expand` | 200 | standard | something opens or closes in place: a section, a switch's knob |
| `--motion-enter` | 300 | decelerate | something arrives: a card, a notification, a new row |
| `--motion-exit` | 200 | accelerate | something leaves |
| `--motion-move` | 300 | standard | something on screen moves to where it belongs: a reflow, a reorder |
| `--motion-travel` | 400 | standard | a whole surface crosses a distance |
| `--motion-page` | 500 | standard | the whole screen changes: another user, another mode |

Each token holds a duration and a curve, for `transition` and `animation`. The raw `--dur-*` and
`--ease-*` are for a transition that lists several properties with one meaning. The Motion setting
(full, reduced, off) scales the durations when the tokens are generated, so no rule has to know
about it.

- Locking is an enter and unlocking an exit, not a page: the lock has to be up before a suspend, and
  waiting to get back to work is dead time.
- A control's change of colour is `state`, even when it accompanies a move.
- Attention loops alone name their own period, and only in a repeating `@keyframes`.
- A page inside a card switches in one frame, and its content settles 8 px: from below going
  forward, from above going back (`SlideBin::slide_to_with`). A cross-fade would fade the fills of
  everything that both pages share.

The curves and the reasons are in [MOTION.md](MOTION.md).

### 3.9 Component tokens

| Token | Value | Use |
|---|---|---|
| `--control-height` | 32 px | buttons, segmented controls |
| `--control-height-small` | 24 px | buttons in dense places |
| `--field-height` | 32 px | text fields |
| `--chip-height` | 26 px | chips |
| `--menu-item-height` | 32 px | menu items |
| `--row-height` | 40 px | list rows |
| `--row-height-dense` | 32 px | rows in a long column: settings, the prefix list |
| `--tile-height` | 52 px | tiles, and every control on the panel's deck beside them |
| `--track-height` | 6 px | slider and progress tracks |
| `--bar-height` | 38 px | the bar |
| `--knob` | dark `--neutral-12`, light white | the knob of a slider or a switch |
| `--on-accent-muted` | `--on-accent` at 80 % | the second line on an accent fill |
| `--fg-on-wallpaper`, `--halo-on-wallpaper` | from the wallpaper (§3.3) | text on bare wallpaper |

## 4. Glass and the modes

The compositor draws the glass. For each pixel it refracts and frosts the backdrop, changes its
tone, mixes in the body's fill, and then draws the client's content and the rim.

**A card paints `--surface-key` in both modes**, only so that the compositor can see its shape;
those pixels are dropped. What the eye sees is the material. A change of mode therefore leaves the
shapes alone and changes the tokens and these values (`crates/tokens/src/material.rs`; high contrast
in brackets):

| Value | dark | light | What it does |
|---|---|---|---|
| `photochromic` | 0.89 (0.25) | −2.0 (−3.0) | the tone: positive folds bright backdrops down, negative folds dark ones up |
| `fill_color` | `--neutral-3` | white | the colour of the body |
| `fill_alpha` | 0 (0.72) | 0 (0.72) | how much body there is |
| `absorb` | 0 (1.0) | 0 (0.20) | how much light the body takes |
| `frost` | 0.35 (0.5) | 0.35 (0.5) | how far the backdrop is blurred |

At standard contrast the glass is clear and the tone alone makes text readable. A veil strong enough
to do the same washes every backdrop towards one grey. High contrast does use a dense veil, because
there readability outranks the picture behind.

The tone works on lightness and keeps the hue. White behind dark glass lands at a lightness of
`p / (1 + p)`, and black behind light glass at `−p / (1 − p)`. Since a small positive number is
the *strongest* effect, a fade moves the strength `1/p` in dark mode and `−p` in light.

The Glass tab in settings adjusts the material relative to the mode, so a setting means the same in
both:

- **Clarity** (−1 to +1) scales the fill by up to half, or the tone where there is no fill. If the
  text would miss its contrast (§5), the tone is strengthened again, to at most 0.15 in dark mode
  and −4.0 in light, and the fill returns towards the mode's own. The text always wins.
- **Frost** multiplies the mode's frost.
- Profile, refraction, dispersion, highlight and bevel are one material in both modes.

Poise draws some things itself: pins, the labels of its overview and its switcher, notices. Where it has
the feature `part_styles`, Posture sends it a style for them (`crates/ui/src/theme/parts.rs`), at start,
whenever the look changes and after a reload. Their cards have the radius, the gutter and the glass
(`posture-part`) of ours; labels are capsules of the raised surface. Labels have no glass, because they
stand beside live pictures. What a part says, and where, stays Poise's.

A compositor without glass gets `--neutral-4` cards with a `--border-strong` edge. One that takes
`layer_effects` without sending a list of features, which is SwayFX, can still blur what is behind a
card. Posture turns that on for the surfaces that would have glass, and the cards paint `--neutral-1` at
0.82 (`tokens::solid_paint`). That share is the most that text allows over a white and a black window,
which `crates/tokens/src/contrast.rs` tests. High contrast keeps the opaque card. A system can change
the shipped material in `/etc/posture/glass.json` (`programs.posture.glass`), and Posture still sets up
the compositor. A file that also has the `surfaces` table says that the compositor's own config sets
up the glass; Posture then compares that table with its own on load and reports where they differ
(`glass::System::drift`).

## 5. Contrast

Every text token has to reach these APCA Lc values, computed through the glass over a black and a
grey backdrop. Over a pure white page 15 less is allowed at standard contrast, and 5 less at high.

| Token | Target | dark, standard | light, standard |
|---|---|---|---|
| `--fg` | 75 | 75 | 40 |
| `--fg-muted` | 60 | 60 | 38 |
| `--fg-faint` | 45 | 43 | 34 |
| `--accent` | 60 | 60 | 27 |
| `--cat-1` to `--cat-6` | 45 | 45 | 16 |
| `--on-accent`, `--on-status` on their fills | 60 | 60 | 60 |

High contrast holds the full target in both modes. Light glass at standard contrast is held to less
by choice. Dark text reaches Lc 75 only where the glass brightens everything behind it, black
included, and brightening a dark backdrop that far erases it. Those numbers are the worst case, over
black; over anything lighter the text reads better.

`tokens::material::targets` has the table. The tests in `crates/tokens/src/apca.rs` try every
combination of mode, accent, neutral and contrast, untinted and under both tints at every 5° of
wallpaper hue. A set that fails does not ship.

Where Posture decides the ground, text also has a contrast of at least 4.5:1, as WCAG counts it, and a
sign 3:1 (`tokens::contrast`). That is opaque cards, high contrast, and what the compositor draws in
these colours: titles, labels, keys, notices, pins, and sway's title bars. `contrast::reach` makes a colour
lighter or darker by as much as it takes. The status colours, the accent under a title and the red
of an urgent title go through it. `crates/ui/src/theme/law.rs` reads the commands that are sent and checks
every pair. It also checks that every way from one look to another ends as a fresh start in it.

A placeholder is painted at full opacity in `--fg-faint`; on `--fill-1` it may fall 1 Lc short.

## 6. Components

Each component has a module in `crates/ui/src/ui/`, a stylesheet of the same name in
`crates/ui/data/css/components/`, and its own classes, listed on the stylesheet's `owns:` line. The
API has three shapes:

1. **A noun builds and returns:** `ui::button(label, kind)`, `ui::badge(text, tone)`.
2. **`ui::<component>::adopt(&w, ..)` styles a widget you had to build yourself**, or one GTK
   builds.
3. **`ui::set_<state>(&w, value)` changes state at runtime.** A state is a typed value and never a
   class name.

| Module | Build | Adopt and state |
|---|---|---|
| `surface` | | `surface::adopt`, `window::adopt`, `canvas::adopt` |
| `text` | `text(s, Text, Tone)`, `heading`, `overline` | `glyph::adopt`, `on_wallpaper::adopt`, `on_shade::adopt`, `set_text_style`, `set_tone`, `set_weight`, `set_numeric`, `set_mono` |
| `layout` | `vbox(n)`, `hbox(n)`, `separator`, `pill_group`, `toolbar`, `pad(&w, n)` | |
| `card` | `group(n)`, `well()` | `card::adopt(&w, Card)`: `Floating`, `Thin`, `FlushTop`, `Solid`; `set_card_tint`, `set_success` |
| `button` | `button(label, Kind)`, `button_with(Face, Kind, Size)`, `toggle_button`, `reset_button(name, tooltip)`, `arm(&b, question, act)` | `button::adopt`, `set_button_kind`, `set_armed` |
| `chip` | `chip(Face)`, `toggle_chip`, `badge`, `tag`, `key`, `status` | `set_status`, `set_handoff` |
| `row` | `row(icon, title, subtitle)`, `row_button`, `list`, `list_row` | `set_selected`, `set_instant`, `set_busy` |
| `expander` | `section(icon, title, summary)`, `disclosure` | `set_open`, `Section::show_as_page` |
| `tile` | `tile_toggle`, `tile_split` | `set_tile_status`, `set_loading` |
| `slider` | `slider_row`, `switch`, `switch_row` | `slider::adopt(&s, Density, Arrows)`, `set_over_range` |
| `field` | `field(label, &input)`, `text_area`, `dropdown`, `auth_input` | `entry::adopt(&e, FieldSize)`, `dropdown::adopt`, `set_field_state` |
| `menu`, `popover` | `menu`, `menu_item`, `popover(&child, position)` | |
| `progress` | `progress(fraction)` | `progress::adopt`, `set_progress_status` |
| `bar` | `segmented`, `bar_divider`, `dot`, `mark`, `window_mark(&face)`, `window_tile`, `rail` | `segment::adopt`, `hazard::adopt`, `mark::adopt`, `meter::adopt`, `WindowMark::set(on_screen, Corner)`, `set_category`, `set_selection` |
| `media` | `thumb`, `icon_well`, `pick_thumb`, `swatch` | `thumb::adopt`, `choice_grid::adopt`, `placeholder::adopt`, `lifted::adopt` |
| `face`, `avatar` | `face_pill(size)`, `avatar(..)` | `set_face_state`, `set_avatar_active` |
| `motion` | `revealer(transition, motion)`, `page_stack(transition, motion)` | `set_breathing`, `shake`, `highlight` |
| `helm` | the cards of the panel's phases | |

Four behaviours worth knowing:

- **An action that throws something away asks first.** `ui::arm` turns the first press into the
  question. A second press within 3 s acts, and Esc takes the question back.
- **A value that is not the default shows its way back**: `ui::reset_button` after its name, a glyph in
  `--fg-muted`. Never a dot and never the accent, which both read as "on" (§1.2).
- **A split tile's body toggles and its chevron opens the detail**, never the other way round.
- **What GTK builds by itself** (windows, scroll bars, a popover menu's buttons) is styled in
  `components/gtk.css`, last in the cascade.

`ui::icons` has the glyphs. Code that draws with Cairo takes its colours from `theme::paint()`.

### 6.1 Surfaces

Every layer surface is a `shell::Surface` (`crates/ui/src/shell/`): the window, its root, the glass
card, and the `anim::Reveal` that fades them.

```rust
let surface = Surface::builder(app, Namespace::Osd)
    .monitor(Some(&monitor))       // None: the compositor picks
    .anchor(&[Edge::Bottom])       // .fill() for all four
    .margin(Edge::Bottom, 72)
    .card(ui::Card::Thin)          // or .no_card() for a stage
    .build();                      // .slide(axis, px) for a settle
surface.set_content(&content);
surface.show();
```

- **`.no_card()`** is for a full-screen stage that draws its own ground, and for a surface with
  nothing to fade. It maps and unmaps outright.
- **Dropping it is its teardown.** The last handle releases the alpha handle and then destroys the
  window; the other order is a fatal protocol error. Dismiss a surface with `hide()` and drop it
  from `connect_hidden`.
- **One per output** is `shell::PerMonitor<T>`, which follows screens as they come and go.
- **A click outside the card** is `connect_backdrop_click`, a hit test. A gesture that claims the
  click can starve the controls inside the card.
- **The lock and the greeter** are not `Surface`s: they fade their own way
  ([LOCK_TRANSITION.md](LOCK_TRANSITION.md)). Annotate is an ordinary window on `ui::window`.

A namespace is a `shell::Namespace` and never a string, because the compositor's glass and the
settings address a surface by it. A new surface adds a variant and states its glass in
`Namespace::glass()`.

| Glass | Namespaces |
|---|---|
| panel | `Panel`, `Launcher`, `Notification`, `Pin`, `WindowPicker`, `Polkit`, `Report`, `Keybinds` |
| thin | `Bar`, `Osd`, `FaceCue`, `Label` |
| lock | `SessionLock`: the lock's surfaces, which have no layer namespace |
| the greeter compositor's own | `Greeter` |
| none | `Screenshot`, `PinSpot`, `LockWarm`, `MotionProbe`, `WallpaperCurtain`, `HelmVeil` |

The strings are in `crates/ui/src/shell/namespace.rs`; most are `posture-` and the name.

### 6.2 Layout rules

These hold on every surface. A surface that needs an exception writes it down in its file.

1. **One primary per surface:** the search field in the panel, the password on the lock. Everything
   else is secondary in size, weight or tone, never in colour.
2. **A row reads label, then value.** In settings the control stands at the row's far end at its
   natural width, so a column of controls lines up on both edges. Sliders and text fields fill the
   row.
3. **A column is read across in one glance.** Settings stops at 980 px, which leaves a pane of about
   720. Beyond that a label and its value drift apart.
4. **A grid has one height.** Every control on the panel's deck stands at `--tile-height`, and the
   card is 800 px wide.
5. **A result says its name first and its place second.** A setting in the launcher shows its name,
   with the pane and group in the end slot. A group named after its pane is said once.
6. **A list is scanned by its first column.** The prefix list puts the page in a fixed column and
   what you type beside it, quieter.

## 7. Enforcement

`design_lint.rs` runs with the tests. It reads every stylesheet with comments removed, and all Rust
outside the generator, the components and test code. A value that breaks a rule on purpose is listed
beside the rule with its reason; no file is excused.

### 7.1 Colours

| Rule | Refuses |
|---|---|
| `colour-literal` | hex, `rgb()`, `hsl()` and named colours |
| `colour-function` | `alpha()`, `shade()`, `mix()`, `lighter()`, `darker()`, `color-mix()` |
| `at-name` | `@name` colours and `@define-color` |

### 7.2 Tokens

| Rule | Refuses |
|---|---|
| `token` | a `var(--x)` that the generator does not emit, or a property defined outside it and `components/` |
| `primitive` | `--neutral-n` and `--accent-n` in a rule |

### 7.3 Scales

`font-size`, `font-weight`, `radius`, `space` and `motion` refuse a value off its scale (§3.4 to
§3.8). A looping animation may name its own period.

### 7.4 Components and surfaces

| Rule | Refuses |
|---|---|
| `surface-look` | colour, type, shape or state motion in a surface's own stylesheet |
| `component-scope` | a component's stylesheet that styles a class it does not own; a class owned twice or by nobody |

### 7.5 Rust

| Rule | Refuses |
|---|---|
| `rust-space` | a literal spacing or margin: use `ui::vbox(n)`, `ui::pad`, `tokens::space(n)` |
| `rust-colour` | a Cairo or `gdk::RGBA` colour made from numbers |
| `rust-class` | a class that no stylesheet styles |
| `rust-ui-class` | a `"ui-…"` string outside the components |
| `motion-bypass` | a duration set around `ui::revealer`, `ui::page_stack`, `anim::ms` and `anim::span` |
| `surface-on-window` | `ui::surface::adopt` or `ui::window::adopt` on a window; it goes on the root child |
| `layer-window` | a layer-shell window made outside `crates/ui/src/shell/` |
| `layer-namespace` | a namespace written as a string |
| `words` | "Helm", "greeter", "/proc", or an "output" that is a screen, in a text people read or a page in `docs/` |

A control says what it is to a screen reader. The rows that `posture_settings_kit::form`, `ui::field`
and `ui::switch_row` make do it by themselves. A row built by hand calls `ui::a11y::label` with the words
beside the control, or `ui::a11y::name` when there are none. Two tests walk every page of the settings
and of the panel, and fail for each control that can have the focus and has no name
(`everything_in_settings_has_a_name`, `everything_on_the_panels_pages_has_a_name`).

## 8. Looking at a change

- `posture --preview components.<page>`, with `controls`, `inputs`, `lists` or `tiles`, draws every
  component in every variant and state on one card, so a change is judged beside its siblings.
- `dev/render-all.sh capture DIR` renders every surface in both modes over two backdrops, and
  `dev/render-all.sh compare BEFORE AFTER` makes a sheet for each picture that changed. Use it for a
  change that should move no pixel.

[DEVELOPMENT.md](DEVELOPMENT.md#tools) has the rest of the tools.

## 9. Building or changing a surface

1. **Build with the components** (§6), with text on the type scale and spacing on the space scale.
2. **Keep the surface's own stylesheet to layout:** padding, margins, minimum sizes, alignment. When
   it needs a look that no component gives, add that to a component, or add a component.
3. **Pick tokens by their job**, with the table below.
4. **Render it in both modes** (§8), then run `dev/check.sh`.

| You are drawing | Token |
|---|---|
| a section, field or menu on a card | `--fill-1` |
| a control at rest, a selected row | `--fill-2` |
| a track, a strong fill | `--fill-3` |
| a solid ground with no glass behind it | `--surface-raised` |
| a divider in a list, a card's edge | `--border-subtle` |
| an outline that has to be seen | `--border-strong` |
| "on", or the primary action | `--accent-bg` with `--on-accent` |
| accent text or an icon | `--accent` from 15 px bold, otherwise `--fg` |
| hover and press | the state overlay (§3.3), never another fill |
| a warning or an error | `--warning`, `--danger`, with `-bg` or `-tint` for the ground |
| an app | `--cat-1` to `--cat-6` |
| a shadow under a glass card | none: the compositor would frost it |
