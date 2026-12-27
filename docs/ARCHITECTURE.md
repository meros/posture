# Architecture

How Posture is built, for somebody who opens the code for the first time. What
is wanted but not there yet is in [ROADMAP.md](ROADMAP.md). How to run and check
a change is in [DEVELOPMENT.md](DEVELOPMENT.md).

## The processes

There is one program, `posture`. Its first word says what it runs as
(`crates/posture/src/main.rs`).

| Process | Started by | Why it is its own |
|---|---|---|
| `posture` | `posture.service` | The shell: bar, panel, settings, notifications, volume card, Super+Tab |
| `posture idle` | `posture-idle.service` | Dims, locks and suspends, also when the shell does not work. It becomes `posture-idle`, a program without GTK, to stay small |
| `posture lock` | the idle manager, or a key | Holds the session lock. A fault in the shell must not unlock the screen |
| `posture polkit-agent` | `posture-polkit-agent.service` | Asks for your password when a program wants administrator rights |
| `posture greet` | greetd | The login screen, before anybody has a session |
| `posture crash-report` | `posture-crash-report.service`, when the shell fails | Saves a report on this computer |

Most other commands (`posture osd`, `posture jump`, `posture page :bt`) start,
hand their words to the running shell over D-Bus, and end. `dmenu` and `share`
do the same over a socket, and draw a window of their own when no shell answers.
[COMMANDS.md](COMMANDS.md) has them all.

## One press of a key

1. The compositor's config binds a key to `nop posture toggle`. `nop` does
   nothing by itself, and no process starts.
2. The shell listens for such bindings on the compositor's socket
   (`sway::ipc::watch_panel_bindings` in `base-core`).
3. `app/src/command.rs` turns the words into a `PanelCommand`, and
   `app/src/lib.rs` does what it says.
4. `Panel::toggle` puts the panel on the screen in focus. The panel is built
   once, just after the shell starts, and only hidden in between, so it opens
   at once. Settings is built when it opens, and dropped when it has been
   closed for 45 seconds (`app/src/surfaces.rs`).
5. `ui::shell::Surface` shows the layer surface, and `ui::anim` eases it in.

## The panel's phases

The panel, called the Helm in the code, is one full-screen surface with cards
on it. What you type decides which card shows (`panel/src/phase.rs`):

| Phase | What you see |
|---|---|
| `Rest` | only the search field |
| `Search` | the list of results |
| `CinemaScope` | live pictures of open windows, on Tab |
| `GradingRail` | sliders and switches for the settings that match |
| `Monolith` | the calculator, after `=` or for a sum |
| `QuakeCurtain` | a shell command and its output, after `>` |
| `SpatialPage` | a page such as Wi-Fi or sound, after `:` |

## The layers

A crate uses only crates from earlier layers. The full table is in
[DEVELOPMENT.md](DEVELOPMENT.md#code-layout). A test reads it, and fails on a
dependency that goes the other way (`crates/posture/tests/layering.rs`).

1. **Foundation:** settings, colours, the compositor's socket, and `ui`, the kit
   that everything on screen is made of.
2. **Services:** sound, network, screens, notifications. They know nothing of
   what is drawn; only `ambient`, which fades the wallpaper on battery, uses GTK.
3. **Features:** Super+Tab, screenshots, lock screen, idle, password dialog.
4. **Settings:** the launcher, and the settings window with its panes. No pane
   uses another.
5. **Surfaces:** bar, panel, volume card, and `app`, which puts the shell together.

## Where state lives

- **Settings:** `~/.config/posture/settings.json` holds only what the user
  changed. What is missing comes from the system's file, or from the program.
  `model::store` reads and writes it and tells listeners. See
  [SETTINGS.md](SETTINGS.md).
- **Services** do slow work away from the main thread and hand it the finished
  state. Widgets are touched only on the main thread.
- **Listening** goes through `base_core::service`. `subscribe` gives back a
  `Subscription`, which ends when it is dropped. `watch` ties the listener to a
  widget and ends with it.
- **Ownership:** a handler never holds its own widget strongly, or the widget is
  never freed. This mistake has cost the most here: [LEAKS.md](LEAKS.md).

## I want to change ...

Paths are below `crates/`.

| What | Where |
|---|---|
| a colour, a distance, a duration | `tokens`; the rules are in [design-system.md](design-system.md) |
| how a button or a row looks | `ui/src/ui` and `ui/data/css/components` |
| a segment of the bar | `bar/src`, one file for each |
| a page of the panel | `widgets/src`, one module for each; the list of pages is in `panel/src/pages.rs` |
| what the search finds | `launcher/src/sources.rs` |
| a setting | its field in `model/src/schema`, its row in `settings/src/panes`; the steps are in [SETTINGS.md](SETTINGS.md#adding-a-setting) |
| when the screen dims or locks | `idle/src/policy.rs`: rules only, no device and no clock, so tests can hold them |
| what a `posture` command does | `app/src/command.rs` reads it, `app/src/lib.rs` does it |

## Poise and other compositors

Posture speaks sway's IPC and layer-shell, so it runs on sway too.
[Poise](https://github.com/meros/poise) adds glass and transitions that the
compositor draws. Without them the cards are plain and opaque. The
[README](../README.md#compositors) says what is tested where.
