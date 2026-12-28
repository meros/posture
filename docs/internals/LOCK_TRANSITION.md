# Lock transition

The desktop dissolves into the lock screen, and back again on unlock. Both sides are live: no
screenshot of the session is taken, and nothing fades to black. This page explains how that works,
for anyone who touches the locker or the compositor's side of it.

The compositor has to help. It answers sway's `lock_fade on|off <ms>` command, keeps the desktop
visible under the lock surface, and sends `locked` once that surface is opaque on every output. A
compositor without the command answers "unknown command", and the lock then cuts instead of fading.

## The parts

| Where | What it does |
|---|---|
| `crates/idle/src/locker.rs` | the supervisor in the idle manager: starts a locker early, tells it to lock, relaunches it after a crash |
| `crates/base-core/src/lock_proto.rs` | the words, variables and exit codes the two share |
| `crates/lock/src/lib.rs` | the locker: warms up, waits, locks |
| `crates/lock/src/fade.rs` | the fade |

## The locker starts early

After a lock request the user looks at an unchanged desktop until the locker paints its first frame.
That delay has to be a few frames long. But the first window that a GTK process presents costs most
of a second, whatever the window is and whichever renderer draws it; the second one costs
milliseconds. So the process has to exist, and have shown a window, before anybody asks for a lock.

1. The idle manager starts `posture lock` with `POSTURE_LOCK_WAIT=1`, at startup and again after each
   unlock.
2. The locker presents a transparent 1×1 window on the background layer, destroys it, asks fprintd
   whether this user has enrolled fingerprints, prints `READY`, and waits on stdin. It waits in a
   main loop and not in a blocking read, because GDK learns about plugged and unplugged screens only
   while its events are dispatched.
3. To lock, the supervisor writes `LOCK <reason>`. The reason travels on that line because nobody
   knew it when the process started. A locker started directly reads it from the environment.

Each process locks once. The parked one costs memory (tens of megabytes) and next to no processor
time for as long as the session is unlocked.

Every fallback is a cold start and not a failure. With no parked locker, or one that died or cannot
be reached, the supervisor starts one the ordinary way. A relaunch after a crash is cold on purpose:
it is rare, and a second parked process would have to be kept for it.

### Sleep

Before a sleep the supervisor writes `HOLD`. The locker answers `HELD` and accepts no unlock until
`FREE`, unless it had already printed `UNLOCKING`. The sleep inhibitor is released on `LOCKED` plus
`HELD`, never on a lock that is on its way out.

### Security

The locker runs as the user and can lock the session at any time, so a parked one is granted nothing
it did not have. It holds no secrets before the lock it was started for.

## The fade

The fade is one number: the lock surface's opacity, set through `wp_alpha_modifier_v1` and ramped by
the client. The compositor keeps its backdrop see-through until that number reaches 1, which is also
when it sends `locked`.

**Locking** takes the `enter` duration, 300 ms. The ramp starts when every output has painted its
first frame, so that all screens leave together, and it holds for two frames before it moves, because
the frames right after the first paint are the ones most likely to be late. If no paint arrives, the
ramp starts after 150 ms, before the compositor's own deadline of 250 ms for a first frame.

**Unlocking** takes the `exit` duration, 200 ms. The surface first parks at 0.999 for about four
frames. Below 1 the compositor draws the desktop again and its windows get their frame callbacks, so
they are up to date before anyone can see them.

Both ramps are smoothsteps and not the usual curves. An ease-out takes its largest step on its first
frame, which here is the frame with the most work in it, on either side.

The ramp's clock is a timer and not the frame clock. When an output is off, the picture can stall but
the unlock never does.

Some locks do not fade: the one before a sleep, so that sleep is not delayed; a relaunch, whose
screen is locked already; and any lock with reduced motion. `POSTURE_LOCK_FADE=0` in the locker's
environment turns the fade off.

## Count commits, not frames

An opacity set through `wp_alpha_modifier_v1` reaches the compositor only with the surface's next
commit, and a client that commits a lock surface by hand is killed for a protocol error. So `fade.rs`
asks GTK for a frame and lets GTK commit. The trap is that GTK produces no commit when nothing it
draws has changed, and a lock screen at rest is identical from frame to frame. The ramp then stalls
and jumps, while the frame clock ticks on as if all were well.

`SurfaceSet::pulse` prevents that. One pixel in the corner alternates between two alphas a 255th
apart, and is invalidated with every step, so every step is committed. When you look into a fade that
stutters, count `wl_surface.commit` in `WAYLAND_DEBUG=1`; the frame clock proves nothing here.

## The card must not move while the fade plays

A cross-fade can carry a card onto the screen, but not a card that changes shape halfway. The
fingerprint reader reports in a few hundred milliseconds after the lock, in the middle of the fade.
**A card's geometry is therefore decided when it is built and never changes.** Anything that can
arrive late has its space from the first frame and is only painted or not. Anything that differs from
card to card is settled before the surface is presented. [AUTH_CARD.md](AUTH_CARD.md) has the card.

## Why it is built this way

- **No screenshot of the desktop.** Capturing the session and fading against the image is simpler,
  but the locker would hold a full picture of the unlocked session for as long as it is locked, and
  the lock would wait for the capture.
- **No desktop under a translucent lock.** Rendering the session beneath the lock for the whole lock
  makes a fade trivial and leaks the session.
- **`locked` comes late, not early.** `ext-session-lock-v1` requires that `locked` is not sent until
  a locked frame has been presented on every output. Deferring it keeps to that; stock sway sends it
  before any lock surface exists.
- **The unlock fade is a bounded deviation.** Normal surfaces are composited while the lock is still
  in force, for about a third of a second. That state is entered only after a successful
  authentication, with input routed to the lock client throughout. The blanking requirement exists to
  hide the session from someone who has not authenticated.

## Checking it

1. Lock. The desktop dissolves into the lock screen in about 300 ms. Nothing flashes black, and the
   lock screen never appears at full opacity first.
2. Unlock. The desktop is already drawn when it becomes visible.
3. `journalctl --user -t posture-idle -g lock_fade` is silent. "compositor has no lock_fade; cutting"
   means that the compositor lacks the command.
4. Close the lid and open it. This path does not fade.

`POSTURE_ANIM_SCALE=20 posture lock` stretches the fade, and the compositor's deadline with it. Use
[the render harness](DEVELOPMENT.md#tools) and not a nested compositor in a window: a full-screen test
lock there looks like the real one.
