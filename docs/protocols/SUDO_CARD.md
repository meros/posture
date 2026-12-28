# Sudo card protocol, version 1

Between Posture's password agent and a PAM module, so that `sudo` in a terminal gets the same card as
`pkexec`. The module runs inside `sudo`, or inside polkit's helper for `pkexec`. It offers several ways in at
once (the terminal's prompt, the card, a fingerprint, a face) and takes the first. How a computer turns this
on is in [AUTH_PROVIDERS.md](../AUTH_PROVIDERS.md).

"Must" marks what security depends on.

## Transport

Posture listens on a Unix stream socket in the session user's runtime directory:
`/run/user/<uid>/<socket>`, with the name from `auth-providers.json`. The module connects. Messages are JSON
objects, each followed by one NUL byte, at most 16 KiB. Both sides ignore events and fields they do not
know.

**Both sides must check the other with `SO_PEERCRED`:**

- Posture accepts only uid 0. Otherwise any program could draw a password card and be sent what is typed.
- The module must talk only to a listener that runs as the user who owns the session.

The module must find that user from the kernel or logind (`sd_pid_get_owner_uid`), never from the
environment. It should not connect at all for a remote login.

**One connection lasts for one PAM handle**, over retries and until `pam_end`.

## From the module

| Message | When |
|---|---|
| `{"event":"begin","user":"robin","pid":4242,"exe":"/run/wrappers/bin/sudo","cmdline":"sudo id","fp":true}` | Authentication starts. `fp`: the module started a fingerprint check. A second `begin` on the same connection means that the password was wrong |
| `{"event":"channel","channel":"fp","state":"live"}` | A way in opened (`live`) or went away (`closed`). `channel` is `fp` or `face`. The card names only what is live |
| `{"event":"end","won":"password"}` | The module is done: `password`, `fp`, `face` or `none`. For `password` the answer is not known yet |
| `{"event":"granted"}` | PAM accepted the user (`pam_sm_setcred`) |
| *closes the connection* | The PAM handle ended |

`pid`, `exe` and `cmdline` are what the user is shown, and must describe the process that the module runs in.
Posture also uses `pid` to match the request to a card that polkit or the face service already opened.

## From Posture

| Message | When |
|---|---|
| `{"event":"card","shown":true,"face":false}` | The answer to `begin`. `shown`: there is a card. `face`: the camera may be used |
| `{"event":"password","hex":"70c3a4"}` | A password typed on the card: its UTF-8 bytes in hex |
| *closes the connection* | The user cancelled, or has turned the card off |

`card` can come late or never. The module must not wait longer than a moment (200 ms is enough), and then
goes on without a card.

## Rules for the module

- It must never decide about a password. It hands one from the card on exactly as one from the terminal
  (`PAM_AUTHTOK`), and `pam_unix` or its like checks it.
- It must be `sufficient` and must return `PAM_AUTHINFO_UNAVAIL` on every fault. It may grant, and must never
  deny: no card, no reader and no camera all end at the ordinary password prompt.
- The terminal's prompt must stay open beside the card.
- `face: false` must keep the camera off, also with `shown: false`. `face: true` is only permission: the user's own programs could
  send it, so a computer that wants no camera for `sudo` must say so in the PAM configuration.
- **A press that approves a face must not travel here or through a PAM question.** It goes from Posture to
  the face service ([FACE.md](FACE.md#approving-sudo-and-pkexec)). This connection carries nothing that a
  pipe could not already supply.
- It must wipe the password from memory once it has handed it on.

## The fingerprint helper

A module may leave the reader to Posture. As root, it runs `posture fp-verify <user>` and kills it when
another way in wins.

**It must start the helper with an empty environment**, apart from `POSTURE_FP_FD` below. Inside `sudo`, the
environment belongs to whoever called it, and the helper's answer grants root.

- Exit 0: this user's finger matched. Anything else: no usable reader.
- It does not exit on a finger that did not match; it keeps trying until it is killed.
- `POSTURE_FP_FD` may name the write end of a pipe. The helper writes one byte, `R`, once the reader is
  ready, which is the time to send `channel: fp, live`. It keeps the pipe open until it ends, and ends when
  the module closes the other side.

## Versions

A change that an older side would misread gets a new number in `auth-providers.json`. New optional fields
and events do not.
