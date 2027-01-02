# Install Posture

How to put Posture on a NixOS computer, check it, update it and take it off again. Keep your old
session in the login screen until you trust the new one.

## What you need

- NixOS with flakes, on the current stable release or `nixos-unstable`.
- A compositor that speaks sway's IPC, such as [Poise](https://github.com/meros/poise) or sway.
- NetworkManager for the network page and BlueZ for the Bluetooth page. Posture's module turns on
  neither.
- Time for the first build. There is no binary cache, so Nix compiles Posture on your computer: six and a
  half minutes on one with four processors. Later versions compile only what changed.
- About 1.2 GB in the Nix store. Most of it is GTK 4 and what GTK needs, which you share with your other
  GTK apps when Posture [uses your nixpkgs](#which-nixpkgs).

| | Support |
|---|---|
| Distribution | NixOS. [Other distributions](#without-nixos) are not supported |
| Intel graphics | The reference platform |
| AMD and NVIDIA graphics | Unverified |
| Poise | Everything, including glass and transitions |
| sway | Supported, without glass, transitions or the `Super+Tab` switcher; cards are plain and opaque. Brightness keys and dimming are unverified |
| SwayFX | As sway, with [frosted cards](OTHER_COMPOSITORS.md) |
| Others with sway's IPC | Unverified. Cards are plain and opaque |
| niri, Hyprland, GNOME, KDE | Not supported |
| Login screens | greetd and SDDM are tested. Others are unverified |

*Unverified* means that nothing rules it out, but nobody checks it as part of the project. Expect to
find problems first.

## Install

1. Add Posture to your flake and turn it on:

   ```nix
   {
     inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
     inputs.posture.url = "github:meros/posture";
     inputs.posture.inputs.nixpkgs.follows = "nixpkgs";

     outputs = { nixpkgs, posture, ... }: {
       nixosConfigurations.my-computer = nixpkgs.lib.nixosSystem {
         modules = [
           ./configuration.nix
           posture.nixosModules.default
           {
             programs.sway.enable = true;      # or Poise's module
             programs.posture.enable = true;
           }
         ];
       };
     };
   }
   ```

2. If you have a sway or Poise config of your own, [prepare it](#with-your-own-compositor-config).

3. Run `sudo nixos-rebuild switch`, log out, and log in again. The bar is at the bottom of the
   screen, and `Super+Space` opens the launcher.

4. [Check the lock screen](#check-the-lock-before-you-need-it) before you rely on it.

Glass needs no setup. Posture asks the compositor whether it can draw it, and configures it on
Poise.

### Which nixpkgs

The `follows` line builds Posture with the nixpkgs of your system. Its libraries are then the ones you
have already, and the lock screen is as new as the PAM modules it loads from your system. Every week a
test installs Posture this way with the current stable NixOS and with `nixos-unstable`, and locks and
unlocks it.

Without the line, Posture is built with the nixpkgs in its own lock file, which every change is tested
with. Then update Posture together with your system: a lock screen built with an older C library than your
PAM modules could refuse the right password. The module warns when it is built with an older one.

## Check the lock before you need it

```sh
posture lock --check      # is the PAM service posture-lock there?
loginctl lock-session     # lock
```

`--check` finds out whether the PAM service exists. It does not test your password or your PAM
setup, so lock once and unlock with your password too.

If the lock screen ever fails, switch to a text console with `Ctrl+Alt+F3`, log in, and run
`loginctl unlock-session` with the number of the session that `loginctl` lists.

### Without a password

The screen locks after five minutes, before every sleep, and when you switch to a text console.

- An account whose password is empty opens the lock with any character and `Enter`, as it can log in at a
  text console, also when it has a fingerprint reader or a security key. To refuse that, set
  `security.pam.services.posture-lock.allowNullPassword = false`.
- An account with no password at all, such as one that is only ever logged in automatically, has no
  password to open it with. Posture cannot see that from inside the session, so it locks. Set a password,
  or on a kiosk turn the idle manager off: `programs.posture.idle.enable = false;`.

### Fingerprints

A fingerprint reader works on the lock screen when `services.fprintd.enable` is on and your finger is
enrolled with `fprintd-enroll`.

## With your own compositor config

Sway's default config and Poise's built-in one work as they are. If you have your own
`~/.config/sway/config`, two things need attention. There is also [a config to start
from](OTHER_COMPOSITORS.md#a-config-for-sway), for sway and for SwayFX.

**Include the system's snippets.** They start systemd's `graphical-session.target`, which starts
Posture, and they bring Posture's keys. For sway, add this line unless it is there:

```
include /etc/sway/config.d/*
```

For Poise, add this one:

```
include /etc/poise/config.d/*.conf
```

When a key is bound twice, the last line counts. Put the `include` above your own keys to keep them, and
bind a key that Posture also uses with `--no-warn`. Without it sway shows "There are errors in your config
file" at every login:

```
bindsym --no-warn Mod4+d exec my-launcher
```

Home Manager's sway module starts the target without the include, but you still need it for the keys.

**Turn off what Posture replaces.** Two programs doing the same job get in each other's way:

| If you have | Do this |
|---|---|
| A `bar { }` block, Waybar | Remove it |
| mako, dunst, swaync | Stop it. Only one program can show notifications |
| swayidle, or swaylock started by swayidle | Stop it, or turn off Posture's idle manager |
| A polkit agent (`polkit-gnome`, `lxqt-policykit`) | Stop it, or turn off Posture's. Only one can ask for the password |
| kanshi | Stop it if you save display profiles in Posture |
| `dex`, or `exec` lines for apps that also open at login by themselves | [Remove them](#apps-that-open-at-login), or say "Not now" when Posture asks |

**Keep what you like better.** Every optional part has a switch in the module, and all are on:

```nix
programs.posture = {
  idle.enable = false;          # dim, lock, turn the screen off, suspend
  polkitAgent.enable = false;   # the password dialog for administrator rights
  keys.enable = false;          # the keys below
  shareChooser.enable = false;  # the chooser for screen sharing
};
```

Without Posture's idle manager, `Super+Ctrl+L` and the launcher's Lock do nothing and the computer does
not lock before it sleeps, unless your own idle manager answers logind's lock and sleep signals. In
swayidle those are the events `lock` and `before-sleep`, and both can run `posture lock`.

## Apps that open at login

An app with a switch such as "open at login" writes a file to `~/.config/autostart`. Posture opens those
apps when you log in, once you have said yes. It asks one time, in a notification that stays, when there is
such a file: "3 apps want to open when you log in", with their names. Your answer counts from your next
login. "Not now" is an answer too, and Posture does not ask again. To change it, or to choose the apps one by
one, open Settings › [Apps](SETTINGS.md#apps). In a terminal:

```sh
posture settings set startup.apps true     # or false
```

`programs.posture.settings.startup.apps` answers for everybody on the computer, and then nobody is asked.

- **Opened twice?** Posture cannot see apps that your compositor's config starts. Take `dex --autostart` and
  the `exec` lines for the same apps out of it. When systemd's `xdg-desktop-autostart.target` is part of
  your session already (Home Manager's `xdgAutostart`, uwsm), Posture leaves the apps to it and does not
  ask.
- **The system's own entries open too**, those in `/etc/xdg/autostart` and the like, because systemd starts
  all or none. Some do what Posture does: a polkit agent, a notification service, `nm-applet`,
  `blueman-applet`. Turn one off in Settings › Apps, or put a file with the same name in your own folder:

  ```sh
  printf '[Desktop Entry]\nHidden=true\n' > ~/.config/autostart/blueman.desktop
  ```

- Restarting or updating Posture opens and closes nothing. When you log out, the apps close.

## More than one user

The module turns Posture on for everybody who logs in to sway or Poise on the computer. Each user has
their own settings. Somebody who does not want it runs this once:

```sh
systemctl --user mask --now posture posture-idle posture-polkit-agent
swaymsg reload
```

On sway, Posture's keys go away with it and sway's own bar comes back. On Poise its keys stay bound and do
nothing, so bind them again in your config. This turns Posture on again:

```sh
systemctl --user unmask posture posture-idle posture-polkit-agent
systemctl --user start posture posture-idle posture-polkit-agent
swaymsg reload
```

## Keys

Posture's `Super+D`, `Super+Space` and `Super+Shift+E` replace what sway's default config has on them: its
menu, moving the focus between tiled and floating windows, and its question before it exits.

`Super` is the key with the logo. `Super+F1` shows every key that works, including your own.

| Key | What it does |
|---|---|
| `Super+Space`, `Super+D` | Open the [launcher](LAUNCHER.md) |
| `Super+Tab` | On Poise: go to the workspace you came from. Hold `Super` and press `Tab` again to go further back |
| Volume, mute and brightness keys | Change volume and brightness, also on the lock screen |
| `Print` | Take a screenshot: drag a region, or press `Enter` for the whole screen |
| `Super+Ctrl+L` | Lock |
| `Super+Shift+E` | Log out, after a question |
| `Super+F1` | Show or hide the list of keys |

The module writes them to `/etc/sway/config.d/posture.conf` and `/etc/poise/config.d/posture.conf`. The
keys for what only Poise has, such as `Super+Tab`, come from a second file, `posture-poise.conf`.
[COMMANDS.md](COMMANDS.md) has what else you can bind.

While a layout without Latin letters is on, such as Russian or Greek, the keys with a letter do nothing.
`Super+Space` and `Super+F1` still work. To bind the others by their place on the keyboard, have a Latin
layout first (`xkb_layout us,ru`) and put this in your own config:

```
bindsym --to-code Mod4+d nop posture toggle
bindsym --to-code --inhibited Mod4+Ctrl+l exec loginctl lock-session
bindsym --to-code Mod4+Shift+e nop posture page logout
```

## Change the settings

Open the launcher and press the gear, or type the name of a setting.
[SETTINGS.md](SETTINGS.md) covers every setting, the file they are saved in, and
`programs.posture.settings`, which sets the defaults for everybody on the computer.

## Update and pin

Run `nix flake update posture` and rebuild. The running shell stays the old one until you log in
again, or until you restart it:

```sh
systemctl --user restart posture
```

`posture --version` says which version is installed.

There is no release yet: `github:meros/posture` follows `main`. To stay on one version, add a commit:

```nix
inputs.posture.url = "github:meros/posture/<commit>";
```

`nix flake update` then leaves it alone. To move, read "What you must do" in the
[release notes](RELEASE_NOTES.md), change the commit and rebuild. Do not stay on one commit for long while
your system moves on, [unless Posture uses your nixpkgs](#which-nixpkgs).

## Remove

Remove `programs.posture.enable`, or choose the previous generation in the boot menu, and log in
again. To remove your settings, the saved reports and the cache as well:

```sh
rm -r ~/.config/posture ~/.local/state/posture ~/.cache/posture
```

While it ran, Posture passed its light or dark mode and accent on to other apps through GNOME's settings
(["Apps follow the shell's appearance"](SETTINGS.md#appearance)). They stay as they were last. This puts
GNOME's defaults back:

```sh
dconf reset /org/gnome/desktop/interface/color-scheme
dconf reset /org/gnome/desktop/interface/accent-color
dconf reset /org/gnome/desktop/interface/gtk-theme
dconf reset /org/gnome/desktop/interface/enable-animations
dconf reset /org/gnome/desktop/a11y/interface/high-contrast
dconf reset /org/gnome/desktop/a11y/interface/reduced-motion
```

## When something is wrong

```sh
systemctl --user status posture posture-idle posture-polkit-agent
journalctl --user -b -t posture -t posture-idle -t posture-polkit-agent
```

- **Nothing starts.** If `systemctl --user status graphical-session.target` says "inactive", your
  compositor config does not start the target:
  [include the system's snippets](#with-your-own-compositor-config). The message
  `ConditionEnvironment=SWAYSOCK was not met` has the same cause.
- **Icons are empty boxes.** If `fc-list | grep "Nerd Font"` finds nothing, the module is not on, or
  `fonts.fontconfig` is off.
- **The screen does not lock.** Without the PAM service `posture-lock`, no password could unlock the
  screen, so Posture does not lock and says why in a notification. `posture lock --check` tells you
  whether the service is there.

[QUALITY.md](QUALITY.md) describes how to save a report of a problem.

## What the module sets up

| Part | What it is for |
|---|---|
| `posture.service` | Bar, launcher, panel and notifications |
| `posture-idle.service` | Dims, locks, turns the screen off, and suspends, as shipped on battery only. Also locks before every sleep |
| `posture-polkit-agent.service` | The password dialog for administrator rights |
| `posture-wallpaper-video.service` | Plays a [video wallpaper](SETTINGS.md#appearance). Made when you pick one. It has no network, and reads no other file of yours |
| `posture-autostart.target` | [Apps that open at login](#apps-that-open-at-login). Posture starts it once in a session, after your yes |
| `posture-crash-report.service` | Saves a report of a crash on this computer. Nothing is sent |
| PAM service `posture-lock` | Checks the password on the lock screen |
| Fonts | The icons are characters of a Nerd Font |
| PipeWire, UPower, dconf, polkit | Sound, battery, light and dark mode in apps, administrator rights |
| The screen sharing chooser | Lets you pick [what to share](SHARING.md) |

The services start only in a session whose compositor speaks sway's IPC, so a GNOME or Plasma login on
the same computer has none of them.

## Not turned on by the module

- **Face unlock and the card for `sudo` in a terminal** need services that Posture does not contain, and
  none is published yet. [Face unlock and sudo](AUTH_PROVIDERS.md) says how to turn one on, and how to
  write one.
- **The login screen** (`posture greet`), fingerprints on it, and switching between users exist in the
  code, but nobody outside the project has reviewed them. The module leaves them off, and they are
  not supported.

## Without NixOS

Other distributions are not supported, and nobody has tried one. The package from Nix does not work there:
its lock screen cannot use another distribution's PAM.

Somebody who wants to package Posture for one builds it with Cargo and copies `posture` and
`posture-idle` from `target/release` to `PREFIX/bin`. Then `dist/install.sh PREFIX` adds the user services,
the keys and the short commands. It is the script the Nix package uses too, and not an installer: it
compiles nothing and sets up no PAM. The system has to provide a PAM service named
`posture-lock`, polkit, and the fonts Ubuntu Sans Nerd Font, Ubuntu Sans and JetBrains Mono. Include
`PREFIX/share/posture/sway/posture.conf` in the compositor's config for the keys, and on Poise also
`posture-poise.conf` beside it.
