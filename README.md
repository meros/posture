<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/icon-dark.svg">
  <img src="dist/icons/posture.svg" alt="" width="96" height="96">
</picture>

# Posture

A desktop shell for Poise and sway. One program replaces your bar, launcher, notification daemon, lock
screen, idle manager and settings tools. Written in Rust and GTK 4.

![Typing "light" in the launcher brings up the theme controls, and the whole desktop fades from dusk to day](docs/screenshots/hero.webp)

A tiling desktop is often assembled from separate programs. Each has its own config file and its own
colours, so going from dark to light means changing all of them. Posture has one settings store and one
set of design tokens. Change the accent or go from dark to light, and every surface follows in the same fade.

[Install](#install) · [Tour](docs/TOUR.md) · [On sway and SwayFX](#on-sway-and-swayfx) · [How it compares](#how-it-compares) ·
[Documentation](docs/README.md) · [Roadmap](docs/ROADMAP.md)

## One field for everything

`Super+Space` opens the launcher. It finds apps, open windows, commands, settings and pages in one list,
and settings come with their controls: type `light` and you can change the mode right
there.
`=` calculates, `>` runs a command, and `:` opens a page such as `:wifi`, `:audio` or `:bt`.

![Typing "light" in the launcher lists the mode, the night light and its warmth, each with its own switch or value](docs/screenshots/panel.webp)

## Glass drawn by the compositor

An app on Wayland cannot see what is behind its own window, so a shell cannot blur or bend it.
The compositor can. On [Poise](https://github.com/meros/poise), Posture says where its glass is and how
it should behave, and the compositor refracts the live desktop through it, video included.

![The Glass page of the settings over a playing video. The presets change from System to Crystal, Liquid and Frosted, and the video shows through differently in each](docs/screenshots/glass.webp)

Poise also draws pinned workspaces and the bar's previews itself. Posture does not capture or redraw
anything while a video plays in them.

Tests compute the contrast of text through the glass for every combination of mode, accent and contrast
level. Light mode has a lower target at standard contrast, because light glass that shows the wallpaper
cannot also hold dark text at full contrast. High contrast puts the text first in both.

## On sway and SwayFX

You do not need Poise. On sway you have the same bar, launcher, pages, previews and lock screen, on plain
cards. On SwayFX the cards are frosted. Glass, transitions between workspaces, `Super+Tab` and private
windows need Poise.

![A dark desktop on SwayFX: an editor, a book and two notifications over a painted mountain lake](docs/screenshots/swayfx-dark.webp)

| SwayFX, light | sway, dark |
| --- | --- |
| ![Notes, a book and a music player over a painting of a pale sky and green water](docs/screenshots/swayfx-light.webp) | ![An editor beside a painted meadow, and a live preview of workspace 2 above the bar](docs/screenshots/sway-dark.webp) |

| Compositor | What you get |
| --- | --- |
| [Poise](https://github.com/meros/poise) | Everything |
| SwayFX | As sway, with frosted cards, and rounded windows and shadows from its config |
| sway | Everything but glass, transitions, `Super+Tab`, private windows and the wallpaper behind the lock screen |
| Others with sway's IPC | [Unverified](docs/INSTALL.md#what-you-need) |
| Hyprland, niri, GNOME, KDE | Not supported |

[Posture on sway and SwayFX](docs/OTHER_COMPOSITORS.md) has the configs of these pictures to start from.

## A lock screen in its own process

The lock screen is a process separate from the rest of the shell, so a fault in the bar cannot unlock
your session. Password and fingerprint work side by side, and the dialog for administrator rights uses
the same card. If the PAM service that checks your password is missing, Posture refuses to lock and tells
you, instead of locking you out.

![The lock screen: a clock over the wallpaper, and a glass password field](docs/screenshots/lock.webp)

## Notifications wait while you share your screen

Notifications are grouped by app. While you share your screen or run something fullscreen, Posture holds
them back, then shows one card with what arrived. Urgent ones get through, except from web
browsers, which mark ordinary messages as urgent.

<img src="docs/screenshots/notifications.webp" alt="Three groups of notifications, one of them urgent" width="480">

## The rest of the desktop

- **Bar** with workspaces, live previews on hover, tray, media, battery and clock.
- **Pages** for network, Bluetooth, sound, displays, power, media and clipboard history. Posture's
  history holds text and pictures, and is never written to disk.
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

One program runs in several roles, with a small separate one for the idle manager. The
bar, launcher and notifications share a process. The idle manager, the lock screen and the password dialog
run separately, so a crash in the shell does not affect them. The shell asks the compositor for features by name, never by version, so it uses what is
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
that speak sway's IPC. In return it can use what only Poise offers, such as glass and live previews that
cost nothing.

## Install

Posture installs with a NixOS module, on stable NixOS or `nixos-unstable`, with flakes:

```nix
{
  inputs.posture.url = "github:meros/posture";
  inputs.posture.inputs.nixpkgs.follows = "nixpkgs";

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
| `Super+Tab` | Back through your workspaces, on Poise |
| `Super+F1` | Every key that works |
| `Print` | Screenshot |
| `Super+Ctrl+L` | Lock |
| `Super+Shift+E` | Log out, after a question |

## Status

Posture is young, and versions before 1.0 can change settings from one to the next. The
[release notes](docs/RELEASE_NOTES.md) always say what to do. Keep your old session in the login screen
until you trust the new one.

Know these limits before you start:

- NixOS only. The Nix-built lock screen does not work with the PAM of other distributions.
- Intel graphics is the reference platform. AMD and NVIDIA are [unverified](docs/INSTALL.md#what-you-need).
- The interface is in English.
- Nix compiles it on your computer, which takes some minutes, and it needs [up to 1.2 GB](docs/INSTALL.md#what-you-need)
  in the Nix store. There is no binary cache and no release yet.

The [roadmap](docs/ROADMAP.md) covers the gaps, and what Posture leaves out on purpose.

## Contributing

`nix develop` gives you everything to build, and `dev/check.sh` checks a change.
[CONTRIBUTING.md](CONTRIBUTING.md) has the rest. Report security problems [privately](SECURITY.md).
Much of the code is written with AI.

MIT licensed: see [LICENSE](LICENSE).
