# Face unlock and the card for sudo

Posture can let a camera unlock the lock screen, and can show its password card for `sudo` typed in a
terminal. Both need a service that Posture does not contain. This page is about turning them on; the two
protocols are for somebody who writes such a service:

| Provider | What it adds | Protocol |
|---|---|---|
| Face service | The lock screen opens for your face, and a face plus a press on Allow can answer `sudo` and `pkexec` | [Face, version 1](protocols/FACE.md) |
| Sudo module (PAM) | `sudo` in a terminal gets the card that `pkexec` has | [Sudo card, version 1](protocols/SUDO_CARD.md) |

There is no published provider for either yet. Without one, Posture asks for the password or the
fingerprint, `sudo` stays in the terminal, and settings and search do not mention the rest.

## Turning one on

On NixOS, name the provider. This tells Posture where it is. Installing and starting it, and adding a
module to the PAM stack, is the provider's own configuration.

```nix
programs.posture.authProviders = {
  face.socket = "/run/example-face/session.sock";
  sudoCard.enable = true;
};
```

That writes `/etc/posture/auth-providers.json`:

```json
{
  "face": { "protocol": 1, "socket": "/run/example-face/session.sock" },
  "sudo_card": { "protocol": 1, "socket": "posture-sudo.sock" }
}
```

| Name | Value |
|---|---|
| `face.socket` | The absolute path of the face service's session socket |
| `sudo_card.socket` | The name of the socket that Posture opens in `$XDG_RUNTIME_DIR`. Letters, digits, `-`, `_` and `.`, ending in `.sock` |
| `protocol` | The version of the protocol the provider speaks. This Posture knows `1` |

Log out and in after a change: each process reads the file once, when it starts.

The switches for each user (`idle.face_unlock`, `elevate.face`, `elevate.terminal_card`) are in
[Settings](SETTINGS.md#lock-and-sleep). They can only turn off what the system has turned on.

## Why it is not a setting

A face service can open your lock screen, and the sudo module is sent the password you type. So only the
system's owner may choose them:

- The file must belong to root, and nobody else may be able to write it. Otherwise Posture ignores it.
- No setting and no environment variable names another file or another face socket.
- The process that opened the face socket must be root, or Posture does not talk to it.
- An entry with a mistake, or with a protocol version this Posture does not know, turns that provider off
  and leaves the other on. The journal says why.

Off always means the password. No provider can take the password away.
