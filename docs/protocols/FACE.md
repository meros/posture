# Face protocol, version 1

Between Posture and a service that knows faces. The service owns the camera, the enrolled faces and the
decision. Posture shows what is going on, and collects the press that approves a `sudo`. How a computer
turns a service on is in [AUTH_PROVIDERS.md](../AUTH_PROVIDERS.md).

"Must" marks what security depends on.

## Transport

[Varlink](https://varlink.org) over a Unix stream socket: JSON objects, each followed by one NUL byte. The
interface is called `se.meros.Face1`. That is the name of this protocol and not of one service, so every
service uses it.

- A call is `{"method": "se.meros.Face1.<Method>", "parameters": {…}}`. `"more": true` asks for several
  replies.
- A reply is `{"parameters": {…}}`, with `"continues": true` when more follow.
- An error is `{"error": "se.meros.Face1.<Name>", "parameters": {…}}` and ends the call.
- A message is at most 8 KiB. Both sides ignore fields they do not know.

## Two sockets

| Socket | Who connects | For |
|---|---|---|
| Session socket, named in `auth-providers.json` | Posture, as the user of the session | Unlocking, and the press that approves an administrator's request |
| A root-only socket of the service's own | The PAM module | Asking for a face check for `sudo` or `pkexec` |

Posture never uses the second one. It is in this document because the rules for a press span both.

- The session socket must be opened by root, as a systemd socket unit of the system is. Posture checks the
  peer's uid with `SO_PEERCRED` and refuses any other.
- It should be reachable only for accounts that may log in at this computer. "Is this person at the
  computer" is worth protecting too.
- The service must not call `listen` on it again after giving up root: that changes the uid that Posture sees.
- The service must take the caller's identity from `SO_PEERCRED`, never from the message. On the session
  socket a caller can only ask about itself.

## Unlocking the lock screen

For as long as the screen is locked, Posture holds one connection open:

```
→ {"method":"se.meros.Face1.RegisterAgent","more":true,"parameters":{"role":"lock"}}
← {"parameters":{"ok":true}}
```

**The connection is the registration.** When it closes, the lock is over. Nothing else is sent on it. If the
service restarts, Posture registers again before the next attempt. The service should refuse an unlock
while that user has no lock agent, and must refuse a user's second one while the first is alive.

When somebody arrives (a presence sensor, the lid, waking from sleep), Posture opens another connection:

```
→ {"method":"se.meros.Face1.Verify","more":true,
   "parameters":{"purpose":"unlock","nonce":"5f0c…","progress":true}}
← {"parameters":{"event":"progress","progress":{"state":"looking"}},"continues":true}
← {"parameters":{"event":"progress","progress":{"state":"face","hint":"look_at_screen"}},"continues":true}
← {"parameters":{"event":"result","outcome":"match","nonce":"5f0c…","exit":0}}
```

| `state` | Meaning |
|---|---|
| `looking` | Frames arrive, with no face in them |
| `dark` | The camera's own light does not light anything |
| `face` | A face is in view. An optional `hint` refines it: `look_at_screen`, `hold_still`, `move_closer` |

`exit` is the verdict:

| `exit` | `outcome` or error | What Posture does |
|---|---|---|
| 0 | `match` | Unlocks |
| 11 | `no_match`, `no_face`, `deadline` | Tries again, up to 15 s after the arrival |
| 13 | `too_dark` | Says so, and tries again |
| 14 | `preempted`, `Busy`, `Cooldown` | Tries again shortly |
| 15 | `LockedOut` | Stops until the next arrival |
| 1 | `Unavailable` | Tries once more, then stops for this lock |
| 10 | `NoModel`, `RecipeMismatch` | Stops for this lock |
| 16 | `Denied`, `Replay`, `InvalidArgument` | Stops for this lock |
| 17 | `declined` | Stops for this lock |

An error has no `exit`; Posture goes by its name, and tries again after one it does not know.

- Posture unlocks only when `exit` is 0, `outcome` is `match` **and** `nonce` is the one it sent.
- The service must accept each nonce once. It is 16 to 64 characters of `A-Z a-z 0-9 _ -`.
- The service must limit how often somebody can try, and lock out after repeated failures. Posture's own
  limits are for comfort.
- Closing the connection cancels the attempt: the camera must go off.
- Progress is sent only when `"progress": true` asked for it. A caller that did not ask takes the first
  message as the answer.
- The service must not send or log how close a face was. A score for each attempt is what somebody with a
  printed photo needs to improve it.

Whoever can fool the service opens the lock screen. A plain colour camera can be fooled with a photo.

## Approving sudo and pkexec

**A recognised face must not grant administrator rights by itself.** It says who is there, not that they
asked for this. It takes a press on Allow, and the press goes from Posture to the face service.

**The press must never travel through PAM.** A PAM question can be answered by a pipe (`yes | sudo -S id`), so
a face in front of the camera and one line of shell would be root.

1. Posture's password agent registers on the session socket and holds the connection:

   ```
   → {"method":"se.meros.Face1.RegisterAgent","more":true,"parameters":{"role":"confirm"}}
   ← {"parameters":{"ok":true},"continues":true}
   ```

2. The PAM module, as root, calls `Verify` on the service's root-only socket with `"purpose": "elevate"`, a
   `user` and a `nonce`. The service must refuse this purpose on the session socket. It must refuse uid 0,
   system accounts and unknown names as `user`: the name can come from the caller. It must refuse with
   `Denied` before the camera opens when that user has no confirm agent.
3. The service tells Posture what happens, on the connection from step 1:

   ```
   ← {"parameters":{"id":"q7","stage":"announce","purpose":"elevate","target_user":"robin",
      "peer":{"uid":0,"pid":31844,"exe":"/run/wrappers/bin/sudo","cmdline":"sudo systemctl restart foo"}},
      "continues":true}
   ```

   | `stage` | When | Posture |
   |---|---|---|
   | `announce` | Before the camera opens | Shows the card and what is asking |
   | `progress` | `state` or `hint` changed | Shows it under the lens |
   | `confirm` | The face matched | Makes Allow work. A press before this counts for nothing |
   | `cancel` | The attempt ended, in any way | Takes the camera off the card. `outcome` says why, or is `error` |

   `id` names the attempt and is the same in all four. `peer` is the process that runs the PAM module, read
   by the service from the kernel. Posture uses `peer.pid` to find the card that is already on screen for
   this request.
4. Posture answers on a new connection. `decision` is `allow` or `deny`:

   ```
   → {"method":"se.meros.Face1.ConfirmReply","parameters":{"id":"q7","decision":"allow"}}
   ← {"parameters":{"accepted":true}}
   ```

   Posture hangs up as soon as it has sent this. The service must read the message all the same.
5. The service answers the PAM module with a `result` that carries `"confirmed": true` only for a match
   that was allowed.

- **The press must come from the person whose face it is.** The service must announce an attempt only to an
  agent that runs as `user`, and must accept `ConfirmReply` only from that uid. Otherwise one account could
  ask for administrator rights as another, wait until that person sits down, and press Allow. Posture
  declines every attempt whose `target_user` is not its own.
- An answer counts only for an attempt that is still open. An `allow` before the `confirm` stage must not count. No answer, a closed
  connection and a timeout all count as `deny`.
- There must be at most one confirm agent for each user. A second must be refused while the first is alive.
- A `deny` during the check, which typing a password sends, must turn the camera off.
- The PAM module must check `outcome`, `confirmed` and its own `nonce`, and must fall through to the
  password on anything else.

What this does not stop: a program that already runs as the user can register as the agent, or answer for
it. The press keeps out the pipe, the remote login and the person walking by.

## Versions

A change that an older side would misread gets a new version, a new interface name (`Face2`) and a new
number in `auth-providers.json`. New optional fields, hints and error names do not.
