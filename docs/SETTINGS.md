# Settings

Everything you can change in Posture, in the shell, from the command line, in a file, or in your
NixOS configuration. Settings apply as you change them; only a new display layout waits for you to
press Apply.

- [Open the settings](#open-the-settings)
- [Undo and reset](#undo-and-reset)
- [The settings, page by page](#the-settings-page-by-page):
  [Displays](#displays), [Sound](#sound), [Bluetooth](#bluetooth), [Network](#network), [Appearance](#appearance), [Glass](#glass), [Bar](#bar),
  [Launcher](#launcher), [Apps](#apps), [Notifications](#notifications),
  [Keyboard and pointer](#keyboard-and-pointer), [Lock and sleep](#lock-and-sleep),
  [Battery](#battery), [System](#system), [Troubleshooting](#troubleshooting)
- [Apps that open at login](#apps-that-open-at-login)
- [Names for workspaces and keys](#names-for-workspaces-and-keys)
- [Names for devices](#names-for-devices)
- [From the command line](#from-the-command-line)
- [The settings file](#the-settings-file)
- [Defaults for the whole computer](#defaults-for-the-whole-computer)

## Open the settings

- Open the [launcher](LAUNCHER.md) with `Super+Space` and press the gear, or `Ctrl+,`.
- Type what you want to change, such as `dark`, `blur` or `screen timeout`. Many settings can be
  changed right in the results; `Enter` on another one opens its page with the row lit up.
- Type a page's prefix, such as `:glass`, and press `Enter`.

The field at the top of the sidebar searches every setting. `Esc` clears the search, then closes the
settings.

## Undo and reset

A setting you have changed has a small arrow (↺) after its name. Press it to put the default back for
that one setting, or right-click the row.

"Reset to system" at the foot of a page puts the whole page back to the default, and "Undo reset"
appears beside it until you change something else. Glass has an Undo that steps back through your
adjustments. Resetting Displays asks first, because it deletes the profiles you have saved.

## The settings, page by page

Each table lists the names used by [`posture settings`](#from-the-command-line) and by the
[settings file](#the-settings-file). Times ending in `_s` are in seconds.

The pages are in four groups: Connections, Look, Desktop, and This computer. The settings open on the
page you had open last. A search finds a page by its earlier name too, such as "alerts" or "idle".

### Displays

Prefixes: `:monitor`, `:arrange`. Where your screens stand, their resolution, refresh rate, scale,
rotation and adaptive sync, and saved layouts.

Drag a screen to where it stands on your desk. It snaps to the edge of its neighbour, and screens
never overlap or end up apart. The arrow keys move the selected one, in larger steps with `Shift`.

Press Apply to try the layout. You have 15 seconds to press Keep. If you do nothing, or close the
page, the layout from before comes back, so a mistake that turns off your only screen undoes itself.

**Profiles.** "Save as profile" stores the layout on screen under a name. Posture applies a profile
when the screens it names are connected:

- A profile fits when its list of screens matches all that are connected, each a different one.
- If several fit, the most specific wins: an exact serial number, then make and model, then the
  connector. Between equals, the first in the list wins.
- Profiles are matched again when a screen is plugged in or out, when the profiles change, and when
  the compositor reloads its config. A layout you set by hand stays until then.
- If the compositor refuses a profile, the screens stay as they were and a notification says so.
- A change made by a command such as `swaymsg output` within five seconds of a config reload can be
  undone once by the profile. The Displays page is not affected.

A screen that no profile names, and that the compositor left at scale 1, gets a scale that fits its
pixel density.

In the settings file, `displays.profiles` is a list. Everything except `match` is optional:

```json
{
  "displays": {
    "profiles": [
      {
        "name": "Desk",
        "outputs": [
          { "match": { "name": "eDP-1" }, "enabled": false },
          {
            "match": { "make": "Dell*", "model": "U2720Q" },
            "mode": [3840, 2160, 60000],
            "position": [0, 0],
            "scale": 1.5,
            "transform": "normal",
            "adaptive_sync": false
          }
        ]
      }
    ]
  }
}
```

`match` takes `name`, `make`, `model` and `serial`, with `*` and `?` as wildcards. The last number in
`mode` is the refresh rate in millihertz. `transform` is `normal`, `90`, `180`, `270`, `flipped`,
`flipped-90`, `flipped-180` or `flipped-270`, written as text.

### Sound

Prefixes: `:headset`, `:speaker`. Where sound comes out, the microphone that apps hear, the volume of each
app that plays, and how far the volume keys go. The launcher's `:audio` shows the same devices.

A Bluetooth headset plays its best sound without its microphone. "Use the headset for" changes between
music and calls. While it is on music, its microphone is listed under Input all the same: "Use" changes the
headset to calls and selects the microphone.

| Name | Default | What it does |
|---|---|---|
| `keys.volume_step` | `5` | Percent for each press, `1` to `25` |
| `keys.volume_boost` | `true` | Let the volume go past 100%, up to 150% |

### Bluetooth

Prefix: `:pair`. The switch, the devices you have paired, and a search for new ones while the page is open.
The launcher's `:bt` shows the same devices. The page is there when the computer has a Bluetooth adapter.

"More" on a device renames it, forgets it, or turns off "Connects by itself". The system keeps these, so
they are not in the settings file.

When Bluetooth cannot be used, the page says why: a switch on the computer, airplane mode, a service that
has stopped, or a system without `hardware.bluetooth.enable`.

### Network

Prefixes: `:ip`, `:dns`, `:ethernet`, `:saved`. Wi-Fi and airplane mode, the networks in range, cables, VPNs
and saved networks. The launcher's `:wifi` has what you need quickly, and "Network settings…" there opens
this page. Posture looks for networks while one of the two is open.

- **Details** of a connection shows its address, router, DNS servers, speed and hardware address, with Copy,
  and sets "Joins by itself", "Metered" and, for Wi-Fi, "Power saving".
- **Change addresses and DNS…** opens `nm-connection-editor`, where it is installed.
- **Block**, under Details of a wired adapter, leaves the adapter alone until you unplug it, so that the
  computer uses Wi-Fi.
- **Saved networks**: the switch says whether the computer joins the network by itself. "Forget" removes it.
- **Add from a file…**, under VPN, takes a WireGuard `.conf` or an OpenVPN `.ovpn` file. It says what is in
  the file before anything is saved: the server, which traffic goes through it, the DNS servers, and what is
  left out. Commands in the file (`PostUp`, `up` and others) are never run, so a kill switch made of them does
  not work. The VPN is saved for you alone and connects when you turn it on.
- **Remove**, under Details of a VPN, asks once. A VPN from `networking.networkmanager.ensureProfiles` is
  removed in your NixOS configuration.

A VPN's file may use other files, such as a certificate, only from its own folder. Keep those: the VPN reads
them each time it connects. Keys inside an OpenVPN file are saved in
`~/.local/share/networkmanagement/certificates/nm-openvpn`, which only you can open. OpenVPN needs
NetworkManager's plugin (`networking.networkmanager.plugins = [ pkgs.networkmanager-openvpn ];`).

When a network or a VPN needs a password that is not saved, or the saved one is not accepted, Posture asks
for it on a card. The password goes to NetworkManager and Posture keeps nothing. Where a connection is set to
ask each time, "Remember" has NetworkManager save the password once it works. The card says when it then works for everybody
on this computer. The card waits while the screen
is locked. After Cancel the connection does not ask again until you start it yourself.

| Name | Default | What it does |
|---|---|---|
| `network.ask_passwords` | `true` | Ask when a network or a VPN needs a password |

Only one program should ask. When `nm-applet`, GNOME or Plasma runs, Posture leaves it to them. The card needs
`programs.posture.polkitAgent.enable`, which is on by default.

NetworkManager keeps everything else on this page, so it is not in the settings file. Without it the page says so, with the line
for a NixOS configuration (`networking.networkmanager.enable`).

### Appearance

Prefixes: `:look`, `:wall`, `:theme`. The wallpaper, the colours, the animations, and when day turns
to night.

**Wallpaper.** The picture is handed to the compositor and covers every screen. The default is the
one in your compositor's config. When you reload that config, Posture puts yours back.

The page offers the pictures in `wallpapers` in your pictures folder (`~/Pictures/wallpapers`), a
folder you make yourself, and "Browse…" takes one from anywhere.

A video can be the wallpaper too: put it in the same folder or find it with "Browse…". A video always
fills the screen, has no sound, and goes on where it was after windows have covered it. The graphics
card decodes H.264, HEVC, VP9 and AV1 where it can. Otherwise the processor does, which costs far more
power. The page says which of the two it is.

The lock screen's fallback and the colours come from the video's first picture, which Posture keeps in
`~/.local/state/posture/video-stills`. To use another picture for them, put it beside the video with the
same name (`beach.jpg` and `beach.mp4`, `.webm` or `.mkv`).

| Name | Default | Values |
|---|---|---|
| `wallpaper.path` | from the compositor's config | A picture or a video file |
| `wallpaper.mode` | from the compositor's config | `fill`, `fit`, `stretch`, `center`, `tile` |
| `look.video_speed` | `1.0` | `0.1` to `4` |

**Colours.** With a tint, the colours come from the wallpaper: `accents` changes the accent, and
`full` changes the greys as well.

"Apps follow the shell's appearance" passes light or dark, the accent, high contrast and reduced
motion on to GTK apps and to others that ask the desktop portal. It writes GNOME's settings, so do
not set the same keys through Home Manager's `dconf.settings`, which would overwrite them each time it
activates. Qt apps are not covered.

| Name | Default | Values |
|---|---|---|
| `look.mode` | `auto` | `auto`, `dark`, `light` |
| `look.accent` | `aqua` | `aqua`, `yellow`, `blue`, `purple`, `orange`, `red` |
| `look.neutral` | `gruvbox` | `gruvbox` (warm), `slate` (cool), `pure` (grey) |
| `look.contrast` | `standard` | `standard`, `high` |
| `look.tint` | `off` | `off`, `accents`, `full` |
| `look.tint_colour` | `0` | Which of the wallpaper's colours becomes the accent; `0` is the strongest |
| `look.apps_follow` | `true` | |
| `look.colours_alacritty`, `look.colours_foot`, `look.colours_ghostty`, `look.colours_kitty` | `false` | See below |
| `look.motion` | `full` | `full`, `reduced` (half as long), `off` |
| `look.launch_zoom` | `false` | Apps grow out of their launcher row |

**Terminal colours.** A terminal can take all of Posture's colours, and follow them when the mode, the
accent or the wallpaper's tint changes. Switch it on, add its line to the terminal's own config, and take
out the colours you had there. Posture writes the file and never touches your config.

| Terminal | Its config | The line to add | Open windows |
|---|---|---|---|
| Alacritty | `alacritty/alacritty.toml` | `general.import = ["~/.local/state/posture/colours/alacritty.toml"]` | Follow |
| foot | `foot/foot.ini` | `include=~/.local/state/posture/colours/foot.ini` | Follow light and dark; other changes show in new windows |
| Ghostty | `ghostty/config` | `config-file = ~/.local/state/posture/colours/ghostty.conf` | Follow |
| kitty | `kitty/kitty.conf` | `include ~/.local/state/posture/colours/kitty.conf` | Follow |

To stop, take the line out as well: the file stays, with the colours it had.

**Day and night.** The automatic mode and the night light share one idea of when it is night. By
default that is the sun where you are. Pick your place on the map first: until then the automatic
mode stays dark and the night light stays off. You can shift sunrise and sunset, or use fixed times.

| Name | Default | Values |
|---|---|---|
| `daylight.latitude`, `daylight.longitude` | not set | Degrees. Within a degree or two is enough |
| `daylight.sunrise_offset_m`, `daylight.sunset_offset_m` | `0` | `-180` to `180` minutes, negative for earlier |
| `daylight.fixed_times` | `false` | Use the times below instead of the sun |
| `daylight.day_from_h`, `daylight.day_from_m` | `7`, `0` | |
| `daylight.night_from_h`, `daylight.night_from_m` | `21`, `0` | |
| `night_light.enabled` | `true` | |
| `night_light.schedule` | `sun` | `sun` (at night), `always` |
| `night_light.night_k` | `3500` | `1700` to `6500` kelvin; lower is warmer |

With the sun, the night light warms gradually through twilight. With fixed times it fades over the
half hour around each switch.

### Glass

Prefix: `:glass`. The material of Posture's cards: presets, how clear and frosted the glass is, how
it bends light, and the shape of its edge. The settings card is made of the same glass, so you see
each change on the card you are holding. Light mode puts the look of the glass before
the contrast of its text. Choose high contrast if you find it hard to read.

Glass needs [Poise](https://github.com/meros/poise). On SwayFX cards are frosted instead: they let through a
little of what is behind them, blurred as strongly as `blur_passes` and `blur_radius` in its config say.
High contrast and the battery saver's "Turn off glass" make them opaque. On sway cards are plain and opaque.
These settings have a file of their own, `~/.config/posture/glass.json`, and
[an option of their own](#defaults-for-the-whole-computer) on NixOS.

### Bar

Prefixes: `:bar`, `:clock`, `:osd`, `:pins`. What the bar shows, where the volume and brightness level
appears, which other keys say what they did, and how large pinned workspaces are. The bar's place at the bottom of the screen and its
height are fixed.

| Name | Default | What it does |
|---|---|---|
| `bar.clock_24h` | `true` | 14:05 instead of 2:05 PM, also on the lock screen |
| `bar.clock_date` | `false` | Show weekday and date beside the time |
| `bar.media` | `true` | Show what is playing |
| `bar.tray` | `true` | Show app tray icons |
| `bar.messages` | `true` | Show [chat apps](#chat-apps) with unread counts |
| `bar.scratchpad` | `true` | Show a mark for each window in the scratchpad |
| `bar.battery` | `true` | Show the battery |
| `bar.look_mode` | `true` | Show the light and dark switch |
| `bar.osd_in_bar` | `false` | Show volume and brightness in the bar instead of on a card |
| `bar.osd_messages` | `true` | Say on a card what a key did when you would not see it: the workspace's new layout, or a pin that went |
| `modules.off` | `[]` | The [modules](MODULES.md) that are switched off, by id |
| `pins.size` | `medium` | `small`, `medium`, `large` |
| `pins.corner` | `bottom_right` | `bottom_right`, `bottom_left`, `top_right`, `top_left` |

A few more `bar` settings exist for sensors and services that most computers do not have. They have no
effect without them.

#### Chat apps

The bar knows Slack, Teams, Discord and Telegram. `messages.apps` adds another app, or changes one of
those. It is a list, empty by default, and has no page of its own:

```sh
posture settings set messages.apps '[{
  "id": "messenger",
  "name": "Messenger",
  "windows": ["chrome-www.messenger.com__-"],
  "notifications": ["messenger"],
  "desktop": ["messenger-pwa"]
}]'
```

| Field | What it says |
|---|---|
| `id` | A short name. `slack`, `teams`, `discord` and `telegram` change the app the bar knows, and a field you leave out keeps its value |
| `name` | The name in the tooltip |
| `windows` | The app's windows, by Wayland `app_id` or X11 class. `swaymsg -t get_tree` shows them |
| `tray` | What the id of its tray icon starts with |
| `notifications` | Words in the name of the app that sends its notifications |
| `desktop` | The `.desktop` files that start it, without the suffix. The first one installed is used, and gives the icon |

In `windows` and `desktop`, a name that ends in `-` matches everything that starts with it. Chrome puts
the browser profile last in the names of the web apps it installs, so `chrome-www.messenger.com__-`
matches in any profile.

### Launcher

Prefix: `:launch`. A switch for each kind of result, and ranking by use.
[LAUNCHER.md](LAUNCHER.md#where-the-results-come-from) says where each kind comes from.

| On by default | Off by default |
|---|---|
| `launcher.apps`, `launcher.windows`, `launcher.calculator`, `launcher.commands`, `launcher.settings`, `launcher.clipboard`, `launcher.menus`, `launcher.web_search`, `launcher.frecency` (rank by use) | `launcher.files`, `launcher.bookmarks`, `launcher.symbols` |

"Forget history" deletes what the launcher has learned. The history is not a setting, so a reset
leaves it alone.

### Apps

Prefixes: `:apps`, `:default`, `:browser`, `:startup`.

**Default apps**: which app opens a link, an email address, a folder, a
picture, a video, a sound file, a PDF, a text file and, where `xdg-terminal-exec` is installed, a
program that needs a terminal. Each menu has the installed apps that say they can open it.

Every app goes by this choice, also one in a sandbox, and so does Posture: the launcher's web search
opens your browser, and "Show in folder" your file manager.

These are not in Posture's settings file. They are where other programs look, `~/.config/mimeapps.list`
and `~/.config/xdg-terminals.list`, and only the lines you choose here change. So:

- "Reset default apps" takes back what you chose on this page and nothing else. "Undo reset" brings it
  back.
- **A file for one desktop wins**: with a `sway-mimeapps.list` beside it that names another app, the row
  says that this file decides.
- **Home Manager**: when it keeps the file, the page shows the apps and changes nothing. "Copy as Nix"
  copies all of them as `xdg.mimeApps` options.

**Open at login**: the apps that open when you log in, each with a switch and with who added it: the app,
you, or the system. "Open apps at login" is the switch for all of them, and "Add an app…" adds one.
Changes count from your next login. [Apps that open at login](#apps-that-open-at-login) has the details.

### Notifications

Prefixes: `:alerts`, `:capture`. How notifications appear, when they stay quiet, and what happens to a
screenshot.

| Name | Default | What it does |
|---|---|---|
| `alerts.linger` | `normal` | How long a notification stays: `short`, `normal`, `long`. Longer texts stay longer |
| `alerts.corner` | `top_right` | `top_right`, `top_left`, `bottom_right`, `bottom_left` |
| `alerts.stack` | `3` | Cards shown before older ones fold, `1` to `5` |
| `alerts.quiet` | `false` | Turn on Do Not Disturb on a schedule |
| `alerts.quiet_from_h`, `alerts.quiet_to_h` | `22`, `7` | Whole hours |
| `alerts.context_quiet` | `true` | Hold notifications in the situations below |
| `alerts.quiet_when_sharing` | `true` | While your screen is shared |
| `alerts.quiet_when_mirrored` | `true` | While one display mirrors another |
| `alerts.quiet_when_fullscreen` | `true` | While a window is full screen |
| `alerts.quiet_in_calls` | `false` | While the camera or a call app runs |
| `capture.folder` | `Screenshots` in your pictures folder | Where screenshots are saved. An empty value means the default |
| `capture.after` | `both` | `both` (save and copy), `save`, `copy` |
| `capture.annotate` | `false` | Open the editor on every screenshot |

The schedule switches Do Not Disturb at the start and the end of the quiet hours. If you turn it off
by hand in between, it stays off. When a held stretch ends, one card says what arrived.

### Keyboard and pointer

Prefixes: `:input`, `:keyboard`, `:touchpad`, `:mouse`. Keyboard layouts, key repeat, touchpad, mouse,
and how far the brightness keys go. The volume keys are under [Sound](#sound).

An `input` setting you have not touched is `null`, and your compositor's own config decides. Posture
sends only what you change. Putting one of them back reloads the compositor's config, since that is
the only way to get its value back.

| Name | Values |
|---|---|
| `input.layouts` | A list in order, such as `["se", "us(dvorak)"]` |
| `input.layout_switch` | An xkb option, such as `grp:win_space_toggle` |
| `input.caps` | An xkb option for Caps Lock, such as `caps:escape` |
| `input.repeat_delay_ms` | `100` to `1000` milliseconds before a held key repeats |
| `input.repeat_rate` | `1` to `100` repeats a second |
| `input.touchpad_tap` | `true`: a tap is a click |
| `input.touchpad_natural_scroll`, `input.mouse_natural_scroll` | `true`: content follows your fingers |
| `input.touchpad_speed`, `input.mouse_speed` | `-1` to `1` |
| `input.touchpad_accel_profile`, `input.mouse_accel_profile` | `adaptive`, `flat` |
| `input.touchpad_dwt` | `true`: ignore the touchpad while you type |
| `input.touchpad_click_method` | `button_areas`, `clickfinger`, `none` |
| `input.touchpad_scroll_method` | `two_finger`, `edge`, `on_button_down`, `none` |

`input.layout_switch` and `input.caps` share one line in the compositor. Setting either replaces an
`xkb_options` line in your config completely.

| Name | Default | What it does |
|---|---|---|
| `keys.brightness_step` | `5` | Percent for each press, `1` to `25` |

### Lock and sleep

Prefixes: `:idle`, `:lock`, `:sudo`. When the screen dims, locks and turns off, and what may unlock
it. Set a timer to `0` for "never", except `battery_blank_after_s`, where `0` means no separate
timer on battery.

| Name | Default | What it does |
|---|---|---|
| `idle.dim_after_s` | `240` | Dim the screen |
| `idle.dim_level` | `10` | How far to dim, in percent |
| `idle.lock_after_s` | `300` | Lock. The screen stays on |
| `idle.lock_dim_after_s` | `30` | Dim the lock screen |
| `idle.blank_after_s` | `900` | Turn the screen off while locked |
| `idle.battery_blank_after_s` | `300` | The same on battery, when it is shorter |
| `idle.suspend_after_s` | `1200` | Suspend, on battery |
| `idle.suspend_after_ac_s` | `0` | Suspend while plugged in, and on a computer without a battery |
| `idle.night` | `false` | Use the night timers below between two times |
| `idle.night_from_h`, `idle.night_from_m` | `21`, `0` | When the night timers start |
| `idle.night_to_h`, `idle.night_to_m` | `7`, `0` | When they end |
| `idle.night_dim_after_s` | `60` | |
| `idle.night_lock_after_s` | `300` | |
| `idle.night_blank_after_s` | `120` | |

The night timers never change when the computer suspends, so a job left running overnight is not cut
short. If you have already been idle for longer than the night's lock timer when the night begins,
the screen locks at once.

The timers count from your last key press or pointer movement. Closing the lid is not one of them.
Posture also locks before every sleep.

Before the computer suspends by itself the backlight dims for 30 seconds, and any key stops it. A film,
a call and No Sleep keep it awake, and so does somebody who is logged in over SSH while it is plugged
in. When you plug the charger in or out, the other time counts, from your last key press too.

Some rows show up only on a computer that has the part:

| Name | Default | What it does |
|---|---|---|
| `idle.walk_away_lock` | `false` | Lock when the presence sensor sees you leave |
| `idle.face_unlock` | `true` | Let the camera unlock the lock screen |
| `elevate.face` | `true` | Let the camera answer `sudo` and `pkexec` |
| `elevate.terminal_card` | `true` | Show the password card for `sudo` in a terminal |
| `elevate.cue` | `true` | Show what the camera sees while it looks |
| `elevate.typing_abandons_face` | `true` | Stop the camera when you start typing |

`idle.face_unlock` and the `elevate` settings need a service that the
[system turns on](AUTH_PROVIDERS.md). Where there is one for faces, `idle.face_unlock` lets your face
open the lock screen without the password, so turn it off if you do not want that. For
`sudo` and `pkexec`, a recognised face still needs a press on Allow.

### Battery

Prefixes: `:battery`, `:saver`. The battery saver: one switch, when it saves, and what it saves on. The
switch is also on the Power page and in the search. While it saves, your other settings are not
changed, only covered, and everything comes back when it ends. A computer without a battery does not
have this page.

| Name | Default | What it does |
|---|---|---|
| `battery_saver.enabled` | `false` | The switch. Off, nothing below happens |
| `battery_saver.when` | `battery` | `battery` (no charger connected), `low` (no charger, and 20 % or less), `always` |
| `battery_saver.wallpaper` | `pause` | `keep`, `pause` (stops a video), `black` |
| `battery_saver.brightness` | `70` | The screen's brightness, `30` to `100` percent of what it was |
| `battery_saver.dark` | `false` | Dark mode |
| `battery_saver.stop_motion` | `true` | No animations, in Poise too |
| `battery_saver.no_glass` | `true` | Opaque cards instead of glass |
| `battery_saver.power_profile` | `true` | The power-saver profile, if power-profiles-daemon or a service like it runs |

With Poise, stopped animations stop its windows and workspaces too; the animation settings of your
Poise config count again when the saving ends. `look.motion` `off` and GTK's own reduced-motion switch
do the same.

Dark mode and stopped animations reach other apps too while "Apps follow the shell's appearance" is
on. A brightness or a power profile you choose yourself while it saves stays as you chose it.

### System

Prefixes: `:host`, `:disk`. Facts about the computer: host name, system, kernel, uptime, disk space and
memory.

| Name | Default | What it does |
|---|---|---|
| `storage.warn` | `true` | A card when a disk of the system or the home folder is nearly full |

The card comes when less than 5 % is left, and on a large disk less than 20 GiB. It comes again when
less than 1 GiB is left. Posture looks every ten minutes while a screen is on. It does not look at the
boot partition or at network folders.

"Look inside…" opens Disk Usage Analyzer, Filelight or `ncdu`, if one is installed. On NixOS the page
also works out what the old versions of the system take, and copies the command that deletes them.
Posture deletes nothing.

### Troubleshooting

Prefixes: `:quality`, `:report`, `:crash`. The [problem and crash reports](QUALITY.md) on this computer.
There is nothing to set here.

## Apps that open at login

| Name | Default | Values |
|---|---|---|
| `startup.apps` | `null` | `true` opens the apps that are set to open at login, `false` does not, `null` asks when there is one |

It counts from the next login. It is "Open apps at login" on the page [Apps](#apps), which also chooses the
apps one by one. The entries are the files in `~/.config/autostart` and in the system's folders, and
other desktops read them too:

- **Off** adds `Hidden=true` to the file, or for a part of the system puts a file of the same name in
  your folder. No app's file is deleted, and "on" puts back what was there.
- **"Add an app…"** copies the app's own file. At each login Posture brings the copy up to date with the
  app. "Remove" takes the copy away, and "Undo remove" brings it back.
- **Not listed**: entries for another desktop and those whose program is gone. Apps that your compositor's
  config starts cannot be seen here.
- **Home Manager**: with `xdg.autostart.readOnly` the list has no switches. When the session starts the
  apps itself, the page says so and has no switch for all.

[INSTALL.md](INSTALL.md#apps-that-open-at-login) says which apps
these are.

## Names for workspaces and keys

A workspace is shown with the name your compositor config gives it, and the sheet of keys (`Super+F1`)
prints a command it does not know as it is written. Give either one better words:

```sh
posture settings set names.workspaces '{"5:mail": "Mail", "6:web": "Web"}'
posture settings set names.keys '{"my-script": "Do the thing", "notes": "Workspaces: Open the notes"}'
```

`names.workspaces` goes by the whole name of the workspace. `names.keys` goes by how the command starts,
without `exec`. A heading of the sheet and a colon in front put it under that heading, else it is under
Apps. On NixOS both can be set for everybody with `programs.posture.settings.names`.

## Names for devices

Rename appears wherever Posture lists a network adapter, sound device, display or input device. The
name follows the device, whichever port it is plugged into. These names are saved in the `devices`
section and are yours alone, so the computer has no default for them. A name for a Bluetooth device
is kept by BlueZ, where other programs see it too.

## From the command line

`posture settings` reads and changes the same settings from a script or a key binding. A running
shell follows at once.

```sh
posture settings                             # every setting in force, as JSON
posture settings get idle.lock_after_s       # one value
posture settings set bar.osd_in_bar true     # change one
posture settings set wallpaper.path ~/Pictures/pluto.jpg
posture settings set displays.profiles '[…]' # a list, as JSON
posture settings reset idle                  # one section back to its default
posture settings reset                       # everything
posture settings nix idle                    # one section as a NixOS option
posture settings apply                       # set the saved wallpaper again
```

A name that does not exist or a value of the wrong type is an error, and nothing changes. Glass is not
covered, since it has its own file.

## The settings file

What you change is saved in `~/.config/posture/settings.json`, shortly after your last edit. You can
edit the file by hand. It is JSON with one object per section:

```json
{
  "bar": { "clock_24h": true, "clock_date": true },
  "keys": { "volume_step": 2 }
}
```

A setting comes from the first of these that has its section:

1. `~/.config/posture/settings.json`, what you have changed
2. `/etc/posture/settings.json`, the defaults for this computer
3. Posture's own defaults

The choice is made for a whole section, not for each value in it. A section in your file replaces
the computer's section completely, and a value missing from it takes Posture's default rather than
the computer's. The settings pages and `posture settings set` handle this for you by copying the whole
section when you first change something in it. It also means that later changes to that section in
`/etc` do not reach you until you reset it. Saving your first display profile, for example, copies the
computer's profiles into your file.

A new account has no file, and resetting everything removes it.

If the file cannot be read, Posture does not treat it as empty. The shell keeps the settings it has,
`posture settings set` and `reset` refuse to run, and a change made in the settings pages moves the
broken file to `settings.json.unreadable` before saving a new one.

## Defaults for the whole computer

On NixOS, `programs.posture.settings` writes `/etc/posture/settings.json`. The names are the same as
in the tables above:

```nix
programs.posture.settings = {
  idle.lock_after_s = 600;
  bar.clock_date = true;
};
```

To move settings you have tried out into your configuration, press *Copy as Nix* at the end of a
settings page, or run `posture settings nix <section>`, and paste the result. It is the whole option,
`programs.posture.settings = { … };`. The lines inside the outer braces are the sections alone, if you
keep them in a file of their own. The wallpaper and device names have no default for the whole
computer.

A configuration is often public, so the copy leaves some things out:

- Your place on the map is copied in whole degrees. Sunrise and sunset move by a few minutes.
- A screenshot folder in your home folder is copied as `~/…`, without your user name.
- The wallpaper and the names you gave your devices are not in it.

Display profiles are copied with the serial numbers of your screens, because a profile finds its screens
by them. The page says so when it does. Take out the `serial` lines to match any screen of that model.
What you typed yourself is copied as it is: the names of display profiles and workspaces, and the
commands in `names.keys`.

Glass is a separate option, `programs.posture.glass`, which writes `/etc/posture/glass.json`. It says
only what differs from the glass that Posture ships, and *Copy as Nix* on the Glass page copies it:

```nix
programs.posture.glass = {
  clarity = 0.2;
  material.refraction = 1.4;
};
```

[Every setting with its default](../crates/model/data/settings-defaults.json) is in the source. How
the settings are stored and read is described in
[internals/SETTINGS_STORE.md](internals/SETTINGS_STORE.md).
