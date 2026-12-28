# Posture

A desktop shell for Poise and sway: the bar, launcher, notifications, lock screen and settings, made as
one piece in Rust and GTK 4.

![Typing "light" in the launcher brings up the theme controls, and the whole desktop fades from dusk to day](docs/screenshots/hero.webp)

A tiling desktop is often assembled from parts: a bar, a launcher, a notification daemon, a locker, an
idle manager, a night light. Each has its own config file, its own colours and its own idea of what
"dark mode" means. Posture replaces them with one program that has one settings store and one set of
design tokens. Change the accent or go from dark to light, and every surface follows in the same fade.

[Install](#install) · [Tour](docs/TOUR.md) · [How it compares](#how-it-compares) ·
[Documentation](docs/README.md) · [Roadmap](docs/ROADMAP.md)

## One field for everything

`Super+Space` opens the launcher. It finds apps, open windows, commands, settings and pages in one list,
and settings come with their controls: type `dark` and you get the switch, not a link to a dialog.
`=` calculates, `>` runs a command, and `:` opens a page such as `:wifi`, `:audio` or `:bt`.

![Typing "dark" shows mode, accent, neutral and contrast controls at the bottom of the screen, shown half dark and half light](docs/screenshots/panel.webp)

## Glass that is really there

An app on Wayland cannot see what is behind its own window, so a shell cannot blur or bend it.
The compositor can. On [Poise](https://github.com/meros/poise), Posture says where its glass is and how
it should behave, and the compositor refracts the live desktop through it, video included.

![The Glass page of the settings with presets and sliders, half dark and half light](docs/screenshots/glass.webp)

The same cooperation gives you live windows without a screen capture: Poise draws pinned workspaces and
the bar's previews in place, and they cost Posture nothing while a video plays in them. On sway, the
cards are plain and opaque.

Tests compute the contrast of text through the glass for every combination of mode, accent and contrast
level. Light mode has a lower target at standard contrast, because light glass that shows the wallpaper
cannot also hold dark text at full contrast. High contrast puts the text first in both.

## A lock screen that stands alone

The lock screen is a process separate from the rest of the shell, so a fault in the bar cannot unlock
your session. Password and fingerprint work side by side, and the dialog for administrator rights uses
the same card. If the PAM service that checks your password is missing, Posture refuses to lock and tells
you, instead of locking you out.

![The lock screen: a clock over the wallpaper, and a glass password field](docs/screenshots/lock.webp)

## Notifications that know when to wait

Notifications are grouped by app. While you share your screen or run something fullscreen, Posture holds
them back, then shows one card with what arrived. Urgent ones get through, except from web
browsers, which mark ordinary messages as urgent.

<img src="docs/screenshots/notifications.webp" alt="Three groups of notifications, one of them urgent" width="480">

## The rest of the desktop

- **Bar** with workspaces, live previews on hover, tray, media, battery and clock.
- **Pages** for network, Bluetooth, sound, displays, power, media and clipboard history. Posture's
  history holds text only and is never written to disk.
- **Displays** arranged on live pictures of your screens, and saved as profiles that apply themselves
  when those screens connect.
- **Screenshots** of a region, window or screen, with mark-up and pixelation, **recording** of a region or
  screen, and a chooser with live pictures for [screen sharing](docs/SHARING.md).
- **Dark, light and night light** that can follow the sun. Apps that follow the desktop's colour scheme
  change too.
- **Scriptable settings**: `posture settings get` and `set` reach every setting except the glass.
- **Problem reports** that [stay on your computer](docs/QUALITY.md).

The [tour](docs/TOUR.md) has pictures of most of these.

## How it works

```mermaid
flowchart LR
    subgraph P ["Posture"]
        direction TB
        S["<b>shell</b><br/>bar, launcher, pages,<br/>notifications, settings"]
        I["<b>idle</b><br/>dim, lock, suspend"]
        L["<b>lock</b><br/>password, fingerprint"]
        K["<b>polkit agent</b><br/>administrator rights"]
        I -->|starts| L
    end
    P <-->|"layer-shell, session lock,<br/>sway IPC"| C["<b>Compositor</b><br/>Poise or sway"]
```

One program runs in several roles, with a small separate one for the idle manager. What you see shares a process, and what must not fail with it runs
separately. The shell asks the compositor for features by name, never by version, so it uses what is
there and does without the rest.

Colour, type, spacing and motion come from [design tokens](docs/internals/design-system.md) generated
from a few inputs: mode, accent, neutral, contrast and, if you like, the wallpaper's hues. A lint
rejects anything in the stylesheets that goes around them. The
[architecture page](docs/internals/ARCHITECTURE.md) is the way into the code.

## How it compares

| If you want | Look at |
| --- | --- |
| To pick every part yourself, and script each one | [Waybar](https://github.com/Alexays/Waybar), mako, fuzzel, swaylock and friends |
| A complete shell for niri, Hyprland, sway and others, with plugins and themes | [DankMaterialShell](https://github.com/AvengeMedia/DankMaterialShell) or [Noctalia](https://github.com/noctalia-dev/noctalia) |
| A complete desktop with its own apps | GNOME, KDE Plasma or COSMIC |
| One consistent shell for a sway-style desktop, with a compositor made to match | Posture, with Poise |

Posture is narrower than the other shells on purpose. It has no plugins, and it supports only compositors
that speak sway's IPC. In return it can lean on what the compositor does best.

| Compositor | What you get |
| --- | --- |
| [Poise](https://github.com/meros/poise) | Everything |
| sway | Everything but glass, compositor-drawn transitions, private windows and the wallpaper behind the lock screen |
| SwayFX and others with sway's IPC | As sway, where the needed protocols exist. [Unverified](docs/INSTALL.md#what-you-need) |
| Hyprland, niri, GNOME, KDE | Not supported |

## Install

Posture installs with a NixOS module, on `nixos-unstable` with flakes:

```nix
{
  inputs.posture.url = "github:meros/posture";

  # in your system's modules:
  #   posture.nixosModules.default
  #   { programs.sway.enable = true; programs.posture.enable = true; }
}
```

To use Poise, enable its module in place of sway's. Rebuild, log out, and log in again.

If you have your own sway or Poise config, [Install](docs/INSTALL.md) shows the one line to add and the
programs to turn off. Then run `posture lock --check`, which tells you whether the lock screen's PAM
service exists. It does not test your password.

| Key | What it does |
| --- | --- |
| `Super+Space`, `Super+D` | Launcher |
| `Super+Tab` | Back through your workspaces |
| `Super+F1` | Every key that works |
| `Print` | Screenshot |
| `Super+Ctrl+L` | Lock |
| `Super+Shift+E` | Log out, after a question |

## Status

Posture is young, and versions before 1.0 can change settings between releases. The
[release notes](docs/RELEASE_NOTES.md) always say what to do. Keep your old session in the login screen
until you trust the new one.

Know these limits before you start:

- NixOS only. The Nix-built lock screen does not work with the PAM of other distributions.
- Intel graphics is the reference platform. AMD and NVIDIA are [unverified](docs/INSTALL.md#what-you-need).
- The interface is in English.
- It takes about 1.2 GB in the Nix store, and Nix compiles it on your computer.

The [roadmap](docs/ROADMAP.md) covers the gaps, and what Posture leaves out on purpose.

## Contributing

`nix develop` gives you everything to build, and `dev/check.sh` checks a change.
[CONTRIBUTING.md](CONTRIBUTING.md) has the rest. Report security problems [privately](SECURITY.md).
Much of the code is written with AI.

MIT licensed: see [LICENSE](LICENSE).
