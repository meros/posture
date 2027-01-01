# The authentication card

One card asks for your password on three surfaces: the lock screen, the login screen, and the dialog
for `sudo` and `pkexec`. This page describes its rules, its parts and its words, for anyone who
changes one of them.

The card is one object: a password field that shows its state inside its own box, and one caption
underneath that is never empty. There is no row for the fingerprint reader and none for Caps Lock,
so a card at rest has no empty bands waiting for something to happen.

## Two rules

### The card names only methods that accept input right now

The code calls this the honesty rule. The caption says "Enter your password" while the fingerprint reader is
starting, while another process has claimed it, when the user has no enrolled prints, and on a
machine without a reader. It mentions the reader only between `EngineEvent::Ready` and
`EngineEvent::Unavailable`. The same holds for the mark in the field: until the reader is armed it
paints nothing, and there is no "starting" state. A ghosted fingerprint would point at a reader that
cannot read.

On the `sudo` and `pkexec` card the rule holds by construction. The resting sentence is computed from
three flags (face, fingerprint, password) and nothing else (`dialog::Methods::resting`), and every
combination has words.

### A card's geometry is decided when it is built

A card that resizes while it fades in, or under a pointer that is already moving towards a button, is
a bug. What can arrive late has its space from the first frame and is painted or not. What differs
from card to card (the "Run as" row, the command, whether there is a field at all) is settled before
the card is presented. The one exception is a row the user opens, Details.

## The parts

`crates/ui/src/auth_field.rs` holds the field and the caption for all three surfaces.

```
.ui-field                       carries every state as a class
└─ overlay
   ├─ GtkPasswordEntry          the pill you type in
   └─ .ui-auth-actions          at the trailing end, in room the entry's padding reserves
      ├─ .ui-auth-caps          "CAPS", while Caps Lock is on
      └─ one slot, shared by
         ├─ .ui-auth-fp         the fingerprint mark, while the reader is armed
         └─ .ui-auth-submit     the arrow, once something is typed (lock and login)
.auth-caption                   two reserved lines, aligned to the top
```

The marks change opacity and nothing else, so none of them can move the field.

The caption reserves two lines and usually has one. Top alignment puts the spare line against the
card's bottom padding, where it reads as margin. Centred, it would be blank space above and below the
text. For the same reason nothing on the lock's card stands below the caption: "Switch user" is
a capsule under the card.

### States

| State | Field | Caption |
|---|---|---|
| at rest | still | what you can do |
| reader armed | the outline breathes, the mark is lit | names the reader as well |
| hint from the reader or the camera | unchanged | the hint, for 2 s |
| checking | a steady accent outline, insensitive | `Checking…` |
| rejected | flashes red, and the card shakes | the error, in the danger colour |
| Caps Lock | the `CAPS` badge, as long as it is on | `Caps Lock is on`, for 2 s |
| accepted | insensitive | the card turns green; the dialog says `Authorised` as well |

Ten seconds after the reader arms or the last input, the breathing holds on its resting frame, and
input brings it back. A loop on a lock screen that nobody looks at would draw a frame on every output
at every refresh, all night.

"Checking" is a border and a word. Greying the whole card for something that concerns one field would
look like a fault.

### Which message wins

The caption is one line shared by several speakers, so their order is fixed: a status (an error,
"Checking") over the Caps Lock notice, over a hint, over the resting sentence. There is no queue. A
status stays until the next key press, which means the user has chosen to type; the other two time
out after 2 s; the resting sentence is always underneath.

A rejection therefore hides the sentence about the reader for a moment. The lit mark in the field
stays, and keeps saying that a finger is still welcome. If Caps Lock is on, the error says that too
instead of being replaced by it.

## Words

| Condition | Caption |
|---|---|
| password only | `Enter your password` |
| reader armed | `Touch the reader or enter your password` |
| `sudo`, `pkexec` | whatever is live, as in `Look at the camera or enter your password to allow this` |
| no field on the card | `Look at the camera to allow this` |
| nothing left on the card | `Enter your password in the terminal to allow this` |
| reader hints | `Try again`, `Swipe longer`, `Center your finger`, `Remove and try again` |
| the camera gave up | `Didn't see you`, `Didn't recognise you`, `No infrared light` |
| one wrong password | `Wrong password` |
| several, on the lock | `Wrong password (3 attempts)` |
| wrong, with Caps Lock on | `Wrong password  ·  Caps Lock is on` |
| changing user | `Switching…` |
| other text from PAM or greetd | as it came, at most two lines; long text is whole in the tooltip |

The lock and the login screen use the same words for the same mistake.

## The three surfaces

### Lock screen and login screen

Both are drawn by `crates/auth-card`, which knows neither PAM nor the session lock, so the login
screen does not link them. The card is the field and the caption, 360 px wide. Clock and date stand
in the upper third of the screen, the card in the lower third.

They differ in what stands under the card. The lock has a "Switch user" capsule. The login screen has
a row of users when there is more than one, and names the chosen one in the field ("Password for
robin").

Every output shows the card, and all of them show the same state, typed text included. The entry is
emptied the moment Enter takes the password.

### `sudo` and `pkexec`

The polkit agent (`crates/polkit`) draws one card for both, 400 px wide: a shield in a row of 48 px,
a title, the sentence that names what is about to run, the field, the caption, "Run as" when there
is a choice, Details, and the two buttons. A `sudo` has no description from a vendor, so its card
shows the command in a well of its own with "Runs as root" under it. That line is stated and not
coloured as a warning. An alarm on every legitimate `sudo` would leave none for the one that
matters.

The gaps are unequal, so the card reads as three groups instead of nine rows: tight between title and
message, wide before the field, tight again down to the caption.

Cancel, Esc and a click outside the card refuse the request. In the first second a click outside
is ignored, because it was probably meant for the window that asked.

### Networks and VPNs

The same process asks for the password of a network or a VPN (`crates/polkit/src/network_card.rs`), in the
same look and the same queue, so two cards are never up at once. The card has a field for each thing that is
asked for, and "Remember" when the connection asks each time. It is not an elevation: nothing on it can allow
anything as root.

| Condition | Caption |
|---|---|
| one field, several | `Enter it to connect`, `Enter them to connect` |
| the last answer was wrong | `That was not right` |
| empty, too short | `Enter the password`, `The password has at least 8 characters` |

It can come by itself, over a window somebody types in. Then it takes no key until nobody has typed for a
second: what was typed is no password, and NetworkManager would save it over the one it has. The card that
somebody just asked for takes keys at once, and an answer after a second.

## How a request reaches the card

`pkexec` arrives through polkit. `sudo` in a terminal arrives through a PAM module that races the
camera, the reader and the password, and reports to the agent on a socket
([protocol](../protocols/SUDO_CARD.md), `crates/polkit/src/race.rs`). The camera belongs to a face service
([protocol](../protocols/FACE.md), `crates/base-core/src/face.rs`). Neither is part of Posture, and both
are off until the system configuration [names them](../AUTH_PROVIDERS.md). Without them `pkexec` has the
card with a password field, and `sudo` stays in the terminal.

The three are joined on the process that runs the PAM module: `sudo` itself, or the helper that polkit
uses. A message about a card that is already on screen attaches to it instead of drawing a second
one.

- **For `sudo`**, a password typed on the card goes back down the socket and is treated exactly like
  one typed at the terminal. The terminal's prompt stays open, and either can finish. When the module
  hangs up, the card ends.
- **For `pkexec`**, the password goes to polkit's helper, and the helper's `SUCCESS` or `FAILURE` is
  the verdict. The module hanging up only takes the reader and the camera off the card, because the
  helper closes PAM before it reports.

When the camera gives up, the card stays: the caption says why and drops the camera from its
sentence, while the reader and the password go on.

What each part is trusted with:

- The password is verified by the PAM stack in every case, never by the card.
- The agent accepts the module's connection only from root. The module reports which methods are live and
  carries a password, never a decision.
- **A recognised face does not authorise anything.** It arms the Allow button, and the press stays
  explicit. A face is presented by walking into a room, so a match says who is there and not that
  they asked for this. The confirmation goes through the face service and not through PAM, because a PAM prompt
  can be answered by a pipe.

The camera, the card for `sudo`, the pill under the lens and whether typing ends the face check are
settings (`elevate`, see [SETTINGS.md](../SETTINGS.md)). With the camera off, the shutter never opens.

### How NetworkManager reaches it

`crates/devices/src/network/agent.rs` is a secret agent: it registers with NetworkManager, which then calls it
for a password. NetworkManager has no list of agents and asks the one that started last, so Posture looks for
the others by their names on the session bus and takes its registration back while one runs.

- **Who may ask**: every call is checked. The sender has to own `org.freedesktop.NetworkManager`, and root has
  to run it.
- **What is kept**: nothing. "Remember" holds the answer until the connection is up, then has NetworkManager
  save it, and forgets it. NetworkManager asks for it once more then, and gets it.
- **What the card says** is written by Posture, from the kind of the connection. The connection's name, the
  user name and a question from a VPN's server come from elsewhere: they lose invisible characters and are cut
  short. The user name and the server's words are in quotation marks, and have none of their own.
- **The panel's own joins** say themselves that a password is wrong. For as long as one lasts, the panel has an
  agent that answers "nobody" (`OwnJoin`). NetworkManager asks the agent of the process that started a
  connection first.
- **Again and again**: NetworkManager tries what lacked a password anew each time an agent registers. So a
  connection that was cancelled, or that nobody answered, is refused in silence until a person starts it.
  The unlock takes that back for one that nobody answered. It waits until no other question is open, because
  registering anew ends those.

## The face pill

What the camera sees is reported in a pill at the top centre of the built-in screen, under the lens,
on the lock screen and for `sudo` alike. It is always in the same place, so
looking at it turns the face towards the camera, which has no depth sensor.

The pill has one fixed width, so its words change inside a still shape. The face in it is one line and
two eyes (`crates/ui/src/ui/face_mark.rs`). While the camera looks, a short arc of the head runs from
side to side with the eyes. It closes into a ring when a face is found, and on a match the same line
crawls in and becomes the smile, which has landed when the lock opens. The eyes close when there is too
little light, and a miss is a frown while the eyes shake. The line lies on a track and only its ends
move along it (`face_line.rs`); the eyes are free. Each state has its own shape, so it reads without
its colour and with motion turned off. `dev/render.sh --mode preview:face --res 300x330` draws all five.

## Two GTK traps

- **No `line-height` on the caption.** GTK applies it to the font's logical line height and not to
  the font size, so two lines outgrow the space reserved for them. `min-height` is a floor and not a
  cap; what caps the caption is two lines with an ellipsis on the label.
- **Animate with transforms, not margins.** The shake is a transform, so it costs no layout pass and
  moves nothing else.

## Checking it

Render each state and compare the card's bounding box. Only paint may differ.

```sh
for state in "" fp fp-hint fp,error long; do
  POSTURE_PREVIEW_LOCK_STATE="$state" dev/render.sh --mode preview:lock --out "/tmp/lock-$state.png"
done
POSTURE_PREVIEW_CAPS=1 POSTURE_PREVIEW_LOCK_STATE=fp,error dev/render.sh --mode preview:lock
POSTURE_GREET_USERS=a,b dev/render.sh --mode preview:lock
POSTURE_PREVIEW_POLKIT_STATE=fp,prompt,error dev/render.sh --mode preview:polkit
```

`--mode preview:network-password` draws the card for a VPN; `POSTURE_PREVIEW_PASSWORD=wifi`, `again` or
`several` draws others.

`long` is the error that needs both lines, and the case a stray `line-height` breaks.
`POSTURE_PREVIEW_CAPS=1` stands in for the key, since a headless compositor has no keyboard.
