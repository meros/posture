# Posture documentation

New here? Start with the [README](../README.md) and the [tour](TOUR.md), then [Install](INSTALL.md).

## Use it

| Page | For |
|---|---|
| [Tour](TOUR.md) | What each part looks like |
| [Install](INSTALL.md) | Installing on NixOS, keys, checking the lock, updating, and what to do when something is wrong |
| [On sway and SwayFX](OTHER_COMPOSITORS.md) | What you get without Poise, and a config to start from |
| [Launcher](LAUNCHER.md) | What you can type, and how results are ordered |
| [Settings](SETTINGS.md) | The settings window, the file behind it, scripts and display profiles |
| [Modules](MODULES.md) | Adding your own icon and page, from a file and a script |
| [Screen sharing](SHARING.md) | Choosing what to share in a call |
| [Face unlock and sudo](AUTH_PROVIDERS.md) | Turning on a camera service or the card for `sudo`, on a computer that has one |
| [Commands](COMMANDS.md) | Every `posture` command, for keys and scripts |
| [Problem and crash reports](QUALITY.md) | What is saved, where, and that nothing is sent |
| [Release notes](RELEASE_NOTES.md) | What changed in each version, and what to do |
| [Roadmap](ROADMAP.md) | Known gaps, and what is left out on purpose |

## Work on it

Start with [CONTRIBUTING.md](../CONTRIBUTING.md) and [Architecture](internals/ARCHITECTURE.md).

| Page | For |
|---|---|
| [Architecture](internals/ARCHITECTURE.md) | The processes, the layers, and where to change what |
| [Developing](internals/DEVELOPMENT.md) | Building, checks, taking pictures of a change, the crate layout |
| [Design system](internals/design-system.md) | Tokens, glass, contrast, components and the lint |
| [Icon](internals/ICON.md) | What it means, its grid, colours and files |
| [Motion](internals/MOTION.md) | The curves and durations |
| [Settings store](internals/SETTINGS_STORE.md) | How a setting is saved and reaches its reader, and adding one |
| [Bar](internals/BAR.md) | The rules for what the bar shows |
| [Password card](internals/AUTH_CARD.md) | The card shared by the lock screen, login screen and password dialog |
| [Face protocol](protocols/FACE.md), [sudo card protocol](protocols/SUDO_CARD.md) | Writing a face service, or a PAM module that uses the card |
| [Face protocol 2, a draft](protocols/FACE2.md) | What comes after version 1. Nothing speaks it yet |
| [Lock transition](internals/LOCK_TRANSITION.md) | The cross-fade between desktop and lock screen |
| [Live pictures](internals/LIVE_PICTURES.md) | Windows shown live, and what keeps them cheap |
| [Leaks](internals/LEAKS.md) | Keeping a long-running GTK program from growing |

## Writing these pages

A page describes Posture as it is, in the present tense. Dates, test results and the story behind a
change belong in the pull request; the release notes are the one dated page. A page is for users or for
developers, and `internals/` holds the second kind.
