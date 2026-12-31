# Architecture

The way into the code: which processes there are, how a key press becomes something on screen, how
the crates are layered, and where to go for a given change. Building and checking a change is in
[DEVELOPMENT.md](DEVELOPMENT.md).

## The processes

Almost everything is one program, `posture`, and its first word decides what it runs as
(`crates/posture/src/main.rs`). The idle manager is a small program of its own, `posture-idle`, which
`posture idle` starts. The player of a [video wallpaper](VIDEO_WALLPAPER.md), `posture-video`, is
another.

```mermaid
flowchart LR
  C["compositor<br/>(sway, Poise)"]
  S["posture<br/>the shell"]
  I["posture idle"]
  L["posture lock"]
  P["posture polkit-agent"]
  X["posture crash-report"]
  K["posture osd, pin, page ..."]
  C <-->|"sway IPC, layer-shell"| S
  K -->|D-Bus| S
  C -->|"idle time"| I
  I -->|"starts, supervises"| L
  L -->|"session lock"| C
  P -->|"password card"| C
  S -. "on failure" .-> X
```

| Process | Started by | Why it is separate |
|---|---|---|
| `posture` | `posture.service` | The shell: bar, panel, settings, notifications, volume card |
| `posture idle` | `posture-idle.service` | Dims, locks and suspends, whatever state the shell is in. It becomes `posture-idle`, a program without GTK, to stay small |
| `posture lock` | the idle manager, or a key | Holds the session lock. A fault in the shell must not unlock the screen |
| `posture polkit-agent` | `posture-polkit-agent.service` | Asks for your password when a program wants administrator rights |
| `posture greet` | greetd | The login screen, before anybody has a session |
| `posture-video` | the shell, as `posture-wallpaper-video.service` | Plays a video wallpaper. A video file is not to be trusted, and it plays on while the shell restarts |
| `posture crash-report` | `posture-crash-report.service`, when the shell fails | Saves a report on this computer |

Most other commands (`posture osd`, `posture pin`, `posture page :bt`) start, hand their words to
the running shell over D-Bus, and end. `dmenu` and `share` do the same over a socket, and draw a
window themselves when no shell answers. [COMMANDS.md](../COMMANDS.md) lists them all.

## One press of a key

1. The compositor's config binds a key to `nop posture toggle`. `nop` does nothing by itself, so no
   process has to start.
2. The shell listens for such bindings on the compositor's socket
   (`sway::ipc::watch_panel_bindings` in `base-core`).
3. `app/src/command.rs` turns the words into a `PanelCommand`, and `app/src/lib.rs` carries it out.
4. `Panel::toggle` puts the panel on the screen in focus. The panel is built once, shortly after the
   shell starts, and hidden in between, so opening it never waits for a build. Settings is larger
   and opened less often: it is built on opening, and dropped after 45 seconds closed
   (`app/src/surfaces.rs`).
5. `ui::shell::Surface` shows the layer surface, and `ui::anim` eases it in.

## The panel's phases

The panel, called the Helm in the code, is one full-screen surface with cards on it. What you type
decides which card shows (`panel/src/phase.rs`).

| Phase | What you see |
|---|---|
| `Rest` | only the search field |
| `Search` | the list of results |
| `CinemaScope` | live pictures of open windows, on Tab |
| `GradingRail` | sliders and switches for the settings that match |
| `Monolith` | the calculator, after `=` or for a sum |
| `QuakeCurtain` | a shell command, what completes it, and its output, after `>` |
| `SpatialPage` | a page such as Wi-Fi or sound, after `:` |

## The layers

A crate uses only crates from earlier layers. The full table is in
[DEVELOPMENT.md](DEVELOPMENT.md#code-layout), and a test reads it from there and fails on a
dependency that points the other way (`crates/posture/tests/layering.rs`).

1. **Foundation:** settings, colours, the compositor's socket, and `ui`, the kit that everything on
   screen is made of.
2. **Services:** sound, network, screens, notifications. They know nothing of what is drawn. Only
   `ambient`, which fades the wallpaper while the battery saver saves, uses GTK.
3. **Features:** pins, live pictures, screenshots, lock screen, idle, password card.
4. **Settings:** the launcher, and the settings window with its panes. No pane uses another.
5. **Surfaces:** bar, panel, volume card, and `app`, which puts the shell together.

## Where state lives

- **Settings:** `~/.config/posture/settings.json` holds only what the user changed. Anything missing
  comes from the system's file, or from the program's defaults. `model::store` reads and writes it
  and tells listeners: [SETTINGS_STORE.md](SETTINGS_STORE.md).
- **Services** do slow work away from the main thread and hand it the finished state. Widgets are
  touched only on the main thread.
- **Listening** goes through `base_core::service`. `subscribe` returns a `Subscription`, which ends
  when it is dropped. `watch` ties the listener to a widget and ends with it.
- **Ownership:** a handler never holds its own widget strongly, or the widget is never freed. In a
  process that runs for days this is the rule that matters most: [LEAKS.md](LEAKS.md).

## When the compositor goes

`system::logout` runs in the shell and in the idle manager when their connection is lost. If the compositor
is gone it stops `graphical-session.target` and ends the process cleanly; if not, the process fails and
systemd starts it again. A service must never end cleanly while the target stays up: nothing would start
it again, and without the idle manager nothing locks.

## I want to change ...

Paths are below `crates/`.

| What | Where |
|---|---|
| a colour, a distance, a duration | `tokens`; the rules are in [design-system.md](design-system.md) |
| how something moves | `ui/src/anim.rs` and `ui/src/anim`; the rules are in [MOTION.md](MOTION.md) |
| how a button or a row looks | `ui/src/ui` and `ui/data/css/components` |
| a segment of the bar | `bar/src`, one file for each; the rules are in [BAR.md](BAR.md) |
| what a module can say or do | `modules/src`; its page is `widgets/src/module.rs`, its icon `bar/src/modules.rs`, the format is in [MODULES.md](../MODULES.md) |
| a page of the panel | `widgets/src`, one module for each; the list of pages is in `panel/src/pages.rs` |
| what the search finds | `launcher/src/sources.rs`; how it ranks is in [LAUNCHER.md](../LAUNCHER.md) |
| which app opens a link or a file | `system/src/apps/defaults.rs`: open everything through its `open`, so one place decides |
| which apps open at login | `system/src/autostart.rs` starts them, `system/src/autostart/choice.rs` changes the entries |
| a setting | its field in `model/src/schema`, its row in `settings/src/panes`; the steps are in [SETTINGS_STORE.md](SETTINGS_STORE.md) |
| the lock screen, or the password card | `ui/src/auth_field.rs`, `auth-card`, `lock`, `polkit`; [AUTH_CARD.md](AUTH_CARD.md) and [LOCK_TRANSITION.md](LOCK_TRANSITION.md) |
| the live pictures of windows | `jump/src/jump`; [LIVE_PICTURES.md](LIVE_PICTURES.md) |
| when the screen dims or locks | `idle/src/policy.rs`: rules only, no device and no clock, so tests can hold them |
| what a `posture` command does | `app/src/command.rs` reads it, `app/src/lib.rs` carries it out |

## Poise and other compositors

Posture speaks sway's IPC and layer-shell. [Poise](https://github.com/meros/poise) adds glass and
transitions that the compositor draws; without them the cards are plain and opaque.
[INSTALL.md](../INSTALL.md) has the support table.
