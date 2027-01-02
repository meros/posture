# The settings store

How a setting is stored, how a change reaches the code that uses it, and how to add one. For what
each setting does, see [SETTINGS.md](../SETTINGS.md).

- [Where the code is](#where-the-code-is)
- [Two files, one shape](#two-files-one-shape)
- [How an edit is saved](#how-an-edit-is-saved)
- [How an edit reaches its reader](#how-an-edit-reaches-its-reader)
- [Adding a setting](#adding-a-setting)
- [Panes](#panes)
- [The Displays pane](#the-displays-pane)
- [Search](#search)
- [Look at a pane without installing it](#look-at-a-pane-without-installing-it)

## Where the code is

| Path | What it holds |
|---|---|
| `crates/model/src/schema.rs`, `schema/` | The sections as types: defaults, clamping, get and set by dotted key |
| `crates/model/src/store.rs` | The files, the layers, and the shell's live copy |
| `crates/model/data/settings-defaults.json` | Every section at the program's defaults, generated from the types |
| `crates/app/src/settings_cli.rs` | `posture settings` |
| `crates/settings-kit/src/form.rs` | The rows and footers that panes are built from |
| `crates/settings-kit/src/search.rs` | The search index |
| `crates/settings/src/table.rs` | The list of panes: name, prefixes, search table, constructor |
| `crates/settings/src/panes/` | The panes |

## Two files, one shape

```
program defaults  <  /etc/posture/settings.json  <  ~/.config/posture/settings.json
(schema)             (the NixOS module)             (panes, posture settings, by hand)
```

A section in the user's file replaces the system's section whole, and an absent section means the
system's default. The user's file is therefore a record of what was changed, and a new account has
none. `Settings::idle()` and its siblings resolve the section in force.

Two sections have no system layer. The wallpaper's default is the `bg` line of the compositor's own
config, read back over IPC (`wallpaper::system_default`). `devices` holds a person's own names,
keyed by what follows the device: `net:<permanent MAC>`, `audio:<node.name>`,
`display:<make|model|serial>`, `input:<sway identifier>`.

Glass has its own file, `glass.json`. It overrides a material rather than a set of values, and its
undo covers the whole history of adjustments.

`store::system()` reads the system's file once per process. A key it does not know is logged as an
error, since that file is generated and should agree with `settings-defaults.json`. In the user's
file it is a warning. Either way the key is ignored.

## How an edit is saved

A pane edits through `store::edit::<Section>` and `store::reset::<Section>`. Both compare against the
system's default, so a section that is back at that default leaves the user's file. Where the
system's value differs from the program's, choosing the program's value is an override like any
other.

An edit updates the live copy and its observers at once, and the file 800 ms after the last edit, so
a slider drag is one write. `store::set_defer_save` holds the write back while the launcher previews a
setting.

A choice is never dropped by accident:

- The file is replaced whole, through a rename, so no reader meets half of it.
- A user file that exists and cannot be read or parsed is not the same as no file. The shell keeps what
  it has, `posture settings set` and `reset` refuse, and a save first moves the file to
  `settings.json.unreadable`.

`posture settings set` starts from the section in force, so the first `set` on a new account keeps the
other fields. A wrong key or type is an error and changes nothing. The command signals nobody:
readers follow the file.

## How an edit reaches its reader

In the shell's process, `store::watch` ties an observer to a widget, `store::watch_section` calls it
only when one section moved, and `store::follow_file` picks up edits from the command line or an
editor. Files are followed with inotify on the parent directory, because a rename is invisible to a
watch on the old file. Nothing polls.

The live copy is thread-local. On a worker thread `store::current()` answers with defaults instead of
failing, so read what a worker needs before you start it.

| Section | Read by | How it takes effect |
|---|---|---|
| `bar`, `pins` | The bar and the pins | Observers in the shell |
| `look` | Every process that draws | See [below](#look-and-tint) |
| `wallpaper` | The compositor | One `output * bg` command. `wallpaper::start` and `replay` repeat it when the shell starts and after a config reload, `posture settings apply` by hand; black in its place while the battery saver wants that |
| `daylight` | `theme::sun` | See [below](#day-night-and-the-night-light) |
| `battery_saver` | `ambient::saver` | See [below](#the-battery-saver) |
| `night_light` | `crates/ambient` | Holds the gamma tables over `zwlr_gamma_control_v1` |
| `alerts` | `crates/notifyd` | A popup reads its look when it is created and keeps it. See [below](#quiet) |
| `capture` | `crates/screenshot` | Read at the moment of the shot |
| `launcher` | `launcher::sources` | Read on every query |
| `keys` | The on-screen display | Read on every key press |
| `input` | `crates/devices` | See [below](#input) |
| `displays` | `crates/displays` | See [below](#display-profiles) |
| `elevate` | `posture polkit-agent` | Its own process. It follows the file and reads the section for every request |
| `network` | `posture polkit-agent` | It follows the file, and registers with NetworkManager or takes that back |
| `idle` | `posture idle` | See [below](#idle) |
| `storage` | `crates/app/src/disk.rs` | An observer in the shell |
| `startup` | `system::autostart` | Read once in a session, by its first shell. A change counts from the next login |

### Look and tint

Motion is read for each animation (`anim::duration`), in every process that animates.

The tint's hue is the one part of the look that is not a setting. Decoding a large wallpaper is too
slow for the lock screen's start, so only the shell samples it (`crates/ui/src/theme/wallpaper.rs`) and
writes the result to `$XDG_CACHE_HOME/posture/wallpaper-source`, a single line that every process can
read.

With `look.apps_follow`, the shell publishes the mode, accent, contrast and motion on screen to the
GNOME settings that the desktop portal serves (`crates/ui/src/theme/apps.rs`). GTK 3 apps ignore the
portal, so for them `gtk-theme` moves between the light and dark member of a theme family the module
knows. A worker reads each key and writes only what differs. Switched off, the keys stay as they were.

The same worker writes the terminals' colours (`look.colours_*`, `crates/ui/src/theme/terminals.rs`), one
file for each. The 16 ANSI colours are in `crates/tokens/src/terminal.rs`, where a test holds them to
their contrast. Another terminal is an entry in the table in `terminals.rs` with a template.

### Day, night and the night light

`theme::sun::daylight_now` reduces the `daylight` section to one number, the sun's elevation in
degrees, and both the automatic mode and the night light work from it. With `fixed_times` the
elevation is drawn from the clock: +3° when the day starts and −3° when the night does, moving 9° in
half an hour. Both readers keep the bands they have for the real sun. The computation is in UTC; the
time zone matters only for the times shown.

The night light warms linearly in mired from +3° (6500 K, and no gamma control held) to −6°, the end
of civil twilight (`night_k`). It asks once a minute and ramps over that minute, so twilight is one
continuous slide.

### The battery saver

`crates/ambient/src/saver.rs` decides from the section and the battery whether it saves now, and tells
the parts. It writes no other setting. Dark mode, stopped animations and opaque cards are a layer in
the theme's inputs (`theme::set_saver`), so every process gets them with the theme. Opaque cards also
turn off the glass behind the cards (`glass_fade::show`); the tab strip follows the look all the same. The wallpaper service observes `saver::saving`.

The brightness and the power profile belong to the computer, so `saver/levels.rs` keeps what they were
in a file under `$XDG_STATE_HOME/posture` until it has put them back. It puts back only what it set, and
waits while the idle manager has the screen dim.

### Quiet

Quiet hours are edge-triggered: entering the window turns Do Not Disturb on and leaving it turns it
off, so a manual change inside the window stands (`crates/notifyd/src/quiet.rs`).

Quiet by context (`crates/notifyd/src/context.rs`) listens to signals that push: the compositor's
state for full screen and mirrored outputs, PipeWire for screen casts and the camera, and the sound
server's recorders. Turning a switch off in the middle of a stretch ends the stretch and posts its
summary.

### Input

Every field is optional, and `null` is never sent, so the compositor's own `input` blocks stay in force
for it. An observer sends only what changed, since each xkb command compiles a keymap. A field that
returns to `null` costs a config reload, the only way to get the config's value back. The section is
applied again after a device is added and after a reload.

For a row without an override the pane shows the value the devices report. The layout picker reads
xkeyboard-config's `rules/evdev.lst`, and the package build names that file in `POSTURE_XKB_RULES`.

### Display profiles

The shell drives the outputs over `zwlr_output_manager_v1`, which applies every output in one step and
says whether it took. Matching is in `crates/displays/src/matcher.rs`, pure, with tests on made-up
outputs. Three rules keep the screens calm, since every change of mode blanks them:

- A profile is matched again only when the set of connected outputs changes, when the profiles change,
  and after a config reload.
- The profile on screen stays for as long as it matches.
- An apply that would change nothing is not sent.

The reload is heard on another socket than the outputs, so either can come first. For five seconds after
a reload, the first report that no longer shows the profile is answered with it, once.

An output that no profile names and that the compositor left at scale 1 gets a scale of about 110
pixels to the logical inch, in quarter steps.

### Idle

The idle manager is its own process, so an edit reaches it as a file. It reloads and gives its
Wayland thread new timeouts, which replace its `ext_idle_notification` objects. Zero creates none.

The night window is a second set of the dim, lock and screen-off timers. `Idle::resolve` returns the
set in force at a given minute, so nothing after it knows that a window exists. Suspend is left out:
it applies only on battery, and cutting an overnight job short is worse than a late suspend. If the
window opens when the seat has been idle for longer than its lock timer, the screen locks at once,
which is how `ext-idle-notify` is meant to work.

## Adding a setting

1. Add the field to its section in `crates/model/src/schema/`, with `#[serde(default …)]` so older files
   still load, and to the section's `Default`. Clamp it in `sanitized` if a bad value is worse than
   ugly.
2. Run `cargo test -- --ignored write_settings_defaults` to regenerate
   `crates/model/data/settings-defaults.json`. A test fails when the file is stale.
3. Add a row to the pane with the helpers in `form.rs`.
4. Read it where it matters: `store::current()` with `store::watch` in the shell, or through the
   resolved `Idle` in the idle manager.
5. Add the row to the pane's `SEARCH` table with the key it edits. A test fails until you do.
6. Describe it in [SETTINGS.md](../SETTINGS.md).

A setting earns a row when it is a matter of taste and a rebuild is too slow a way to try it. Three
kinds of thing stay out:

- what is done now rather than configured, which belongs in the panel
- what the stylesheet is built around, such as the bar's position and height
- anything whose bad value means "gone" rather than "ugly". No setting may leave the computer unlocked,
  or asleep and unlocked, so the lock's switches can only remove a way in or add a lock.

## Panes

Settings is a layer surface of its own (`crates/settings/src/window.rs`), shown in place of the panel.
It wears the panel's layer namespace, and so the panel's glass: the Glass pane changes the material
of the card it sits on.

The list of panes in `table.rs` is in the order of the sidebar. A pane's stack name is in links and
scripts and never changes; when its title does, the title it had goes in `also`, and the search finds
it by both. A pane is built the first time it is shown, by its `build`, which gets the app's `Services`
(sound, Bluetooth). A preview and a test have none, so a pane that reads one says what it does without.
What the launcher shows too is one widget with two places (`SoundControls`, `Place`): the service holds
the state, and what costs is counted (`Demand`, [LEAKS.md](LEAKS.md#subscriptions-to-services)).
`POSTURE_AUDIO_FIXTURE=1` starts the shell with made-up sound devices, for pictures, and
`POSTURE_FAKE_BLUETOOTH=<name>` with a state of `crates/devices/src/bluetooth/made_up.rs`, and
`POSTURE_NET_FIXTURE=<name>` with one of `crates/devices/src/network/fixture.rs` (`POSTURE_DEMO_DETAILS=1`
folds the details of its connections out).
The pane on screen when settings close is kept in `~/.local/state/posture/settings-page`, and is the
first to open.

Every pane applies live, except Displays. Each ends with the same footer (`form::ResetButtons`): Reset
drops the pane's sections, and Undo puts back exactly those sections until something else changes. A
reset offers a way back instead of asking first. Displays does ask, because saved profiles go.

A row whose keys differ from the system's has a quiet arrow after its name (`ui::reset_button`,
`form::after_name`). It is the mark and the way back in one: a press, or a right-click on the row, puts
the system's value back, and a line at the foot of the page says so while any row has it. It moves
nothing in the row (`a_marked_row_stands_as_an_unmarked_one`). The rows know their keys from the search
table. The comparison is between effective values, so a file that repeats the system's value marks
nothing.

A pane that depends on the machine asks `posture_host::Host` what is there. A part that is missing has
no row, no search entry and no prefix. Its keys stay valid in the file.

A row that matters only while a switch above it is on is indented under the switch and insensitive
while the switch is off (`form::dependent`, `form::set_live`). A group says what it is for in a visible
line, and a row keeps its longer hint in a tooltip. A screen reader hears the row's name, the line under
it and the hint. Use words anyone knows, not the names of tools.

### Escape, focus, and what is outside

- **Escape** closes the innermost thing that is open: `ui::escape::close_innermost`, for the settings and
  the launcher. What can be closed (a form, a fold, a button that asks) registers with `ui::escape::on`,
  and puts the focus back on what opened it. A menu needs nothing.
- **A list that is built again** keeps the focus with `ui::place::Place`: on the next row, else the one
  before, else a button that the caller names.
- **A file dialog, a terminal, another window**: `posture_settings_kit::away`. Settings hides, waits, and
  comes back on the same button. After ten minutes the closed settings are let go of, and do not come back.
- **A page opens when the arrows rest on it** for 200 ms, and at once with a click, Enter or Tab. What a
  page starts when it is built or shown, it does not start for a page that was passed.
- **A change that only the eye sees** (copied, removed, joined, refused) is said aloud: `ui::a11y::say`.

### Where text stands

Every pane sets its text on the same lines (`form.rs`, `crates/ui/data/css/15-settings.css`):

| Line | From the group's edge | What stands on it |
|---|---|---|
| Text line | `--space-4` | Every word, and buttons at the left |
| Fill line | `--space-2` | What fills the width (a canvas, a grid, a wide field), and the right end of every control |
| Rail line | A 160 px gutter after the text line | Every slider and text field, also in an indented row |
| Value line | `--space-4`, from the right | Every value that is text |

| Role | Type and tone | Made by |
|---|---|---|
| Group name | overline, muted | `section_box`, `group_title` |
| Hint, or a note that explains | caption, faint | `section_box`, `note(_, Faint)` |
| Row name | body | the row helpers |
| Subtitle, or a note that states | caption, muted | `subtitle`, `note(_, Muted)` |
| Words as a value | body, muted | `words_label` |
| Number beside a slider | caption, muted, mono | `value_label` |

A pane sets no inset itself. Words placed straight into a group come from `form::note`, and anything
else that starts where words do goes through `form::text_line`. Buttons on the text line that end a
group go through `form::end_buttons`, which keeps them as far from its foot as from its side. The test
`words_start_on_one_line_and_values_end_on_one` measures the lines.

## The Displays pane

Displays is the pane that does not apply live, since a layout can turn the only screen dark.

- `arrange.rs` holds the arithmetic, pure and with tests. A dragged output lands flush against the nearest
  edge of another, snaps its free edge, never overlaps, never leaves one stranded, and the layout goes
  back against 0,0.
- `canvas.rs` shows each output as a live picture, captured only while the pane is on screen.
- Apply sends the draft through `crates/displays`, which has the compositor test the layout before it
  is applied.
- `keep.rs` puts a layout that took on trial for 15 seconds. Unless it is kept, the layout from before
  is sent back, and it is sent back at once when the page goes away.

A layout set by hand is not a profile. "Save as profile" stores what is on screen, not the draft.

## Search

Every row can be found from the launcher and from the settings' own search, by its title, its subtitle
and the words people use for it. The index is static, one table for each pane beside the code that
builds it:

```rust
// panes/look.rs
pub const SEARCH: &[Entry] = &[
    //   group         row     subtitle                       keywords
    row("Appearance", "Mode", "Dark, light, or by the sun", &["dark", "dark mode", "theme"])
        .keys(&["look.mode"]),
    row("Wallpaper", "", "The image behind every output", &["background"]), // "" is the whole group
];
```

An entry can also carry a control (`toggle`, `slider`, `segmented`, `glass_slider`), which lets the
launcher change the setting in its results. The panel's own pages that people look for as settings
(Wi-Fi, sound output, Bluetooth) are in `search::QUICK`.

A row whose label says too little away from its group is given a name for the results with `called`
("foot" under Terminal colours is "foot colours").

The anchor is what the pane already shows: the group's title and the row's label. A pane carries no
ids, and `SettingsSection::reveal` finds the row by those two strings. `search::anchors::check` keeps
table and pane in step without a display: every entry's group and title must be a string in the
pane's source, and every row the pane builds must have an entry.

**Matching.** Every word of the query must start a word of the entry. Title words weigh most, then
keywords, then the pane and group, then the subtitle. A whole word beats a prefix, and a query that is
the whole title or a keyword phrase gets a bonus. Between equals, the title that starts with
the query is first: "lock" is Lock after, not Caps Lock. When every word of the query is a whole word of a
title or keyword, the query names the setting: up to three such rows go above the apps, and up to
four others below them. A setting whose name has an installed app's whole name in it goes below the apps
when every word of the query starts a word of the app's name (`apps::namesake`). The table is prepared on the first query, so a closed launcher costs nothing.

## Look at a pane without installing it

[DEVELOPMENT.md](DEVELOPMENT.md) introduces the render harness. The `POSTURE_PREVIEW_*`,
`POSTURE_PANEL_*` and `POSTURE_DEMO_*` variables work only inside it.

```sh
# one pane: displays, look, glass, bar, launcher, apps, alerts, input, idle, battery, system, quality
dev/render.sh --mode preview:settings.idle

# settings opened by a prefix, as Enter does
POSTURE_PANEL_QUERY=:idle POSTURE_PANEL_ACTIVATE=900 dev/render.sh --mode panel --res 1440x900

# search results, waiting for them to settle
PSTR_SETTLE=4 POSTURE_PANEL_QUERY=dark dev/render.sh --mode panel
```

| Variable | What it does |
|---|---|
| `POSTURE_PANEL_ACTIVATE=MS` | Press Enter after this many milliseconds |
| `POSTURE_SETTINGS_QUERY=dark` | Type into the settings' own search |
| `POSTURE_HIGHLIGHT_HOLD_MS=10000` | Keep a revealed row lit long enough for the picture |
| `POSTURE_PREVIEW_DISPLAYS_APPLY=1` | Move an output and apply it, for the Keep question and the revert. `leave` also hides the page |
| `POSTURE_DEMO_DISPLAYS_DRAG=1` | Drag the first output past the last. `POSTURE_DEMO_DRAG_HOLD_MS` holds it before the drop |
| `POSTURE_SYSTEM_FIXTURE=1` | Give the System pane a made-up machine |
| `POSTURE_SETTINGS_CONFIG=PATH` | Read the system's layer from another file. Works outside the harness too |

`journalctl -t posture-idle -f` shows the idle manager taking new timers: `idle: settings changed`, or
`night window open` and `night window closed`, followed by the timeouts it watches.
