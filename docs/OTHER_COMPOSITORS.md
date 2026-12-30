# Posture on sway and SwayFX

Posture runs on any compositor that speaks sway's IPC. [Poise](https://github.com/meros/poise) is made
to match it, but the bar, the launcher, the notifications, the pages, the lock screen and the idle
manager do not need Poise. Posture asks the compositor for each thing it can do, by name, and does
without what is missing. It never looks at the name or the version.

![A dark desktop on SwayFX: an editor, a book and two notifications over a painted mountain lake, with rounded corners and soft shadows](screenshots/swayfx-dark.webp)

## What you get

| | sway | SwayFX | Poise |
|---|---|---|---|
| Bar, workspaces, tray, launcher, notifications, pages, settings | Yes | Yes | Yes |
| Cards | Plain and opaque | Frosted, with SwayFX's blur | Glass, video included |
| Live previews of workspaces and windows | Yes | Yes | Yes, drawn by Poise, so they cost less |
| Pinned windows and workspaces | Yes | Yes | Yes, drawn by Poise |
| Scratchpad marks in the bar | Yes | Yes | Yes |
| Displays, profiles, night light | Yes | Yes | Yes |
| Screenshots, recording, sharing a window or a screen | Yes | Yes | Yes |
| Video wallpaper | Yes | Yes | Yes |
| Lock screen, idle, administrator dialog | Yes | Yes | Yes |
| Behind the lock screen | Black | Black, or the wallpaper; never a window | The wallpaper |
| Colours of the window borders, from Posture's theme | Yes | Yes | Yes |
| Rounded windows and shadows | No | From your config | From its config |
| Transitions between workspaces, and cards that grow from where you clicked | No: cards fade, workspaces switch at once | As sway | Yes |
| `Super+Tab` through workspaces | No | No | Yes |
| Private windows, left out of screenshots and sharing | No | No | Yes |

The brightness keys, and dimming the screen before it locks, are [unverified](INSTALL.md#what-you-need)
on sway and SwayFX. Other compositors with sway's IPC are unverified too.

## Install

Follow [Install](INSTALL.md), and choose the compositor with sway's own module:

```nix
programs.posture.enable = true;
programs.sway.enable = true;
programs.sway.package = pkgs.swayfx;   # leave this line out for sway
```

Both read `~/.config/sway/config`. Sway's default config works as it is. The ones below make more of
Posture, and the pictures on this page use them.

## A config for sway

```sway
# This starts Posture and brings its keys. Your own keys come after it.
include /etc/sway/config.d/*

set $mod Mod4
set $term foot

# There is no bar { } here, and no wallpaper and no border colours: Posture has them.
font pango:Ubuntu Sans 11
default_border pixel 2
default_floating_border pixel 2
for_window [app_id=".*"] border pixel 2
gaps inner 12

input type:touchpad {
    tap enabled
    natural_scroll enabled
}

floating_modifier $mod normal
bindsym $mod+Return exec $term
bindsym $mod+Shift+q kill
bindsym $mod+Shift+c reload

bindsym $mod+Left focus left
bindsym $mod+Down focus down
bindsym $mod+Up focus up
bindsym $mod+Right focus right
bindsym $mod+Shift+Left move left
bindsym $mod+Shift+Down move down
bindsym $mod+Shift+Up move up
bindsym $mod+Shift+Right move right

bindsym $mod+1 workspace number 1
bindsym $mod+2 workspace number 2
bindsym $mod+3 workspace number 3
bindsym $mod+4 workspace number 4
bindsym $mod+5 workspace number 5
bindsym $mod+Shift+1 move container to workspace number 1
bindsym $mod+Shift+2 move container to workspace number 2
bindsym $mod+Shift+3 move container to workspace number 3
bindsym $mod+Shift+4 move container to workspace number 4
bindsym $mod+Shift+5 move container to workspace number 5

bindsym $mod+b splith
bindsym $mod+v splitv
bindsym $mod+w layout tabbed
bindsym $mod+e layout toggle split
bindsym $mod+f fullscreen
bindsym $mod+Shift+space floating toggle
bindsym $mod+Shift+minus move scratchpad
bindsym $mod+minus scratchpad show
```

![A dark desktop on sway: an editor beside a painted meadow, and a live preview of workspace 2 above the bar](screenshots/sway-dark.webp)

## What to add for SwayFX

Put this at the end of the same file:

```sway
# Windows as round as Posture's cards
corner_radius 18

# How strong the blur is, behind Posture's cards and behind windows that let you see through them
blur enable
blur_passes 3
blur_radius 6

shadows enable
shadow_blur_radius 32
shadow_offset 0 8
shadow_color #00000050
```

There is no `layer_effects` line to write: Posture asks for the blur behind its own cards, and takes it
away again at high contrast and while the [battery saver](SETTINGS.md) is on. SwayFX draws a layer's
shadow round the whole surface and not round the card, so leave `shadows` out of any `layer_effects` line
for a namespace that starts with `posture`.

![The launcher on SwayFX in light mode: the desktop behind it shows through, blurred](screenshots/swayfx-launcher.webp)

## The look of the pictures

The [wallpapers](screenshots/SOURCES.md) are paintings. Posture takes its colours from them:

```sh
posture settings set wallpaper.path ~/Pictures/painting.jpg
posture settings set look.tint full
posture settings set look.colours_foot true
```

The last one gives [foot the same colours](SETTINGS.md#look). For a terminal that lets the blur
through, add this to `~/.config/foot/foot.ini`, below the line that includes Posture's colours:

```ini
[colors-dark]
alpha=0.84
```

![A light desktop on SwayFX: notes, a book and a music player over a painting of a pale sky and green water](screenshots/swayfx-light.webp)

## If something looks wrong

- **Two bars, or a grey bar of sway's**: there is a `bar { }` block left in your config. Take it out.
- **"There are errors in your config file" at login**: a key is bound twice. Write your own line as
  `bindsym --no-warn`, or [use another key](INSTALL.md#with-your-own-compositor-config).
- **A black edge round some windows in a preview**: that is where the app draws its own shadow. sway and
  SwayFX hand out pictures of windows without transparency.
- **Cards are opaque on SwayFX**: high contrast or the battery saver is on.
- **SwayFX's log says `Invalid layer_effects effect! Got "motion probe"`**: Posture asks once whether the
  compositor can animate its cards. SwayFX cannot, and nothing else comes of it.
