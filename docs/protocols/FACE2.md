# Face protocol, version 2

> **Not in use yet.** Nothing speaks this, and it can still change until something does. What Posture speaks
> today is [version 1](FACE.md). The plan is in [#345](https://github.com/meros/posture/issues/345).

Between a **service** that knows faces and a **client** that wants to know whether somebody is there: a lock
screen, a login screen, a PAM module, a settings page. The service owns the camera, the saved faces, the
decision and the count of failures. The client owns everything that a person sees.

This page and [se.meros.Face2.xml](se.meros.Face2.xml) are all that is needed to write either side.

- "Must" marks what security depends on. Each such rule has a number: **S** for the service, **C** for every
  client, **M** for a client that runs as root, **A** for the program that shows the card with Allow. They
  are [listed below](#the-rules), with how each can be tested.
- "Should" is for comfort or for privacy beyond that.
- A **look** is one saved face. One person can have several, for example with and without glasses.
- A **try** is one request, from the call to its one answer.

## In one minute

```
→ Verify("unlock", 1000, "q7Jd…", "t1", {})
~ Progress("looking")
~ Progress("moveCloser")
~ Progress("scanning")
← "match", {"uid": 1000, "purpose": "unlock", "nonce": "q7Jd…"}
```

`→` is a call, `←` its answer, `~` a signal. The answer to `Verify` **is** the result. There is exactly one,
because a call on D-Bus has exactly one. If the service dies, the bus answers in its place with an error.

## Transport

D-Bus, on the system bus.

| What | Value |
|---|---|
| Interfaces | `se.meros.Face2.Manager`, `.Request`, `.Camera`, `.Approver` |
| Object | `/se/meros/Face2` |
| Bus name | The service's own, for example `org.example.Face`. The interface is shared, the name is not |

**Which service.** A client must take the bus name from a place that only root can write (C1). Posture reads
`/etc/posture/auth-providers.json`:

```json
{ "face": { "protocol": 2, "name": "org.example.Face", "account": "example-face" } }
```

`account` is the account that the service runs as, `root` if it is left out. A service should not run as
root: it reads pictures from a device that somebody else may have plugged in.

One service is named, never a list. With several, the weakest would decide.

**Connecting, for a client:**

1. Use the fixed address `unix:path=/run/dbus/system_bus_socket`. Never take it from the environment (C2):
   inside `sudo` the environment belongs to whoever called it.
2. Ask the bus to start the service if needed (`StartServiceByName`), then `GetNameOwner`. The answer is a
   unique name such as `:1.42`, which the bus never gives to anybody else.
3. Ask the bus who that is (`GetConnectionUnixUser`). If it is not the expected account, stop (C3).
4. Send every call to the unique name, and take signals and calls only from it (C4). Any program may send a
   signal to any other on the system bus. The sender's name is the one part that it cannot choose.
5. Watch `NameOwnerChanged` for that name. When it goes, every open try is over, and is a no (C5).

**The bus's policy, for a service.** It ships a file in `/usr/share/dbus-1/system.d/`:

```xml
<busconfig>
  <policy user="example-face">
    <allow own="org.example.Face"/>
    <allow send_interface="se.meros.Face2.Approver"/>
  </policy>
  <policy context="default">
    <allow send_destination="org.example.Face"/>
  </policy>
</busconfig>
```

Only the service's account may own the name (S1). Nobody else can call a client's `Approver`, as the bus
refuses method calls that no policy allows.

**Who is asking.** The service must ask the bus for the caller's uid, and never believe a message about it
(S2).

**Time limits.** D-Bus libraries often give up on a call after 25 seconds. A client must set a limit of its
own for `Verify`, `Detect` and `AddLook`: the try's `timeoutMs` plus 5 seconds, and 20 more for `approve`.
Where polkit can show a dialog first, 125 seconds more, also for `RemoveLooks` and `ResetLockout`.
When it runs out the client calls `Cancel`, and the try is a no, whatever comes later (C6).

**What the other side does not know does no harm.** Unknown keys in an `a{sv}`, unknown feedback and unknown
property values are ignored. An unknown outcome is a no (C7). An unknown purpose is refused (S3). A key with
a wrong type counts as missing. Codes are written like `noMatch`, to agree with
[systemd's draft](#systemds-draft).

**Size.** A text in a call is at most 256 bytes unless it says otherwise, and has no control characters.

## Who may do what

| | The user, for themself | Another user | Root, for anybody |
|---|---|---|---|
| `Verify` with `unlock` or `app`, `Detect` | In an active local session | No | No |
| `Verify` with `login` or `approve` | No | No | Yes |
| `GetStatus`, `ListLooks` | Yes | No | Yes |
| `AddLook`, `RemoveLooks`, `ResetLockout` | In an active local session, after [the dialog for administrators](#looks-adding-listing-removing) | No | Yes |
| `RegisterApprover`, `Decline` | In an active local session | No | No |

- "An active local session" is what logind says: the user's session is on a seat, in front, and not remote
  (S4). So a user who was switched away, and one who has only an SSH connection, cannot use the camera. For
  `approve` it is the session of `uid` that counts.
- The answer to somebody who may not ask must be the same whether that user exists, has a face here or not
  (S5).
- uid 0, system accounts and uids without an account must be refused as `uid`, whoever asks (S6).
- Root that asks for a user is a small part of the system that runs as root, such as a PAM module.
  For another user's name there is no way through polkit: nobody needs one.

## Errors

An error says that the caller did something wrong or is not allowed. The camera stays off. Everything that
can happen in the world is an *outcome* and not an error.

| `se.meros.Face2.Error.…` | When |
|---|---|
| `NotAllowed` | See the table above. Also when polkit said no or its dialog was closed |
| `InvalidArgument` | An unknown purpose, a nonce or token with a wrong form, a nonce for the second time |
| `InUse` | The token names a try that is still open; or this user has an approver already |
| `TooMany` | More than 4 open requests from one connection |
| `NotSupported` | The service does not have this [feature](#what-the-service-can-do) |

A client treats any error, also one from the bus itself, as a no. It should not ask again by itself after
`NotAllowed`, `InvalidArgument` or `NotSupported`.

## A try

`Verify(purpose, uid, nonce, token, options)` → `(outcome, details)`

| Argument | |
|---|---|
| `purpose` | `unlock`, `login`, `approve` or `app` |
| `uid` | Whose face it must be. A number and not a name, as one account can have several names |
| `nonce` | 22 to 64 characters of `A-Z a-z 0-9 _ -`, from at least 128 random bits, new for each try (C8) |
| `token` | 1 to 64 characters of `A-Z a-z 0-9 _`. It makes the request's path |
| `options` | `timeoutMs` (`u`): how long to look, 1000 to 30000, 10000 if missing. The service uses the nearest it allows. For `approve` also [what is asked](#approving) |

| Purpose | For | A press is needed |
|---|---|---|
| `unlock` | A session that is locked already | No |
| `login` | Opening a new session | The look starts after the person chose the account or pressed a key |
| `approve` | `sudo`, `pkexec` and the like | Yes, and it goes [through the service](#approving) |
| `app` | An app that asks again who is there | Yes, shown by the app after the match |

**A face is passive.** It is seen in passing, and says who is there but not that they want this. So for
everything but `unlock` a client must ask for a deliberate act as well (C9). The property `Passive` says so
and is always true here.

### The request object

While a try is open it has an object at `/se/meros/Face2/request/<sender>/<token>`. `<sender>` is the
caller's unique name without the `:`, with each `.` as `_`. The caller `:1.99` with the token `t1` gets
`/se/meros/Face2/request/1_99/t1`. So it can listen before it calls, and misses nothing.

- `Progress(feedback, details)` is sent only to the caller, and never broadcast (S7).
- `Cancel()` ends the try. The answer to `Verify` still comes, with the outcome `cancelled`.
- Only the caller may use the object. For others it does not exist (S7).
- The service must handle a caller's messages in the order they came, so that a `Cancel` right after
  `Verify` finds its try (S8).

### States

```
        refused (an error, camera off)
          ↑
Verify ──→ checked ──→ looking ⇄ scanning ──→ answered
              │            │         │            ↑
              └────────────┴─────────┴────────────┘
                 any reason in the table of outcomes
```

For `approve` two states are added: the card is shown before *looking*, and the service waits for the press
after *scanning*, with the camera off.

### Outcomes

Every try must end with exactly one answer (S9), within `timeoutMs` plus 2 seconds, and 17 more for
`approve`. For `AddLook` that time starts after polkit's dialog. It holds also when the try is cancelled, the
computer goes to sleep, the camera is pulled out, or the service is stopped in an orderly way. The camera must
be off within 1 second after the end of a try (S10).

| `outcome` | Meaning | `details` | Counts as a failure | What a client does |
|---|---|---|---|---|
| `match` | It is this user | `uid` `u`, `purpose` `s`, `nonce` `s`; for `approve` also `confirmed` `b` | Sets the count to 0 | See C10 |
| `noMatch` | A face was compared and is not theirs | | Yes | Says so. May ask again when the person acts |
| `notLive` | Not a real face, or not sure that it is | | Yes | Says that it did not work, and no more |
| `noFace` | Nobody was seen | | No | Waits until somebody arrives |
| `timeout` | A face was seen, but never well enough to compare | | No | May ask again |
| `tooDark` | There was not enough light | | No | Says so |
| `lockedOut` | Too many failures, before this try or with it | `lockedFor` `u` | | Names the password, and until when |
| `notEnrolled` | This user has no look for a camera that is here | | No | Does not ask again for this lock |
| `notAvailable` | It cannot work now | `reason` `s` | No | Depends on the reason |
| `busy` | Another try has the camera | | No | May ask again after a second |
| `declined` | The person said no, or nobody pressed Allow in time | | No | Falls to the password |
| `noApprover` | Nobody can show the card. The camera stayed off | | No | Falls to the password |
| `cancelled` | Ended from outside | `by` `s` | See S13 | Depends on `by` |
| `lost` | The camera went away during the try | | See S13 | May ask once more |
| `error` | Anything else | | See S13 | May ask once more |

`reason` is one of `noCamera`, `cameraInUse` (by another program), `cameraCovered`, `noModel`, `disabled`
(the system's owner turned this purpose off), `addAgain` (the looks no longer fit the service) or `unknown`.

`by` is one of `caller`, `preempted` (a more important try), `sleep`, `session` (the session is no longer in
front) or `stopped` (the service is ending).

**A client may take it as a yes only if** the answer came to this very call, the outcome is `match`, and
`uid`, `purpose` and `nonce` are those it sent (C10). A missing key is a no. After a client has called
`Cancel`, or has seen the computer go to sleep, a `match` for that try counts for nothing (C11).

### Feedback

Codes and no text: the service does not know the person's language. It sends one when it changes, and at
most 10 a second. The first comes within a second. An unknown code leaves on the screen what was there.
Directions are the person's own: `moveLeft` means towards their left hand.

| `feedback` | Tell the person | Android | systemd's draft |
|---|---|---|---|
| `looking` | That the camera looks, and sees no face | `FIRST_FRAME_RECEIVED`, `NOT_DETECTED` | none: send nothing |
| `scanning` | To hold on, a face is being checked | `GOOD`, `INSUFFICIENT` | `scanning` |
| `lost` | That the face went out of view | `NOT_DETECTED` | `lost` |
| `moveCloser` | | `TOO_FAR` | `moveCloser` |
| `moveFurther` | To move back | `TOO_CLOSE` | `moveFurther` |
| `moveLeft`, `moveRight`, `moveUp`, `moveDown` | | `FACE_TOO_LEFT`, `…_RIGHT`, `…_HIGH`, `…_LOW` | `recenter` |
| `recenter` | To face the camera in the middle | | `recenter` |
| `lookAtCamera` | | `POOR_GAZE`, `PAN_`, `TILT_`, `ROLL_TOO_EXTREME` | `recenter` |
| `holdStill` | | `TOO_MUCH_MOTION` | `scanning` |
| `blink` | | | `blink` |
| `tooDark` | To turn on a light | `TOO_DARK` | none: `scanning` |
| `noInfrared` | That the camera's own light does not work. Not the person's fault | | none: `scanning` |
| `tooBright` | To turn away from the light | `TOO_BRIGHT` | none: `scanning` |
| `uncoverFace` | | `FACE_OBSCURED`, `MOUTH_COVERING_DETECTED` | none: `scanning` |
| `darkGlasses` | To take them off | `DARK_GLASSES_DETECTED` | none: `scanning` |
| `moreThanOne` | That more than one face is in view | | none: `scanning` |
| `cleanCamera` | | `SENSOR_DIRTY` | none: `scanning` |
| `turnLeft`, `turnRight`, `lookUp`, `lookDown` | Only while adding | `ENROLLING_MOVEMENT_1`, `_2` | not in the draft |
| `tooSimilar`, `tooDifferent` | Only while adding: change the pose; be the same person | the same names | not in the draft |

**Feedback must depend on the picture alone, never on the comparison (S11).** "Hold still" only for a face
that is nearly right would say how close it is. For the same reason `notLive` must not depend on whose face
it would have been: otherwise it says "the photo is good, only the trick is not".

### When two want the camera

One try has the camera at a time. The order is `unlock` and `login`, then `approve`, `AddLook`, `app`,
`Detect`.

- A more important one ends the one that runs, which gets `cancelled` by `preempted`.
- An equal or less important one is answered `busy` at once. There is no queue: the person who waits in it
  has gone by then.

### Sleep, sessions and a service that stops

- Before sleep the service must end every try (`cancelled` by `sleep`), refuse new ones in the same way, and
  turn the camera off (S12). It holds a delay lock of logind for that. A try that began before sleep must
  never match after it, also when there was no time for a warning: compare `CLOCK_BOOTTIME` with
  `CLOCK_MONOTONIC`.
- After waking nothing goes on by itself. The client asks again.
- When the user's session leaves the front, their tries end with `cancelled` by `session` (S4). A `login` has
  no session yet and goes on.
- When the caller leaves the bus, its tries end and the camera goes off (S10).
- When the service stops in an orderly way it answers every try with `cancelled` by `stopped` and then
  leaves the bus.

## Locked out

The count of failures is the service's, for each user, over all purposes, callers and cameras. A client has
none to offer: if it had, leaving the card and coming back would start it again.

- **What counts (S13).** A try in which a face was compared and did not match, or was not real, is one
  failure, however it ends. So cancelling just before the answer, pulling the camera out or making the
  service stop saves nothing. A try is at most one failure. The count must be on disk before the answer is
  sent.
- **How many (S14).** After at most 5 failures in a row: locked for at least 30 seconds, and at least twice
  as long after each further failure, up to an hour. After at most 20 in a row: locked until
  `ResetLockout`. A system's owner may make this stricter.
- **How long it holds (S15).** Over a new caller, a restart of the service and a restart of the computer. A
  change of the clock must not shorten it. After a restart of the computer a timed lock starts again in full.
- **What ends it.** Time, for a timed one, and then the count stays. A `match` sets the count to 0.
  `ResetLockout(uid)` ends any lock and sets the count to 0. The user calls it through
  [the dialog for administrators](#looks-adding-listing-removing), or root calls it (S16). Removing and adding
  looks changes neither the lock nor the count.
- **Never by a face (S31).** From the moment the service asks polkit about `ResetLockout` until it has the
  answer, it must end every `approve` that runs (`cancelled` by `preempted`) and answer every new one with
  `busy`, whoever it is for. So no face can answer that dialog, also if a timed lock runs out meanwhile. The
  password can, and a finger where the dialog takes one. Root must not call it because of a face (M1).
- Opening a lock screen with the password does not end a lock by itself, as a lock screen is not root. A PAM
  module that is root can do it at the next login or `sudo` with a password.
- `lockedFor` is the time left in seconds, rounded up. 0 means until `ResetLockout`. It is a length and not a
  time of day, so a wrong clock does not matter.

A stranger in front of the camera can lock the face out. That costs the owner one password.

## The state for a user

`GetStatus(uid)` answers at once, and must not open the camera.

| Key | |
|---|---|
| `state` `s` | `ready`, `busy`, `lockedOut`, `notEnrolled` or `notAvailable`. If several are true, the last of them in this order: `busy`, `notAvailable`, `notEnrolled`, `lockedOut` |
| `reason` `s` | With `notAvailable`, as above |
| `lockedFor` `u` | With `lockedOut`, as above |
| `looksId` `s` | Random text that changes each time a look is added, and not when one is removed. Empty when there is none. Somebody who keeps it can see that a face was added |

`StatusChanged(uid)` says that it is worth asking again. The service sends it to each connection that has
asked `GetStatus` for this uid and is still there, and to nobody else (S7). After a restart of the service a
client asks again.

A client takes the state as a hint for what to show. What counts is the answer to `Verify`.

## Looks: adding, listing, removing

Whoever can add a face can open the computer for good. So for a user's own account, `AddLook`, `RemoveLooks`
and `ResetLockout` go through the computer's normal dialog for administrators, which is polkit's (S16). Root
needs no dialog. For another user's account only root may call them.

| Action of polkit's | For | Default |
|---|---|---|
| `se.meros.face2.add-look` | `AddLook` | `auth_admin`, in an active local session only |
| `se.meros.face2.remove-looks` | `RemoveLooks` | the same |
| `se.meros.face2.reset-lockout` | `ResetLockout` | the same |

The service ships them in `/usr/share/polkit-1/actions/se.meros.face2.policy`. Each looks like this:

```xml
<action id="se.meros.face2.add-look">
  <description>Add a face</description>
  <message>Authentication is needed to add a face that can unlock this computer</message>
  <defaults>
    <allow_any>no</allow_any>
    <allow_inactive>no</allow_inactive>
    <allow_active>auth_admin</allow_active>
  </defaults>
  <annotate key="org.freedesktop.policykit.owner">unix-user:example-face</annotate>
</action>
```

Without the last line polkit answers only a service that runs as root.

**What this means.** The dialog accepts whatever this computer accepts for administrators:

- **A finger is enough to add a face** where a finger can answer the dialog.
- **A face is enough to add another face**, with a press on Allow, where `approve` is turned on. It is off
  unless the system's owner turned it on.
- Somebody who is not an administrator needs one to add their own face.
- polkit does not tell a service how somebody proved who they are. So neither the service nor a rule of
  polkit's can ask for the password alone for these actions. An owner who wants it stricter can write a rule
  that refuses them, which leaves them to root, or that allows them to one group. Or they can take the finger
  and the face out of the dialog, in the PAM file `polkit-1`, for everything it is used for.

**Each time anew (S30).** The service must ask polkit for every call, about the connection that called
(`system-bus-name`), and never keep a yes for a later one. The defaults are `auth_admin` and not
`auth_admin_keep`, with which polkit itself would remember it for some minutes.

- The service lets polkit show the dialog only if the call has the D-Bus flag `ALLOW_INTERACTIVE_AUTHORIZATION`.
  A client sets it when a person pressed something. Without it, and when a dialog is needed, the error is
  `org.freedesktop.DBus.Error.InteractiveAuthorizationRequired`.
- A no, a closed dialog, a polkit that does not answer and 2 minutes without an answer are all `NotAllowed`.
- The camera is off until the yes, and the call does not yet count as having it: the dialog could need it.
  `timeoutMs` starts with the yes. If the caller cancels or is gone, the service takes the question back
  (`CancelCheckAuthorization`), and a yes that comes later counts for nothing.

`AddLook(uid, name, token, options)` → `(outcome, details)` works like a try: the same request object,
`Cancel`, feedback, priority and limits.

| Option | |
|---|---|
| `timeoutMs` `u` | 10000 to 180000, 60000 if missing |
| `camera` `o` | Which camera. The service chooses if it is missing |
| `fewPoses` `b` | For somebody who cannot turn the head. Feature `fewPoses`. What it costs in safety is the service's to say |
| `preview` `h` | Where to write [what the camera sees](#the-picture-while-adding). Feature `preview` |

`Progress` has `step` and `steps` (`u`) in its details while adding. `steps` can change, `step` never goes
back.

| `outcome` | |
|---|---|
| `added` | `details` has the look's `id` `s` |
| `alreadyAdded` | This user has this face already. Nothing was saved |
| `tooMany` | No room for one more. At least 5 looks for each user should fit |
| `notSamePerson` | The face changed on the way |
| others | `noFace`, `timeout`, `tooDark`, `notLive`, `notAvailable`, `busy`, `cancelled`, `lost`, `error`, as above |

- A look is saved whole or not at all. If the caller is gone before the end, nothing is saved (S17).
- The service must not say that another user has this face (S5).
- Adding never counts as a failure and never ends a lock.

`ListLooks(uid)` gives for each look `id` `s`, `name` `s` (at most 64 characters, as given), `added` `t`
(seconds since 1970), `camera` `s` (its name) and `usable` `b`. The id is random and never used twice.

`RemoveLooks(uid, ids)` removes those named, all of them or none. An unknown id is `InvalidArgument`. When it
answers, they are gone from the disk, and a try that runs for this user has ended with `cancelled` by
`preempted`, so that a removed face cannot still match (S18).

**A look belongs to the camera that it was added with (S19).** With another camera it must not be used.

**A look belongs to the account and not to the number (S20).** The service keeps the account's name with its
uid, and uses a look only if both still agree. Otherwise a new account with an old number would open for the
person who had it before.

### The picture while adding

A person who sees themself is done faster. Only `AddLook` has this, never `Verify` (S21).

The caller makes a stream socket pair and gives one end. The service writes frames and never reads. Each is
a header of 16 bytes and then the picture:

| Bytes | |
|---|---|
| 0–3 | `F2PV` |
| 4–7 | Width, 1 to 1280, little endian |
| 8–11 | Height, 1 to 1280, little endian |
| 12–15 | 1: one byte for each pixel, grey. 2: three bytes, red, green, blue. Little endian |

Rows go from the top, without padding, and not mirrored. The client mirrors it. The service writes at most
15 frames a second, leaves whole frames out if the reader is slow, and never waits for it. It closes its end
when the try ends. The client checks the header before it makes room. Nobody writes a picture to disk or to a
log (S21).

## Somebody is there

`Detect(token, options)` → `(outcome, details)`, with the feature `presence`. It looks for any face, compares
it with nobody, and does not touch the count. The outcomes are `face`, and those of `Verify` that fit. The only
option is `timeoutMs`. It proves nothing, and a client must not open anything for it (C12).

## Cameras

Each camera is an object under `/se/meros/Face2/camera/`. They come and go with the signals of
`org.freedesktop.DBus.ObjectManager` at `/se/meros/Face2`. The service reads this from the system and keeps
the camera off.

| Property | |
|---|---|
| `Name` `s` | For a person. It can come from the device itself, so show it as plain text |
| `Kinds` `as` | `color`, `infrared`, `depth` |
| `BuiltIn` `b` | True only if the system says that it cannot be unplugged |
| `Allowed` `b` | Whether the service may use it for `Verify` |
| `Liveness` `as` | How it tells a real face from a fake: `blink`, `motion`, `infrared`, `depth`, `texture`. Empty: it does not |
| `LivenessOn` `b` | Whether that is turned on |
| `Claims` `a{sv}` | [How good it is](#how-good-it-is) |

**A camera that can be plugged in must not be used until the system's owner allowed it (S22).** In 2021 a
small USB device that said it was an infrared camera and sent saved pictures opened
[Windows Hello](https://www.cyberark.com/resources/threat-research-blog/bypassing-windows-hello-without-masks-or-plastic-surgery).
The owner allows one in the service's own settings, which only root can write. This helps against a stranger
with a gadget, and not against one who copies the numbers of a camera that was allowed.

When the camera of a running try goes away, the try ends with `lost`. The service does not go on with another
one.

## How good it is

A service says what it knows, for each camera together with its model. `Claims` has:

| Key | |
|---|---|
| `basis` `s` | `unknown`, `testedByAuthor` or `certified`. Missing means `unknown` |
| `far` `d` | *False accept rate*: how often a stranger gets in by their own face. 0.0001 is one in 10,000 |
| `frr` `d` | *False reject rate*: how often the right person is refused |
| `iapar` `d` | *Impostor attack presentation accept rate*: how often a fake gets in, for the **worst** kind of fake that was tried |
| `attacks` `as` | Which fakes were tried: `print`, `screen`, `video`, `paperMask`, `mask3d` |
| `people` `u` | With how many persons it was measured |
| `report` `s` | Where the report is (`https://`). Needed for `certified` |

The names and their meaning are
[FIDO's](https://fidoalliance.org/specs/biometric/requirements/Biometrics-Requirements-v3.0-fd-20230111.html).

- A number is for a whole try, and not for one picture of it: thirty pictures are thirty chances.
- `far` and `frr` are the upper end of an 80 % confidence interval, as FIDO counts them, and not the best that
  was seen.
- With `unknown` there are no numbers. A number from somebody else's data or from the model's own paper is
  `unknown`: it says nothing about this camera.
- It is measured with the settings that are in use. If they change, or `LivenessOn` is false, `iapar` goes.
- A service must not claim what it has not measured (S23). No program can check that. So a client shows it as
  the service's word, and must not open more because of it by itself (C13).

To compare: FIDO's lower level asks a laboratory for a `far` under 1 % and the maker's own tests for one in
10,000. Its higher level asks the laboratory for one in 10,000. For `iapar` they ask at most 15 % and 7 %.
Microsoft asks for a `far` under one in 100,000 and a true accept rate over 95 %.

**In words for a person,** a client could say: no liveness check, or one that is off: "A photo of you may open
it. Convenient, not safe." A check that is on, with an `iapar` of at most 0.07: "Hard to fool with a picture."
Everything else: "Not known how easily it is fooled."

## What the service can do

| Property | |
|---|---|
| `Version` `u` | 2 |
| `Service` `s` | Name and version of the program, for problem reports |
| `Passive` `b` | Always true |
| `Purposes` `as` | Those that are turned on. `approve` and `login` must be off until the system's owner turns them on (S24) |
| `Features` `as` | Any of `approve`, `manage`, `presence`, `preview`, `fewPoses` |
| `TemplateProtection` `s` | What a saved face is safe from: `none` (root can read it), `tpm` (useless on another computer) or `hardware` (root cannot read it) |

A service can leave every feature out. What is left is `Verify` for `unlock`, `GetStatus`, `ListLooks`,
`ResetLockout` and the cameras, and that is a whole service.

## Approving

`approve` is for `sudo` and `pkexec`. A recognised face must not give administrator rights by itself. It
takes a press on Allow, and that press goes from the card straight to the service.

**The press must never go through PAM (M2).** A pipe can answer a question of PAM's (`yes | sudo -S id`). A
face in front of the camera and one line of shell would then be root.

Three programs take part: the **module** that asks as root, the **service**, and the **approver** that shows
the card in the user's session.

1. At the start of a session the approver calls `RegisterApprover("/org/example/approver")` and has an object
   there with the interface `se.meros.Face2.Approver`. It stays registered until it leaves the bus or calls
   `UnregisterApprover`. There is one for each user. A second is refused with `InUse` (S25).
2. The module calls `Verify` with `approve`, and with what is asked in the options: `program` `s`, the path of
   the program it runs in, and `command` `s`, the command line, up to 4096 bytes.
3. The service looks for the approver of that `uid`. If there is none: `noApprover`. Otherwise it calls
   `Asked(id, uid, details)` **before** the camera goes on, and waits at most 2 seconds for the answer. No
   answer or an error is `noApprover` (S26).
4. It calls `Progress(id, feedback)` while it looks.
5. When the face matched, it turns the camera off and calls `Confirm(id)`. **The answer to that call is the
   press.** It waits at most 15 seconds, as the person could have left by then.
6. It answers the module. `confirmed` is true only if the face matched *and then* the approver answered
   `Confirm` with true (S27). However the try ended, it calls `Ended(id, outcome)`.

`details` of `Asked` has `pid` `u`, which the service takes from the bus and not from the module, `program`,
`command`, `lookFor` `u` (milliseconds) and `camera` `s`. `id` is random.

- The approver must run as the user whose face it is, in an active local session (S25). The service calls it
  by its unique name. Otherwise one person could ask in another's name, wait until they sit down, and press.
- `Decline(id)` says no at any time. The camera goes off and the module gets `declined`. Typing a password can
  do that. Only the approver that was asked may call it.
- No answer, an error, an approver that is gone and an unknown `id` are all a no (S27).
- The module must check `confirmed` besides C10 (M3), and go on to the password after anything else (M4). It
  must not ask at all for somebody who came over the network (M5).

The approver:

- must take calls only from the service that it registered with (A1), and decline a `uid` that is not its own
  (A2)
- must show what is asked before it can be allowed, as plain text (A3)
- must answer true only after a press on a button that the person could see, made after `Confirm` came (A4).
  A key that was already down does not count. The button should wait a third of a second, for the press that
  was meant for something else
- must decline while the screen is locked (A5)
- must register again when the service's name gets a new owner, after the same checks (C3). Until then every
  request ends with `noApprover`. A service that ends when it has nothing to do should stay while an approver
  is registered
- needs room for one request only: the service answers a second one with `busy`, and that one goes on to the
  password

**What this does not stop.** A program that already runs as the user can register first, draw no card, and
answer true. It then needs the user's face in view, and `sudo` or `pkexec` to be set up for this. It could
also add a face that way, which stays. The press keeps out the
pipe, the remote login and the person walking by, and not the malware that is already in. That is why
`approve` is off until the owner turns it on.

## The rules

**How it is tested:** *bus*: the kit of [#351](https://github.com/meros/posture/issues/351) can, over the bus
alone. *picture*: it needs a person, or a service that takes its pictures from a file. *restart*: it needs
root to restart the service or the computer. *reading*: no test can show it, somebody has to read the code.
*client*: the made-up service makes the mistake, and the client has to hold.

| Rule | The service must … | Test |
|---|---|---|
| S1 | let only its own account own its bus name | bus |
| S2 | take the caller's uid from the bus | bus |
| S3 | refuse an unknown purpose | bus |
| S4 | serve a user only while their session is local, active and in front, and end their tries when it is not | bus, with two accounts |
| S5 | not tell others whether a user exists, is known or has the same face | bus; the face: picture |
| S6 | refuse uid 0, system accounts and uids without an account | bus |
| S7 | send progress, results and states only to whoever asked, and hide requests from others | bus |
| S8 | handle the messages of a caller in order | bus |
| S9 | answer every try exactly once, in time | bus. After a crash the bus answers |
| S10 | turn the camera off within a second after a try ends or its caller is gone | bus, and the device's state |
| S11 | let feedback and `notLive` say nothing about how close a face was, and put that number in no answer, log or file | log: picture; the rest: reading |
| S12 | end all tries before sleep, and never match after it for a try from before | bus, with a made-up logind |
| S13 | count a failed comparison however the try ends, and save it before the answer | picture |
| S14 | lock after at most 5 failures, and until `ResetLockout` after at most 20 | picture |
| S15 | keep count and lock over callers, restarts and changes of the clock | picture, restart |
| S16 | let only root, or the user themself after a yes from polkit, add, remove and reset | bus, with a made-up polkit |
| S17 | save a look whole or not at all, and not for a caller that is gone | picture |
| S18 | have a removed look gone, also for the try that runs | picture |
| S19 | use a look only with its camera | picture, two cameras |
| S20 | use a look only for the account it was made for, by name and uid | picture, root |
| S21 | give pictures only while adding, and write none to disk or log | picture, reading |
| S22 | use a camera that can be unplugged only after the owner allowed it | reading |
| S23 | claim only what was measured | reading |
| S24 | have `approve` and `login` off until the owner turns them on | bus, on a fresh install |
| S25 | accept one approver for each user, running as that user in an active local session | bus |
| S26 | not open the camera for `approve` before the approver has answered `Asked` | bus, and the device's state |
| S27 | set `confirmed` only for a yes to `Confirm` that came after the match | picture |
| S28 | refuse a nonce that this connection has used before | bus |
| S29 | never send a key or password. The name `secret` is kept for that and not used | bus |
| S30 | ask polkit for each call, about the calling connection, and never keep a yes | bus, with a made-up polkit |
| S31 | answer no `approve` with a match while polkit is asked about `ResetLockout` | bus, with a made-up polkit |

S28 needs no list on disk: a connection's unique name is never used again. Remembering its last 256 nonces is
enough, and the check that counts is the client's.

| Rule | Every client must … | Test |
|---|---|---|
| C1 | take the service's name from a place only root can write | reading |
| C2 | use the fixed address of the system bus | client |
| C3 | check the account that owns the name | client |
| C4 | talk to the unique name, and ignore signals and calls from any other sender | client |
| C5 | count a service that is gone as a no | client |
| C6 | have a time limit of its own, and ignore what comes after it | client |
| C7 | count every outcome that it does not know as a no | client |
| C8 | send a new random nonce with each try | client |
| C9 | ask for a deliberate act for everything but `unlock` | client |
| C10 | accept a `match` only with its own uid, purpose and nonce, as the answer to this call | client |
| C11 | ignore a `match` after it cancelled or the computer went to sleep | client |
| C12 | open nothing for `Detect` or for a state | client |
| C13 | not open more because of a claim | reading |

| Rule | A client that is root must … | Test |
|---|---|---|
| M1 | not end a lock because of a face | client |
| M2 | never carry the press itself | reading |
| M3 | accept `approve` only with `confirmed` | client |
| M4 | go on to the password after anything else, and never deny because of a face | client |
| M5 | not ask for a remote login | client |

| Rule | An approver must … | Test |
|---|---|---|
| A1 | take calls only from the service's unique name | client |
| A2 | decline for another uid | client |
| A3 | show what is asked first, as plain text | client |
| A4 | say yes only for a press that came after `Confirm` | client |
| A5 | decline while the screen is locked | client |

## Attacks, and what holds

| What somebody tries | What happens |
|---|---|
| Another user on this computer asks for your face | `NotAllowed`, and no word on whether you have one (S4, S5) |
| A program sends the lock screen a made-up "match" | There is no such signal. A result is the answer to a call, and the bus lets nobody else answer it |
| A program sends made-up progress, or a made-up card | The sender is not the service (C4, A1). Calls to an approver are refused by the bus already |
| A program takes the bus name while the service restarts | The bus's policy refuses (S1), and the account would be wrong (C3) |
| Yesterday's "match" is sent again | It answers no open call, and has another nonce (C10) |
| A late "match" for a try that was cancelled | Counts for nothing (C11), also if the next try is open: another call, another nonce |
| A "match" for `app` is used for `sudo` | The purpose is in the answer (C10), and `confirmed` is missing (M3) |
| The service dies in the middle | The bus answers with an error, and the name goes (C5). No failure was told before it was saved (S13) |
| The service hangs | The client's own limit (C6). The password is there all the time (M4) |
| Sleep in the middle | `cancelled` by `sleep`. After waking an old try is worth nothing on either side (S12, C11) |
| Two screens ask at once | The more important one gets the camera, and an equal second one `busy` |
| A program of your own keeps the camera busy | The face is gone and the password works. It can also see that you are there, as it can with any camera you may use |
| The second user switches in while the first one's lock screen looks | The first one's try ends by `session`. Its answer cannot open the second one's |
| `sudo` in a session that is switched away, or over SSH | No camera (S4, M5) |
| The camera is pulled out | `lost`. What was compared counts (S13) |
| A gadget that says it is a camera | Not used (S22) |
| Trying photos one by one, leaving the card each time | The count is the service's (S13 to S15). No number says "closer" (S11) |
| A restart, or setting the clock, to end a lock | The lock holds (S15) |
| A minute at your open computer, to add a face | Needs the dialog for administrators each time (S16, S30). It takes the password, and a finger or a face [where the computer lets them answer it](#looks-adding-listing-removing) |
| A program asks for the dialog and hopes that you say yes | The dialog says that a face is to be added. Posture tells you when one was |
| A yes for one face, used for a second | polkit is asked again (S30) |
| Ending a lock with the face that is locked, or by adding a new one | Not with a face (S31), and a new look does not end it |
| Your account is deleted, and somebody gets its number | The name does not fit (S20) |
| `yes \| sudo -S id` with your face in view | There is no question to answer (M2) |
| A very good photo, mask or film | Depends on the camera and the model alone. This is what `iapar` is for |
| Somebody holds the computer to your face while you sleep | Not solved here. A service should want open eyes that look at the camera |
| A program that already runs as you | See [Approving](#approving) |

## Examples

Each stands for itself. `⇢` is a call from the service to the approver, `⇠` its answer.

**1. Not recognised, then locked out.** The fifth failure in a row:

```
→ Verify("unlock", 1000, "fK2w…", "t5", {"timeoutMs": 8000})
~ Progress("looking")
~ Progress("scanning")
← "lockedOut", {"lockedFor": 30}
→ Verify("unlock", 1000, "Zp0c…", "t6", {})
← "lockedOut", {"lockedFor": 21}
```

**2. The password was quicker.** The answer to `Cancel` and the one to `Verify` can come in any order:

```
→ Verify("unlock", 1000, "b81x…", "t1", {})
~ Progress("scanning")
→ Cancel()                       on /se/meros/Face2/request/1_99/t1
←                                to Cancel
← "cancelled", {"by": "caller"}  to Verify
```

**3. The service dies.** The client did nothing wrong, and the password works:

```
→ Verify("unlock", 1000, "m3Rt…", "t1", {})
~ Progress("looking")
← error org.freedesktop.DBus.Error.NoReply    from the bus
~ NameOwnerChanged("org.example.Face", ":1.42", "")
```

**4. `sudo` with a press.** On the left the module, on the right the approver:

```
→ Verify("approve", 1000, "Xw9e…", "s1",
         {"program": "/usr/bin/sudo", "command": "sudo systemctl restart foo"})
                          ⇢ Asked("r8", 1000, {"pid": 31844, "program": "/usr/bin/sudo",
                                  "command": "sudo systemctl restart foo", "lookFor": 10000,
                                  "camera": "Front camera"})
                          ⇠
                          ⇢ Progress("r8", "scanning")
                          ⇢ Confirm("r8")
                          ⇠ true
← "match", {"uid": 1000, "purpose": "approve", "nonce": "Xw9e…", "confirmed": true}
                          ⇢ Ended("r8", "match")
```

**5. A face is added** from a settings page:

```
→ AddLook(1000, "With glasses", "a1", {})    with ALLOW_INTERACTIVE_AUTHORIZATION
                                             polkit shows its dialog, and says yes
~ Progress("recenter", {"step": 0, "steps": 3})
~ Progress("turnLeft", {"step": 1, "steps": 3})
~ Progress("turnRight", {"step": 2, "steps": 3})
← "added", {"id": "c41f09e2"}
```

**6. Another user is curious:**

```
→ GetStatus(1000)                from uid 1001
← error se.meros.Face2.Error.NotAllowed
```

## Left out, and why

| What | Why |
|---|---|
| How close a face was | It tells somebody with a photo how to make a better one |
| Raw pictures, outside adding | The same, and nobody needs them |
| Who is this, among many | A wrong yes gets more likely with each person. A client always knows whom it asks about |
| Watching all the time | The camera is on for a try, and then off. When to look is the client's choice |
| Text for the person | It would be in the wrong language |
| A key or password after a match | Without hardware that checks the face itself it would promise what it cannot hold. So a keyring stays with its password. `secret` is the name kept for it (S29) |
| Adding a face only with the password | It would need a program of its own beside the computer's normal dialog, with a second set of rules. [What the dialog means](#looks-adding-listing-removing) is said instead |
| "A lock screen is there", as version 1 has it | A program of the user's could say so as well. It kept nobody out |
| Changing the name of a look | Remove it and add it again |

## The other systems

Where each has what. "–" means that the interface read for this page has nothing for it.

| | This | fprintd | Windows Hello | Android | Apple | systemd's draft |
|---|---|---|---|---|---|---|
| Layer | Service | Service | System and dialog | Dialog, with a service below | System and dialog | The dialog's side |
| One try | A call and its answer | `VerifyStart`, signals, `VerifyStop` on a claimed device | `WinBioVerify`; for apps a dialog | `authenticate`, ended by a callback | `evaluatePolicy` and one reply | One conversation |
| Cancelled | `cancelled`, and by whom | `verify-no-match` | `Canceled` | `CANCELED` | `userCancel`, `appCancel`, `systemCancel` | `start` again |
| Who counts failures | The service | The caller (`max-tries` of `pam_fprintd`) | The system, `RetriesExhausted` | The service, `onLockoutTimed`, `onLockoutPermanent` | The system, `biometryLockout` | The authenticator, `antiBruteFource` |
| Not a real face | `notLive` | – | `WINBIO_FACE_SPOOF_DETECTED` | – | – | – |
| A press for a face | Needed but for `unlock` | – | – | `setConfirmationRequired`, a hint, on by default | – | – |
| Adding needs | A polkit action, each time anew | A polkit action | – | A token made from the password | – | – |
| A face was added since | `looksId` | – | – | `getAuthenticatorId` | `evaluatedPolicyDomainState` | – |
| How good it is | `Claims` | – | Asked of the maker | Three classes | – | – |
| Gives a key | No | No | – | Strongest class only | – | An idea in its second part |

Read for this page:

- fprintd's [interface](https://gitlab.freedesktop.org/libfprint/fprintd/-/blob/master/src/net.reactivated.Fprint.Device.xml)
  and [source](https://gitlab.freedesktop.org/libfprint/fprintd/-/blob/master/src/device.c)
- Microsoft on [face sign-in](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/windows-hello-face-authentication),
  [what it asks of makers](https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/windows-hello-biometric-requirements),
  [WinBioVerify](https://learn.microsoft.com/en-us/windows/win32/api/winbio/nf-winbio-winbioverify),
  [its reject codes](https://learn.microsoft.com/en-us/windows/win32/secbiomet/winbio-reject-detail-constants) and
  [the dialog's results](https://learn.microsoft.com/en-us/uwp/api/windows.security.credentials.ui.userconsentverificationresult)
- Android's [BiometricPrompt](https://developer.android.com/reference/android/hardware/biometrics/BiometricPrompt.Builder),
  [face interface](https://android.googlesource.com/platform/hardware/interfaces/+/refs/heads/main/biometrics/face/aidl/android/hardware/biometrics/face/),
  [classes](https://source.android.com/docs/security/features/biometric) and
  [how they are measured](https://source.android.com/docs/security/features/biometric/measure)
- Apple's [error codes](https://developer.apple.com/documentation/localauthentication/laerror-swift.struct/code) and
  [LAContext](https://developer.apple.com/documentation/localauthentication/lacontext)
- FIDO's [requirements for biometrics, 3.0](https://fidoalliance.org/specs/biometric/requirements/Biometrics-Requirements-v3.0-fd-20230111.html)
- [polkit](https://www.freedesktop.org/software/polkit/docs/latest/polkit.8.html), on actions, defaults and who may ask
- the [request object of the portals](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Request.html)

### What fprintd's faults taught

| Known fault | Here |
|---|---|
| A check that the caller stopped is reported as `verify-no-match` ([source](https://gitlab.freedesktop.org/libfprint/fprintd/-/blob/master/src/device.c), `verify_result_to_name`) | `cancelled` is an outcome of its own |
| The device is reported to stay claimed when its caller dies ([#214](https://gitlab.freedesktop.org/libfprint/fprintd/-/work_items/214)) | Nothing is claimed. A try ends with its caller (S10) |
| Sleep in the middle blocks the reader ([#173](https://gitlab.freedesktop.org/libfprint/fprintd/-/work_items/173), [#216](https://gitlab.freedesktop.org/libfprint/fprintd/-/work_items/216)) | S12 |
| Starting, hearing the end and stopping are three steps that can cross | One call |

### systemd's draft

[The draft](https://github.com/systemd/systemd/pull/39855) is a protocol between an authenticator and the
program that draws the login. It is one layer up: an authenticator would be a *client* here, as root, and hand
on what it hears. It is a draft, and this table follows its text of November 2026. Feedback is in
[its own table](#feedback).

| Here | There, while `face` runs beside another way in | There, when `face` is the only one |
|---|---|---|
| The try starts | `face` with `primary: false` | `face` with `primary: true` |
| `match`, and for `login` the act, for `approve` `confirmed` | `authenticationSuccessful` | the same |
| `noMatch`, `notLive` | `faceFailed`, `retrying` true if the client asks again | `authenticationFailed`, `incorrect` |
| `lockedOut` with a time | `faceFailed`, `retrying` false | `authenticationFailed`, `antiBruteFource` with `until` = now + `lockedFor`. Its `attempts` is not known here |
| `lockedOut` until `ResetLockout` | the same | `authenticationFailed`, `custom`. Not `accountLocked`: the password still works |
| `timeout`, `noFace`, `tooDark`, `lost`, `error`, `busy` | `faceFailed`, `retrying` true if the client asks again | `authenticationFailed`, `custom` |
| `notEnrolled`, `notAvailable`, an error | `face` is not offered, or `faceFailed` with `retrying` false | `authenticationFailed`, `custom` |
| `cancelled` by `caller` | nothing, the client knows | nothing |
| `cancelled` by others | like `lost` | like `lost` |
| `declined`, `noApprover` | `faceFailed`, `retrying` false | `authenticationFailed`, `custom` |

What has no place there: a press for a passive way in, why a face failed, and "no face is in view".

## Version 1 in this version

A service that speaks [version 1](FACE.md) can be put behind this one with an adapter, and a client can have
both behind one door. Everything a version 1 service says has a place here:

| Version 1 | Here |
|---|---|
| `Verify`, `purpose: unlock` | `Verify` with `unlock` |
| `Verify`, `purpose: elevate`, on the socket for root | `Verify` with `approve`, as root |
| `user`, a name | `uid` |
| `looking`; `dark`; `face` | `looking`; `noInfrared`; `scanning` |
| `look_at_screen`, `hold_still`, `move_closer` | `lookAtCamera`, `holdStill`, `moveCloser` |
| `match`, `exit` 0 | `match` with `uid`, `purpose`, `nonce`. The adapter adds the first two from what it asked |
| `no_match`; `no_face`; `deadline`; `too_dark` | `noMatch`; `noFace`; `timeout`; `tooDark` |
| `preempted`; `Busy` | `cancelled` by `preempted`; `busy` |
| `Cooldown`; `LockedOut` | `lockedOut`. Version 1 does not say until when, so an adapter leaves `lockedFor` out |
| `NoModel`; `RecipeMismatch`; `Unavailable` | `notEnrolled`; `notAvailable` with `addAgain`; with `unknown` |
| `Denied`; `Replay`, `InvalidArgument` | The errors `NotAllowed`; `InvalidArgument` |
| `declined` | `declined` |
| `RegisterAgent`, `role: confirm` | `RegisterApprover` |
| `announce`, `progress`, `confirm`, `cancel` | `Asked`, `Progress`, `Confirm`, `Ended` |
| `ConfirmReply` with `allow`; `deny` | The answer to `Confirm`; `Decline`, or false |
| `confirmed` | `confirmed` |

**What is lost:**

- `RegisterAgent` with `role: lock`. [It kept nobody out.](#left-out-and-why) An adapter holds that connection
  itself for as long as the screen is locked.
- `exit`, which said the same as `outcome` a second time.
- A service without D-Bus. Version 1 needs only a socket, so it also works before the bus is there.
- The service reads `exe` and the command line of whoever asks from the kernel. Here the module, which is
  root, says them about itself, as a service without root cannot read them all. `pid` still comes from the
  kernel, through the bus.

**What an adapter for a version 1 service cannot give:** looks, claims, cameras, liveness, `GetStatus` beyond
`ready` and `notAvailable`, and who cancelled. `Claims` is then `unknown`.

A client reads a missing `lockedFor` as "for now".

## Versions

A change that an older side would misread gets a new interface name (`Face3`). New optional keys, feedback
codes, reasons and features do not. A new outcome does not either, as it is a no for whoever does not know it
(C7).
