# Commands

What each `posture` command does, for a key binding or a script. The NixOS module starts the shell
and binds the usual keys for you ([INSTALL.md](INSTALL.md)).

## Bind a command to a key

There are two ways to bind a command in a sway or Poise config:

```
bindsym Mod4+n nop posture page :notif
bindsym Mod4+Shift+n exec posture settings set look.mode dark
```

`nop posture` works for everything the running shell does. The compositor tells the shell which key
was pressed and no program starts, so it is the faster of the two. Use `exec` for the commands under
[Programs of their own](#programs-of-their-own).

## The running shell

These go to the shell that is already running.

| Command | What it does |
|---|---|
| `posture` | Start the shell: bar, panel, notifications, and the volume and brightness cards. When it is running, open or close the launcher |
| `posture toggle` | Open or close the launcher |
| `posture launcher` | Open the [launcher](LAUNCHER.md) |
| `posture page :bt` | Open a page of the panel or the settings by its [prefix](LAUNCHER.md#pages) |
| `posture keybinds` | Open or close the list of keys. Type to search it, by key or by what it does |
| `posture keybinds show`, `posture keybinds hide` | For a key that is held: the list opens after a second, and closes when you let go |
| `posture screenshot [region\|window\|screen]` | Take a screenshot. `region` is the default |
| `posture screenshot pick` | Pick a colour from the screen |
| `posture screenshot record` | Record a region as video. The same command again stops it |
| `posture pin` | Pin the current workspace as a live picture in a corner, or unpin it |
| `posture pin region` | Drag a rectangle, and pin that part of the window under it |
| `posture scratchpad` | Open or close the card with the windows that are put away. Arrow keys pick one, `Enter` brings it back, `Delete` closes it |
| `posture label` | Name the current workspace. `posture label clear` removes the name |
| `posture osd --output-volume raise\|lower\|mute-toggle` | Change the volume and show it |
| `posture osd --input-volume mute-toggle` | Mute the microphone and show it |
| `posture osd --brightness raise\|lower` | Change the brightness and show it |
| `posture report [region\|window\|screen\|none]` | Save a problem report on this computer, with a screenshot or, for `none`, without ([QUALITY.md](QUALITY.md)) |

## Programs of their own

| Command | What it does |
|---|---|
| `posture --help` | List the commands |
| `posture --version` | Print the version and the commit it was built from |
| `posture settings …` | Read and change settings ([SETTINGS.md](SETTINGS.md#from-the-command-line)) |
| `posture lock` | Lock the screen |
| `posture lock --check` | Check whether the PAM service `posture-lock` exists, without locking and without a display. Exit code 0 if it does, or 3 and the reason. It does not test your password or PAM setup |
| `posture dmenu [--prompt TEXT]` | Pick a line from standard input and print it, as dmenu does. If no line matches, `Enter` prints what you typed. `Esc` prints nothing and exits with 1 |
| `posture share` | The chooser for screen sharing, run by the desktop portal ([SHARING.md](SHARING.md)) |

## Notifications from a script

A script in a terminal can say which window its notification belongs to. Give `notify-send` the
script's process, and a click on the notification brings that terminal to the front:

```sh
notify-send -h int:sender-pid:$$ "Build" "Finished"
```

Without the hint, Posture looks for a window with the sender's name.

## Run by systemd or the login screen

You seldom type these.

| Command | What it does |
|---|---|
| `posture idle` | The idle manager: dims, locks, turns the screen off and suspends |
| `posture polkit-agent` | The password dialog for administrator rights |
| `posture crash-report` | Saves a crash report on this computer when the shell fails |
| `posture greet` | The login screen. [Not supported](INSTALL.md#not-turned-on-by-the-module) |
