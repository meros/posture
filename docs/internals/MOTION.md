# Motion

How Posture moves things, for anyone who adds an animation. One scale and one family of curves serve
every surface, evaluated the same way in Rust and in CSS, so a card driven by code and a label driven
by a stylesheet move together.

The seven tokens (`--motion-state`, `-expand`, `-enter`, `-exit`, `-move`, `-travel`, `-page`), their
durations and what each one means are in [design-system.md](design-system.md#38-motion). You pick a
token by what happens on screen, never by the number of milliseconds. `crates/tokens/src/motion.rs`
defines them, the stylesheet uses them as variables, and `crates/ui/src/anim.rs` plays them in Rust.

## The curves

They are Material 3's standard set, chosen because its curves come in pairs: one for arriving, one
for leaving.

| Curve | cubic-bezier | For |
|---|---|---|
| **standard** | `cubic-bezier(0.2, 0, 0, 1)` | moving between two states that are both on screen: reflow, colour, a value settling |
| **decelerate** | `cubic-bezier(0, 0, 0, 1)` | arriving: starts at speed and settles |
| **accelerate** | `cubic-bezier(0.3, 0, 1, 1)` | leaving: gathers speed and goes |

Leaving is never a decelerating move. Something that slows down as it disappears looks as if it
hesitates. Rust solves the real Bézier curve (`anim::standard`, `anim::decelerate`,
`anim::accelerate`) instead of an approximation, since sharing curves with the stylesheet is the
whole point.

## The durations

Exits are shorter than entrances (200 ms against 300 ms). You wait for an entrance, so it may
take longer; an exit only delays you. Larger changes take longer: 400 ms for a surface that crosses a distance, 500 ms
for the whole screen.

Loops are outside the scale. A pulse, a breathing glow or a glancing eye is a rhythm and not a
transition, so it names its own period, somewhere between two and three seconds. They are the only
animations that may, and only in a repeating `@keyframes`.

## Rules

- **One transition, one clock.** A surface that fades and slides does both on the same curve, from
  the same start and for the same duration. `anim::Reveal` drives its `SlideBin` from its own tick.
  With two curves the card finishes its travel while it is still half opaque, stands still, and then
  blinks out.
- **An enter pairs with an exit**, never with another enter.
- **Glass steps, content fades.** The compositor frosts every pixel of a glass card at full strength
  as soon as it is visible. A card at a third of its opacity is therefore not a third frosted, but a
  fully frosted rectangle with a third of its tint: a dark square with nothing in it. So the pane
  takes its full tint in one frame and the content on it fades over the whole duration
  (`anim::glass_channel`). An exit is the mirror image. Compositors that offer it fade the whole
  surface instead.
- **Prefer a border or a fill to a growing shadow.** A shadow whose radius changes is rasterised
  again every frame.
- **Nothing sets a duration by itself.** Lengths go through `anim::ms` or `anim::span`, and GTK's own
  transitions through `ui::revealer` and `ui::page_stack`. That is how the Motion setting and reduced
  motion reach every animation.
- **Reduced motion is one frame, not zero.** Removing a card, unmapping it and dropping its glass
  ride on the animation's tick, so that tick has to happen.
- **No motion here is no motion in Poise.** When the shell stands still, `crates/ui/src/theme/still.rs`
  sends `poise_reduced_motion on` to a Poise that has the feature `reduced_motion`, and `reset` after.
- **A fade that cannot hold its frames gives up frames, never input.** When a step of the theme's
  token fade takes longer than 25 ms, the next frame gets no step.

## The lock screen

The lock follows the same scale by another route. Where the compositor can, it cross-fades the whole
lock surface on the `enter` and `exit` durations, and the card must not animate as well: its opacity
would multiply with the surface's and the card would lag behind the wallpaper. `.lock-crossfade`
switches the card's own entrance off. Where the compositor cannot, the card plays the same entrance
as every other surface. The greeter always does. The mechanism, and why that ramp is a smoothstep, is
in [LOCK_TRANSITION.md](LOCK_TRANSITION.md).

## Changes of theme

A change of mode, tint or wallpaper fades over `--motion-page`, the stylesheet and the compositor's
glass on the same curve. [design-system.md](design-system.md#23-a-change-of-inputs-fades) explains
how.

## Keeping to it

The design lint refuses a duration or an easing off the scale in the stylesheet (`motion`) and a
length read around `anim` in Rust (`motion-bypass`). `dev/motion-census.sh FILE.css` prints every
literal duration and easing in a stylesheet with its count. To look at a transition frame by frame,
use `dev/filmstrip.sh`; `POSTURE_ANIM_SCALE=20` stretches every animation.
