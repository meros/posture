# Install Posture

How to put Posture on a NixOS computer, check it, update it and take it off again. Keep your old
session in the login screen until you trust the new one.

## What you need

- NixOS with flakes, on `nixos-unstable`.
- A compositor that speaks sway's IPC, such as [Poise](https://github.com/meros/poise) or sway.
- NetworkManager for the network page and BlueZ for the Bluetooth page. Posture's module turns on
  neither.
- About 1.2 GB in the Nix store. There is no binary cache, so Nix compiles Posture on your computer.

| | Support |
|---|---|
| Distribution | NixOS. [Other distributions](#without-nixos) are not supported |
| Intel graphics | The reference platform |
| AMD and NVIDIA graphics | Unverified |
| Poise | Everything, including glass and transitions |
| sway | Supported, without glass, transitions or the `Super+Tab` switcher; cards are plain and opaque. Volume and brightness keys and screen sharing are unverified |
| SwayFX and others with sway's IPC | Unverified. No glass; cards are plain and opaque |
| niri, Hyprland, GNOME, KDE | Not supported |

*Unverified* means that nothing rules it out, but nobody checks it as part of the project. Expect to
find problems first.

## Install

1. Add Posture to your flake and turn it on:

   ```nix
   {
     inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
     inputs.posture.url = "github:meros/posture";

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

   Do not make Posture use your own nixpkgs with `follows`. It is built and checked with the nixpkgs
   in its own lock file.

2. If you have a sway or Poise config of your own, [prepare it](#with-your-own-compositor-config).

3. Run `sudo nixos-rebuild switch`, log out, and log in again. The bar is at the bottom of the
   screen, and `Super+Space` opens the launcher.

4. [Check the lock screen](#check-the-lock-before-you-need-it) before you rely on it.

Glass needs no setup. Posture asks the compositor whether it can draw it, and configures it on
Poise.

### Stay on one version

`github:meros/posture` follows `main`. To stay on one version, add a release's tag or a commit:

```nix
inputs.posture.url = "github:meros/posture/<tag or commit>";
```

Neither ever moves, so `nix flake update` leaves it alone. To move to another version, read "What you
must do" in the [release notes](RELEASE_NOTES.md), change it and rebuild. The notes name the
Poise version that goes with each release.

## With your own compositor config

Sway's default config and Poise's built-in one work as they are. If you have your own
`~/.config/sway/config`, two things need attention.

**Include the system's snippets.** They start systemd's `graphical-session.target`, which starts
Posture, and they bring Posture's keys. For sway, add this line unless it is there:

```
include /etc/sway/config.d/*
```

For Poise, add this one:

```
include /etc/poise/config.d/*.conf
```

When a key is bound twice, the last line counts. Put the `include` above your own keys to keep them.
Home Manager's sway module starts the target without the include, but you still need it for the keys.

**Turn off what Posture replaces.** Two programs doing the same job get in each other's way:

| If you have | Do this |
|---|---|
| A `bar { }` block, Waybar | Remove it |
| mako, dunst, swaync | Stop it. Only one program can show notifications |
| swayidle, or swaylock started by swayidle | Stop it, or turn off Posture's idle manager |
| A polkit agent (`polkit-gnome`, `lxqt-policykit`) | Stop it, or turn off Posture's. Only one can ask for the password |
| kanshi | Stop it if you save display profiles in Posture |

To keep your own idle manager or password dialog, turn off Posture's:

```nix
systemd.user.services.posture-idle.enable = false;          # dim, lock, suspend
systemd.user.services.posture-polkit-agent.enable = false;  # the password dialog
```

Without Posture's idle manager, `Super+Ctrl+L` and the launcher's Lock do nothing and the computer does
not lock before it sleeps, unless your own idle manager answers logind's lock and sleep signals. In
swayidle those are the events `lock` and `before-sleep`, and both can run `posture lock`.

## Keys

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
  password to open it with. Posture cannot see that from inside the session, so it locks. Set a password, or on a kiosk turn the
  idle manager off: `systemd.user.services.posture-idle.enable = false;`.

### Fingerprints

A fingerprint reader works on the lock screen when `services.fprintd.enable` is on and your finger is
enrolled with `fprintd-enroll`.

## Change the settings

Open the launcher and press the gear, or type the name of a setting.
[SETTINGS.md](SETTINGS.md) covers every setting, the file they are saved in, and
`programs.posture.settings`, which sets the defaults for everybody on the computer.

## Update

Run `nix flake update posture` and rebuild. The running shell stays the old one until you log in
again, or until you restart it:

```sh
systemctl --user restart posture
```

`posture --version` says which version is installed.

## Go back

Remove `programs.posture.enable`, or choose the previous generation in the boot menu, and log in
again. To remove your settings and the saved reports as well:

```sh
rm -r ~/.config/posture ~/.local/state/posture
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
| `posture-idle.service` | Dims, locks, turns the screen off, and suspends on battery. Also locks before every sleep |
| `posture-polkit-agent.service` | The password dialog for administrator rights |
| `posture-wallpaper-video.service` | Plays a [video wallpaper](SETTINGS.md#appearance). Made when you pick one, and only with mpvpaper installed |
| `posture-crash-report.service` | Saves a report of a crash on this computer. Nothing is sent |
| PAM service `posture-lock` | Checks the password on the lock screen |
| Fonts | The icons are characters of a Nerd Font |
| PipeWire, UPower, dconf, polkit | Sound, battery, light and dark mode in apps, administrator rights |
| The screen sharing chooser | Lets you pick [what to share](SHARING.md) |

The services start only in a session whose compositor speaks sway's IPC, so a GNOME login on the same
computer stays as it is.

## Not turned on by the module

- **Face unlock and the card for `sudo` in a terminal** need services that Posture does not contain, and
  none is published yet. [Face unlock and sudo](AUTH_PROVIDERS.md) says how to turn one on, and how to
  write one.
- **The login screen** (`posture greet`), fingerprints on it, and switching between users exist in the
  code, but nobody outside the project has reviewed them. The module leaves them off, and they are
  not supported.

## Without NixOS

Other distributions are not supported: the lock screen from Nix does not work with another
distribution's PAM.

To package Posture for one, build it with Cargo and copy `posture` and `posture-idle` from
`target/release` to `PREFIX/bin`. Then run `dist/install.sh PREFIX`, which adds the user services, the keys and the short commands. The system has to provide a PAM service named
`posture-lock`, polkit, and the fonts Ubuntu Sans Nerd Font, Ubuntu Sans and JetBrains Mono. Include
`PREFIX/share/posture/sway/posture.conf` in the compositor's config for the keys, and on Poise also
`posture-poise.conf` beside it.
