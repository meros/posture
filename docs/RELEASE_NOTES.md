# Release notes

Newest first. Each version starts with what you must do.

## What a version number means

- **Middle number (0.1 to 0.2)**: Posture is young, so versions start with 0. This number rises
  when you may need a change. Anything removed or changed in meaning is under "What you must do".
- **Last number (0.1.1)**: It goes up for fixes only. Your settings, `posture` commands, key
  bindings, and NixOS module options keep working.
- **Poise pair**: [Poise](https://github.com/meros/poise) and Posture update apart. Posture asks
  what the compositor can do and never compares versions. Each release lists the tested pair.
- **Tags and `main`**: A tag never moves. `main` is newer and passes the same automatic checks,
  but has been used less. Fixes go into the next version, not older ones. No support is promised.

## 0.1.0 (not released yet)

These notes grow with `main` until there is a tag.

The first release of Posture, a desktop shell in one Rust and GTK 4 program for sway-compatible
Wayland compositors. It is for people with a tiling desktop on sway or Poise on NixOS who want one
program and one look instead of a bar, a launcher, a notification daemon, a locker, and more.
Tested together with Poise 0.10.0.

### What you must do

- **New users**: Nothing.
- **Upgrading from swaypplet**: That was its name until December 2026. It copies your old settings
  at first start. Use `posture` and `programs.posture` in your config.
- **Builds from `main` in December 2026**: The TV cast, the VNC screen, the task board, the
  separate launcher window, and the command `posture bar` are gone. The bar is part of `posture`.
- **Workspaces named like `5:t2a`**: They had a coloured dot, a name such as `2¹` and a `T2` on their
  notifications. They are workspaces like any other now, and none has a built-in name. Give yours names
  in the setting `names.workspaces`.
- **`look.wallpaper_on_battery`**: Replaced by the [battery saver](SETTINGS.md#battery), which has a
  switch. Posture moves an old value over by itself, with the same effect.
- **`Super+Tab`**: The switcher is Poise's now, as `poise_workspace_switcher next`. The shipped keys
  for Poise have it. Take `posture-jump`, `posture jump` and the mode `posture-jump` out of a
  config of your own. On sway there is no switcher from Posture.
- **`posture` with an unknown word**: In a terminal it now says so and ends with 2. It used to open or close
  the launcher. A key binding with an unknown word still does.
- **Video wallpaper and the lock screen**: in Poise the video plays on behind the lock screen.
- **Logging out of sway**: a quick logout and login no longer saves a crash report, and the new session
  starts with services of its own. Units that you write yourself need no change if they have
  `PartOf=graphical-session.target` and `WantedBy=graphical-session.target`, as the module's do.
- **Video wallpaper on sway**: HD video has the right colours.
- **Any video as the wallpaper**: choose a video by itself in Settings; it no longer needs a picture beside
  it. The page says what plays and whether the graphics card or the processor decodes it.
- **Video wallpaper**: Posture plays it itself now, so mpvpaper can go from your packages. Your choice of
  wallpaper stays. A build without Nix needs FFmpeg and libva with their headers, or
  `cargo build --no-default-features`, which leaves the video wallpaper out.
- **Your own folders**: Screenshots, recordings and wallpapers follow your folders for pictures and videos
  (`xdg-user-dirs`), such as `~/Bilder`. Files that are in `~/Pictures` and `~/Videos` stay there.
- **NixOS module**: Nothing to do. `systemd.user.services.posture-idle.enable = false` and the same for
  `posture-polkit-agent` still work; `programs.posture.idle.enable` and `polkitAgent.enable` are the new
  way. `keys.enable` and `shareChooser.enable` turn off two more parts. The keys for sway are
  now included with a condition, so a user who masks Posture keeps sway's own.
- **`overlays.default`**: Builds Posture with your nixpkgs. It used to bring the package that was built
  with Posture's own, which is `posture.packages.${system}.posture`.

### What you get

- **Launcher and bar**: Launcher and control panel in one search field (`Super+Space`),
  and a bar with workspaces, tray, media, battery, and clock.
- **Commands**: After `>` the launcher completes [commands, files and folders](LAUNCHER.md#commands) with
  `Tab`, and the options of programs when fish or bash-completion is installed. A command starts in your
  home folder.
- **Windows you put away**: A window in the scratchpad has a mark in the bar. A click brings it back, and
  another puts it away. `posture scratchpad` shows them all, for a key of your own. The launcher finds
  them by title or app. On Poise the window moves to its mark, and comes out of it.
- **Pins**: A workspace or a part of a window stays in sight in a corner, live.
- **Notifications**: Grouped notifications with quiet hours, held while you share your screen.
- **Lock and idle**: Lock screen with password and fingerprint, idle manager, and a password
  dialog for administrator rights.
- **Capture and sharing**: Screenshots, recording, and a chooser for screen sharing.
- **Settings and look**: Light and dark, night light, settings in the shell, display profiles.
- **Hidden Wi-Fi networks**: Join one by its name, under the list of networks.
- **Company and university Wi-Fi**: Sign in with your user name. Posture checks that the network is
  the real one before it sends your password.
- **VPN from a file**: Add a WireGuard or an OpenVPN file on the Network page, which says what is in it
  first and runs nothing from it. Details of a VPN has its server, and Remove.
- **Default apps**: Settings › Apps chooses the browser and the apps for email, folders, pictures, videos,
  music, PDF, text and the terminal. Other lines in `mimeapps.list` stay as they are, and a reset takes
  back only what you chose there.
- **Apps that open at login**: An app's own "open at login" switch works. Posture asks once, and
  [opens them from your next login](INSTALL.md#apps-that-open-at-login). Settings › Apps lists them with a
  switch each, and adds others.
- **On Poise**: Glass, transitions, and live pictures drawn by the compositor. The titles of tabs stay
  readable when the battery saver turns a light desktop dark. Tabs have the shape, the edge and the font
  of the popups on a Poise with `title_styles`, and no glass while the battery saver has it off.
- **Readable text**: Text on opaque cards, at high contrast, and in what the compositor draws has a contrast of
  at least 4.5:1, urgent titles too. High contrast no longer has paler secondary text than standard in light mode.
- **Screen readers**: Every control in the settings and in the launcher's pages has a name, and a slider
  says its value in words.
- **Escape in the settings**: Closes the menu or the form that is open first, and only then the settings.
  "Browse…" for a wallpaper brings you back to the settings, also when you choose nothing.
- **The settings pages**: In four groups, in the order people look for them. Alerts is now Notifications,
  Input is Keyboard & pointer, Idle & Lock is Lock & sleep, and Quality is Troubleshooting. A search
  finds them by the old names too, and the settings file, the prefixes and the `posture` commands are
  as before. The settings open on the page you had open last.
- **Sound in the settings**: A page with your speakers, microphones, apps and volume keys. The microphone of a
  Bluetooth headset is in the list also while the headset plays music, and one press changes it to calls.
- **Bluetooth in the settings**: A page to pair, rename and forget devices, and to say which ones connect by
  themselves. When Bluetooth cannot be used it says why, with a button for what can be done.
- **Passwords for networks and VPNs**: When one needs a password, Posture asks on a card. With `nm-applet`
  running it does not. To turn it off: `network.ask_passwords`.
- **Network in the settings**: Saved networks, cables and adapters moved there from the launcher's Wi-Fi
  page, beside each connection's addresses and DNS servers to copy. The page follows NetworkManager when
  it stops and starts, and the Wi-Fi in use stays in view beside a cable.
- **Reports**: Crash and problem reports stay on your computer. Their logs do not name your computer,
  your networks or who wrote to you.
- **Copy as Nix**: Rounds your place to whole degrees, and says when the serial numbers of your screens
  are in the copy. Names with a space or a colon, such as `19:wb`, are written so that Nix can read them.

More pictures: [TOUR.md](TOUR.md).

### What it needs

- **System**: NixOS, the current stable release or `nixos-unstable`, with flakes, plus Poise or sway.
- **Network and Bluetooth**: NetworkManager for the network page and BlueZ for the Bluetooth page.
  The module turns on neither.
- **Disk and build**: About 1.2 GB in the Nix store. There is no binary cache, so Nix compiles it
  on your computer.

### Known limits

- **Graphics**: Tested with Intel graphics on NixOS, partly in virtual machines. AMD and NVIDIA
  are not tested.
- **Other distributions**: Not supported. The lock screen from Nix does not work with their PAM.
- **Sway**: Cards are plain and opaque, with no glass, workspace transitions or
  `Super+Tab` switcher. Screen sharing and the sound and brightness keys are not tested on sway.
- **SwayFX and others**: SwayFX is not tested. Hyprland, niri, GNOME, and KDE are not supported.
- **Display profiles**: A screen change by a command, such as `swaymsg output`, within five seconds
  after a config reload can be undone once by the profile. The Displays page is not affected.
- **Clipboard history**: Gone after a restart, on purpose.
- **Login and users**: The login screen and switching users are in the code, but not supported.
- **Face unlock**: Needs a camera service that is not published.
- **Language and extensions**: English only. No plugins.

### Install, and go back

```nix
inputs.posture.url = "github:meros/posture";
inputs.posture.inputs.nixpkgs.follows = "nixpkgs";
# modules: posture.nixosModules.default  and
#   { programs.sway.enable = true; programs.posture.enable = true; }
```

Rebuild, then log out and in. Check the lock before you need it: `posture lock --check` and
`loginctl lock-session`. To go back, remove the module or choose the generation before in the boot
menu, and log in again. Full steps, and what to turn off in a sway config of your own:
[INSTALL.md](INSTALL.md).
