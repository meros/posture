# The bar

What the bar shows, when it changes, and what it never does. It is on screen all day. The code cites them by number.

## Principles

- **P1. At rest the bar is grey and still.** Colour or motion on it is itself the message.
- **P2. Motion at onset only.** One short move (150 to 300 ms) when something starts to matter,
  then a bright, still state. Nothing loops: a CSS keyframe loop draws a frame at every refresh for
  as long as it runs.
- **P3. Position and shape first, hue second.** Every state has its own shape, and the bar must
  read through a greyscale filter. Red means "act now" and nothing else.
- **P4. Fixed places.** A slot never moves; only its prominence changes.
- **P5. Two layers.** A mark at a glance, words on a click.
- **P6. The same on every output.** Each bar shows the workspaces of all outputs, in one group per
  output.
- **P7. No idle work.** The frame clock ticks only for a single move. A repeating timer is aimed at
  the next moment something changes, and lives only while its condition holds. A new poll needs a
  written reason.
- **P8. Nothing needs a hover.** Every popover opens by click, and the bar alone always carries
  enough to decide.
- **P9. "No data" is a state.** Unknown or missing status never looks like a known one.
- **P10. Every signal has an end.** No loud state without the condition that clears it. Focusing
  the workspace is the usual one.

## Layout

One card per output, at the bottom, 38 px high. The card is always there, and marks come and go
inside it behind a 200 ms Revealer, so the compositor's glass never has to appear or vanish.

- **Left:** the start button and the workspaces.
- **Centre: the decision slot.** Empty means nothing needs you. Its one standing occupant is a
  critical battery. The volume and brightness card interrupts for 1.5 s and gives the slot back; over
  a fullscreen window it is a card on the screen instead.
- **Right:** media, pins, messages, the tray, the hazard lane, then the instruments: battery, those
  that only some machines have, the [modules](#modules), the light and dark switch, and the clock.

### Messages

One mark per chat client, shown while the client runs or has something waiting. The clients are the
built-in ones (`posture_base_core::clients::built_in`) and those of the setting `messages.apps`. The
unread count stands beside the mark in a neutral badge, never red. The tray leaves these clients out
while the cluster is on, and otherwise shows every StatusNotifierItem except the `Passive` ones.

### Hazard lane

Conditions that are armed and easily forgotten: a session inhibitor (caffeine), a sway binding mode,
a microphone in use, a wired adapter that has been blocked. The lane has no width while all is well.
There is no mark for the camera or for screen sharing.

### Battery

A dim glyph at rest. From 30 % it turns amber and shows the percentage; from 15 % it turns red and
takes the decision slot.

### Modules

An icon for each thing the computer [describes for itself](../MODULES.md). The description chooses the
icon, which says what it is and never changes. Posture chooses the rest, one mark and one tone for each
status, so no module can be louder than another or than the battery:

| Status | Mark | Tone |
|---|---|---|
| idle | none, and the icon hides unless the description keeps it | muted |
| working | … | muted |
| ready | • | accent |
| warning | ! | amber |
| failed | × | amber |
| unknown | ? | faint |
| a unit that is stopped | – | faint |

Red stays with the battery and the lock. A click opens the module's page, where the words and the
buttons are.

## What clears a signal

| Signal | Starts with | Clears when |
|---|---|---|
| battery critical | a nudge, red, the decision slot | the charger is connected |
| battery low | the percentage, amber | above 30 %, or charging |
| urgent workspace | a nudge of its button | the workspace gets focus |
| caffeine, a sway mode | a glyph, amber | it is switched off, or the mode is left |
| microphone in use | a glyph, amber | nothing records |
| wired adapter blocked | a glyph, amber | it is unplugged, or allowed again |
| unread messages | a number beside the client | the client's window gets focus |
| a module | its mark | the state it reports is idle again |
| volume, brightness | the card | 1.5 s |

## Cadence

Workspaces, messages, hazards and modules follow events. The battery and the decision slot are read every
30 s, because sysfs has no edge to subscribe to. The clock wakes once a minute, and media when the
player changes, plus once a second while its popover is open.

## Left out

- **App glyphs in place of the workspace labels.** They are hard to read at 10 px, and the labels are
  the key bindings in print.
- **Popups for notifications or media in the centre.** They change too many times an hour.
- **An animation when you switch workspace.** It is the most frequent event there is, so the width
  changes in one step.
- **A media progress line, a breathing mark, a spinner while something works.** That is motion for
  hours with nothing to act on.
