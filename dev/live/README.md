# Run tested commits of main on your own computer

Developer tools that put a tested commit of `main` on the developer's own computer. Users do not need them:
install Posture with the NixOS module, as [INSTALL.md](../../docs/INSTALL.md) says.

| Command | What it does |
|---|---|
| `live.sh COMMIT` | Installs one commit and restarts Posture on it, at once or at the unlock. Your apps stay open |
| `live.sh --unmeasured COMMIT` | The same without measuring how it draws on this computer |
| `live.sh --back` | Goes back one version, and to the system's own when there is none before |
| `live.sh --status` | Says which version runs, and whether it was measured |
| `live.sh --auto` | Finds the newest commit that passed, and installs it at a good moment. For a timer |

## What happens

1. **Prepare**, while GitHub still tests: build the package, and run `dev/gate.sh --bin` on it when
   `dev/changed.sh` says that it draws differently from the version in use. On battery, or
   when the computer stays busy for five minutes, the commit is installed first and measured later. A version that
   is ready stays ready until a newer one is, so an unlock at any moment has something to install.
2. **Wait** until the workflows Checks and Main have passed on GitHub and a restart is safe. The screen must be
   open by logind and, on Poise, by the compositor. Nobody may be typing a password
   (`crates/base-core/src/asking.rs`, and polkit's helper for a version without that file), NixOS may not be
   switching the system, and `wf-recorder` may
   not run. A sign that cannot be read counts as a
   locked screen: Posture is the lock screen.
3. **Restart** the three services together and look at them for eight seconds. Each must run the new version and
   stay up, the shell must answer on the bus, and the next lock screen must be warm. If not, the version before
   comes back and a notification says so. The same goes for a service that crashes three times in the first hour.

Measured on a laptop in use: a build takes one to five minutes and the measurements three to eight, both next to
GitHub's tests, which take 6 to 20. The first commit that installed itself ran **11 minutes after its merge and
24 seconds after its tests had passed**. Behind a locked screen it is ready, and starts a few seconds after the
unlock. The log says the time for each: `LIVE: <commit> after 11 s, 676 s after its merge`.

**Measured later**: once the computer has mains power and is calm (tried at most every half an hour), the version in use is measured, one time for
all commits since the last measured one. When it is too slow, it stays, and a notification names the commits that
can be the reason. `live.sh --status` says what is not measured yet.

## What it needs

- A checkout with its branch `main` checked out, whose remote `origin` is the repository.
- `gh`, logged in, `git`, `jq` and `nix`. `--auto` also uses `systemd-ac-power`.
- The units `posture`, `posture-idle` and `posture-polkit-agent`, and **a system that can start another version
  than its own**. The NixOS module does not do that. Each unit and command must start through a small script that
  chooses, and the program `posture-in-use` must print what it chooses: `STORE-PATH COMMIT`. The script refuses
  to work without that program.

The choice is between the system's own Posture and `~/.local/state/nix/profiles/posture`. The file `commit` in
that profile holds the time of the commit, the version of the C library, and the commit. Take the profile only when

- its commit is **newer** than the system's, so that an old version never takes over, whichever was updated last.
  A system switch can come before an install, after it or in the middle of it: the newer of the two runs;
- its C library is **not older** than the system's. The lock screen loads the system's PAM modules, and with an
  older library no password would open it.

**Never let root or the login screen choose this way.** The greeter, its fingerprint agent and the helpers of PAM
must stay the system's: a user can replace what is in the profile. The greeter speaks to its agent and no other
part does (`crates/posture/tests/layering.rs`), so those two always fit. The session meets the system only through
fprintd and logind, the protocols for [faces](../../docs/protocols/FACE.md) and
[sudo](../../docs/protocols/SUDO_CARD.md), which have a version number, and the files in `/etc/posture`.

Settings are shell variables in the environment or in `~/.config/posture/dev-live.conf`. All are optional:

| Variable | Default | Meaning |
|---|---|---|
| `POSTURE_LIVE_WAIT` | `3000` | How many seconds `live.sh COMMIT` waits for you to unlock the screen |
| `POSTURE_LIVE_JOBS`, `POSTURE_LIVE_CORES` | `2`, `4` | How much of the computer a build may use |
| `POSTURE_LIVE_TURN` | `180` | How many seconds it waits for Poise's installer, when that replaces Poise at the same moment |
| `POSTURE_LIVE_KEEP` | `5` | How many versions stay for `--back` |
| `POSTURE_LIVE_UNIT` | `posture-live.service` | The service that runs `--auto` |

## What it changes

- The Nix profile `~/.local/state/nix/profiles/posture`, and the three services, which restart.
- `main` in the checkout moves forward to the commit.
- Notes go to `~/.local/state/posture/live/`, and a worktree for the measurements to `~/.cache/posture-live`.

## Run it on a timer

Nothing here installs a timer, and it does nothing until you have installed one commit by hand. With these two
files in `~/.config/systemd/user/`, and the path of your checkout in place of `%h/posture`,
`systemctl --user enable --now posture-live.timer` starts one:

```ini
# posture-live.service
[Service]
Type=oneshot
ExecStart=%h/posture/dev/live/live.sh --auto
SuccessExitStatus=2
```

```ini
# posture-live.timer
[Timer]
OnCalendar=*:0/2

[Install]
WantedBy=timers.target
```

## Stop it

| To | Do |
|---|---|
| Stop the updates | `touch ~/.config/posture/no-live` |
| Remove the timer | `systemctl --user disable --now posture-live.timer`, and delete the two files |
| See what it does | `journalctl --user -u posture-live` |
| Go back one version | `live.sh --back`. The timer leaves the version you left alone, and installs the next commit |
| Return to the system's version, also when Posture does not start | From another terminal, such as `Ctrl+Alt+F3`: `rm ~/.local/state/nix/profiles/posture`, then `systemctl --user restart posture-idle posture posture-polkit-agent` |
