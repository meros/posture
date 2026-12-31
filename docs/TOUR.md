# Tour of Posture

What each part of Posture looks like and what it is for. [INSTALL.md](INSTALL.md) has the way to get
it, and [SETTINGS.md](SETTINGS.md) everything you can change.

## The launcher

`Super+Space` opens one search field for apps, windows, settings and pages. Type the name of a
setting and its controls appear, so you can change it and watch the desktop follow. 

<img src="screenshots/panel.webp" width="100%" alt="Typing light in the launcher lists the mode, the night light and its warmth, each with its own switch or value">

Start with `=` for the calculator. `Enter` copies the answer and keeps it in the list of recent sums.
[LAUNCHER.md](LAUNCHER.md) has everything else the field understands.

<img src="screenshots/calc.webp" width="480" alt="The launcher's calculator showing 1080 as the answer to (1920/16)*9">

## The bar

The start button and the workspaces are on the left. You can name a workspace, and pointing at one
shows a live picture of it. Windows that you put away in the scratchpad have a mark beside the workspaces:
click it and the window comes back, click again and it is put away. App tray icons, media, battery and the clock are on the right.

<img src="screenshots/bar.webp" width="480" alt="The right end of the bar in dark and in light mode">

## Pins

Keep a workspace, or a part of a window, in sight as a small live picture in a corner of the screen:
`posture pin` pins the workspace you are on, and `posture pin region` a part of a window.

## Notifications

Notifications are grouped by app, and an urgent one stands out. Posture holds them back while you share
your screen or run an app in full screen, and one card tells you afterwards what arrived. Urgent
notifications show anyway, except from web browsers, which mark ordinary messages as urgent.

The list in the panel survives a restart of Posture. It is kept in memory, never on disk, and is gone
when you log out.

<img src="screenshots/notifications.webp" width="480" alt="Notifications grouped by app, one of them urgent">

## Volume, brightness and Caps Lock

The volume and brightness keys show a small card with the level, and Caps Lock shows one when it is
switched. The level can appear in the bar instead.

On Poise the same card says which layout a workspace has when you change it, with a small drawing of it, and
why a layout key did nothing.

<img src="screenshots/osd.webp" width="480" alt="The small card that appears when Caps Lock is switched">

## Sound

Choose where sound comes out and set the volume of each app. A Bluetooth headset is for music at its best
sound or for calls with its microphone, and "Test microphone" shows the level. The settings have the same
on the page Sound.

<img src="screenshots/audio.webp" width="480" alt="The sound page with output devices, a volume slider for each app, input devices and a microphone test">

## Wi-Fi

`:wifi` lists the networks in range and your VPNs. A network that does not show its name is under "Join a
hidden network…".

Press a company or university network (802.1X) to sign in. It asks for your user name, your password
and the server name, which your company can tell you, for example `wifi.example.org`. Posture sends
the password only to a server with that name and a certificate that your system trusts. If the
company has a certificate of its own, choose "A file…". The sign-in is saved for you only; the choice
to share it, and other methods, are under "Other ways to sign in". To change your password later,
open "Network settings…" and press Change under "Saved networks".

The settings have the same networks on the page Network, with cables, saved networks, and each
connection's address, router and DNS servers to copy.

## Bluetooth

Pair, connect and forget devices on one page. The pairing code appears in the device's row, and so
does the reason when a device does not answer.

<img src="screenshots/bluetooth.webp" width="480" alt="The Bluetooth page with connected devices and a phone waiting for its pairing code to be confirmed">

## Power

The battery's charge, how much power goes in or out, its health, and the charge limit set in the
firmware. You can change the power profile here if the system has a service that allows it.

The battery saver has its switch here. It can stop a video wallpaper, the animations and the glass, dim
the screen and more; [you choose which](SETTINGS.md#battery).

<img src="screenshots/power.webp" width="480" alt="The power page with charge, charging power, battery health, charge limit and power profile">

## The lock screen

The password and the fingerprint reader work side by side: use whichever is closer. On Poise, the
compositor draws your wallpaper behind the card.

<img src="screenshots/lock.webp" width="100%" alt="The lock screen: a clock over the wallpaper and a glass password field">

## Administrator rights

A program that needs administrator rights gets the same card as the lock screen, and takes the
fingerprint reader as well as the password. Details shows what is being asked for.

<img src="screenshots/polkit.webp" width="480" alt="The password dialog for administrator rights, with a fingerprint mark in the password field">

## Glass

On [Poise](https://github.com/meros/poise), cards are made of glass that blurs and bends what is
behind them. The Glass page has presets and sliders, and the card you are using changes as you move
them. On SwayFX cards are frosted, and on sway they are plain and opaque.

<img src="screenshots/glass.webp" width="100%" alt="The Glass page of the settings over a playing video, while the presets change">

## Displays

Arrange your screens by dragging live pictures of them. Apply tries a layout for 15 seconds and puts
the old one back unless you keep it. Save a layout as a profile, and Posture applies it whenever those
screens are connected.

<img src="screenshots/displays.webp" width="100%" alt="The Displays page of the settings with a live picture of the screen, its resolution and scale, and a saved profile">

The devices, networks and notifications in these pictures are invented.
