# Live pictures

Pins, the bar's peek, the windows that are put away, the Helm's window results, the Displays page and the share chooser show windows
and screens live. This page explains where the pictures come from and how they stay cheap. `Super+Tab` is
not part of it: that is Poise's own switcher, which draws the real windows.

There are two ways to get a picture. Under Poise, the compositor draws the window inside our surface.
Everywhere else Posture captures it.

## Under Poise: no pictures at all

A compositor with the `poise_window_view_v1` protocol draws the window itself, in the place the
widget gives it (`posture_ui::window_view`). There is no capture, no scaling and no repaint: a pin
that stands still sends nothing while its video plays. Pins, the bar's peeks, the pins popover, the
card of put-away windows and the share menu use this for windows. `Live::draw_by_compositor` is the one switch between the two ways.

Where Poise has the feature `pins`, it goes one step further and the
[pins are its own](https://github.com/meros/poise/blob/main/docs/PINS.md). Posture then has no surface
for a pin. It keeps the bar's mark and popover, the button in the peek, the setting, the region
selector and the on-screen message, sends `poise_pin` commands, and learns what is pinned from the event
`poise_pins`. All of that is in `jump/poise_pins.rs`. On sway, `jump/pin.rs` draws the pins.

Two kinds of picture are captured under Poise as well:

- **Whole screens** (the Displays page, another screen in the share menu), because the protocol shows
  windows.
- **Rows of a list that scrolls** (the Helm's results), because the compositor draws above everything
  we paint, and the list would not clip it.

A Poise without the protocol gets the capture, as sway does. Poise can also be replaced by another
build while Posture runs, so Posture asks again when the connection changes and uses what the new one
offers.

## The capture

The rule is that whatever is on screen plays at full speed: every picture the window draws is shown,
up to the screen's refresh rate. There is no frame-rate limit and no setting for one, because a limit
would slow the window too. A window out of sight is told to draw its next picture only when the last
one has been copied, so a pin limited to 30 pictures a second would hold a 60-a-second video back.

Work is saved in other ways:

- **One copy per window.** The process has one worker and one connection, and each window is copied
  once per picture, however many views it has and at whatever sizes. The worker averages that copy
  down on the GPU into each view's small buffer. No pixel crosses to the CPU.
- **A window at rest costs nothing.** The compositor answers a copy only when the window has drawn.
- **A picture nobody sees costs nothing.** The next copy is asked for once a picture has painted an
  earlier one. A hidden pin, a closed panel, a locked session and a row that is scrolled out paint
  nothing, so they ask for nothing. No code has to know about each case.
- **Repeats stop early.** A picture that looks like the last one is not sent on.
- **Nothing ticks.** The worker sleeps until the compositor or the main thread wakes it.

The largest part of the cost is the full-size copy inside the compositor. It grows with the size of
the window, not with the size of the picture.

There is no software fallback. Without a GPU context, or for a window that the compositor offers no
GPU buffer for, the picture keeps the app's icon and the journal says why.

## The code

All of it is in `crates/jump/src/jump`:

| File | What it does |
|---|---|
| `live.rs`, `live/` | the capture worker |
| `gpu.rs` | the average on the GPU |
| `pace.rs` | when the next picture is asked for |
| `feed.rs` | one view shared by several pictures |
| `card.rs` | the widget, and the switch between the two ways |
| `pin.rs`, `poise_pins.rs` | pins that Posture draws, and pins that Poise draws |

## Checking it

`dev/live-bench.sh` plays videos on a workspace out of sight, pins it, and counts the pictures drawn,
copied, sent and painted, with GPU and CPU time. It covers a window at rest, 30 and 60 pictures a
second, a hidden pin, a screen that is off, and one window in two pins; `--full` adds ten videos at
once. `--compositor poise` runs it under Poise, where `POSTURE_LIVE=capture` measures the capture for
comparison.

With `--gate`, which `dev/gate.sh` uses, it fails when a video's pictures are lost, or when a window
at rest or a hidden pin causes copies or repaints. Under a Poise that draws the windows, any copy or
picture sent for a pin fails too.
