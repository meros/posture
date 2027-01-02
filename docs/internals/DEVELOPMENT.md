# Developing Posture

How to build Posture, look at a change, check it, and find the right crate. In the code the name is
`posture` in lower case; variables that start with `PSTR_` belong to the development scripts, and
`POSTURE_` ones to the program.

## Build and run

You need Nix with flakes; the dev shell brings the compiler, GTK and the tools. To take pictures you
also need `sway` or Poise on your `PATH`: the shell leaves the compositor out on purpose, because a
plain sway there would shadow a build that draws glass.

```sh
git clone https://github.com/meros/posture && cd posture
nix develop
git config core.hooksPath .githooks     # once per clone
cargo build
dev/render.sh --bin target/debug/posture --mode panel --out /tmp/panel.png
```

The last line starts a compositor of its own without a screen, opens the panel in it, and saves a
picture. That is the quickest way to see a change, and it touches nothing in your session.

To use the build as your real shell, stop the service first. The shell is a single instance: while
one runs, a second start only passes its command on.

```sh
systemctl --user stop posture.service
target/debug/posture
```

## Checks

| When | Command | What it covers |
|---|---|---|
| After an edit | `dev/check.sh` | format, clippy and every test |
| With each push | `git push` | format, shell scripts and `Cargo.nix`, in seconds, and nothing for most documents (`.githooks/pre-push`) |
| On a pull request | GitHub (`.github/workflows/checks.yml`) | the same, clippy, every test, the leak soak when a crate changed, and the type check of the VM tests' scripts when a Nix file changed (`nix build -L .#test-scripts`). After the merge again, unless exactly these files have passed (`dev/ci-tested.sh`) |
| On `main` | GitHub (`.github/workflows/main.yml`) | the Nix package, the leak soak against it, and installations in virtual machines, alone and with Poise |
| Every week | GitHub (`.github/workflows/channels.yml`) | the package and the install test with the nixpkgs of stable NixOS and of `nixos-unstable`, as `follows` in somebody's flake does |
| Before an install or a release, and after a change to how something is drawn | `dev/gate.sh` | the leak soak, hidden buffers, live pictures and frame times. Needs a GPU and a calm computer, about five minutes. `--here` leaves the soak to the run on `main`, and `--bin` measures a program that is built |

`dev/check.sh` is the one command to run while you work. It takes the whole workspace, since cargo
compiles only what an edit reaches. `cargo test -p <crate>` uses the same build: cargo alone would give
the libraries other features for each choice of crates and build them again, so every crate has
`posture-same-features` among its dev-dependencies. The check fails when a change to a `Cargo.toml`
breaks this, and says what to do (`dev/check-features.py`). Widget tests run in a headless sway, and each
test program gets a temporary home, so nothing of yours is in reach.

`dev/changed.sh` decides what a change can break, and a file it does not know counts as code. When a
push can change a picture, its last line names `dev/gate.sh`: say in the pull request whether you
ran it. `dev/release.sh COMMIT` checks that a commit can be released and prints the release; its
first lines say what to do before and after.

`nix flake check` evaluates the module beside other desktops (`nix/module-test.nix`), builds the package,
and runs the leak soak against it in the build sandbox. `nix fmt` formats the Nix files.
`nix build .#checks.x86_64-linux.soak` runs the soak alone.

To run each tested commit of `main` on your own computer, minutes after its merge, there is an
optional tool in [`dev/live/`](../../dev/live/README.md).

## Tools

Every script that boots a compositor does so in a private session (`dev/private-session.sh`): its
own runtime directory, a bus without services, and copies of the shell's settings, cache and state.
A run changes nothing in yours. Bubblewrap gives it an empty `/run` and no network, so no program in
it reaches a service of your computer, such as the system bus, polkit or face login
(`dev/test-private-session.sh` tries). `nix develop` has bubblewrap; without it nothing runs.
A module that keeps its state in `/run` shows none in a picture.

The variables that open a page or stand in for a device (`POSTURE_PREVIEW_*`, `POSTURE_PANEL_QUERY`
and the like) work only there; the program reads them through `posture_base_core::demo`.

They draw in software, so a run in the background cannot hold up your desktop's frames. `PSTR_GPU=1`
draws on the GPU, and the tools that time frames or count GPU buffers do that by themselves.

**To look at something**

- `dev/render.sh --mode <surface>` saves a picture of one surface. The start of the script lists the
  surfaces. `--mode windows` and `--mode share` always use the GPU, since live window pictures exist
  only there.

  | Variable | Effect |
  |---|---|
  | `PSTR_THEME=light` | light mode |
  | `PSTR_SCALE=2` | HiDPI |
  | `PSTR_COMPOSITOR=poise` | renders under Poise |
  | `PSTR_LOOK=live` | takes the look of the running session's config |
  | `PSTR_BEFORE="exec ..."` | opens windows behind the glass |
  | `POSTURE_HOST=none` | renders as a machine without the optional integrations |

- `dev/render-all.sh capture DIR` renders every surface in dark and light over two backdrops, and
  `dev/render-all.sh compare BEFORE AFTER` shows what moved between two such runs.
- `dev/filmstrip.sh` lays every frame of one transition out as a contact sheet.
- `dev/video-wallpaper.sh` plays a video wallpaper with the real player, under a systemd user manager
  of its own, and checks what is on the screen through a restart, a crash and a time on battery.
- `dev/readme-shots.sh` makes the pictures in the README, from invented data.
- `dev/showcase/shoot.sh` makes those of sway and SwayFX, each a whole desktop in a sandbox, with the
  configs of [OTHER_COMPOSITORS.md](../OTHER_COMPOSITORS.md). It downloads the paintings, books and music.

**To measure something**

- `dev/frame-bench.sh` times the transitions frame by frame. `--gate` fails over the limits.
- `dev/live-bench.sh` counts what live pictures of windows show and cost:
  [LIVE_PICTURES.md](LIVE_PICTURES.md#checking-it).
- `dev/leak-soak.sh` repeats everything the shell builds and counts widgets, and
  `dev/hidden-buffers.sh` counts the GPU memory that hidden surfaces hold: [LEAKS.md](LEAKS.md).

**Worktrees.** A fresh worktree's `target/` starts from the output of one whose `dev/check.sh`
passed (`dev/warm.sh`; the check saves what it used of it, the dev shell loads it). This is safe only while no code
compiles its worktree's path in: read `CARGO_MANIFEST_DIR` with `std::env::var` when the test runs.
`crates/posture/tests/layering.rs` checks that.

## Code layout

The code is a Cargo workspace. Nix builds each crate as a derivation of its own (`nix/package.nix`,
from the generated `Cargo.nix`), so a rebuild compiles the crate you changed, the crates that use it
and the binary; everything else comes from the store.

`crates/posture/tests/layering.rs` reads the rule from this table. A crate depends only on crates in
earlier rows, or earlier in its own row, so a new crate needs a place here.

| Layer | Crates | What they hold |
|---|---|---|
| Builds | `same-features` | no code: every crate's tests ask for it, so that `cargo -p` and `--workspace` use the same build |
| Foundation | `base-core` | no GTK: spawning work, file watches, the observed-state cell, sway IPC, logind, the providers for face unlock and the sudo card, user names, naming rules, the logger and the panic hook |
| | `tokens` | the design tokens: colour scales, contrast, motion, the emitted CSS variables |
| | `model` | the settings schema and store, keyboard layouts, the wallpaper's parsing |
| | `base-gtk` | the base that needs a widget: surface opacity, the widget census, frame statistics, the Helm's handoff |
| | `ui` | the theme, layer-shell surfaces, motion, the glass material and the UI components |
| Services | `system` | the small services: power, battery, clipboard, inhibitors, tray, MPRIS, the apps that open at login, the workspace of a process, the wallpaper, the session actions; every `systemctl` and `systemd-run` |
| | `host` | integrations that only some machines have |
| | `modules` | what a computer describes for itself: the description, its state and its actions ([Modules](../MODULES.md)) |
| | `audio`, `devices`, `notifyd`, `displays`, `ambient` | sound; network, input and Bluetooth; the notification daemon; output management; night light and the battery saver |
| Features | `jump`, `screenshot`, `quality`, `fp`, `switch-user`, `auth-card`, `lock`, `greet`, `idle`, `video`, `polkit`, `notifications`, `widgets` | Pins, live pictures and the key sheet; screenshots; problem and crash reports; fingerprints; user switching; the card the lock screen and the greeter share; the lock screen; the greeter; the idle manager; the player of a video wallpaper; the polkit agent; the popups; the panel's sections |
| Settings | `settings-kit`, `launcher`, `settings` | the form helpers and the search index; the launcher, which searches it too; the window and its panes (`src/panes/`, none uses another) |
| Surfaces | `label`, `bar`, `panel`, `osd`, `dmenu`, `share`, `app`, `posture` | workspace labels, the status bar, the panel, the OSD, the picker, the screen sharing chooser; the panel process; `main.rs` |

Services other than `ambient` stay clear of the UI layer, so a change to the theme rebuilds none of
them. `Host::here()` in `host` reads which optional integrations a machine has, and whatever draws
one asks it first, so a machine without them never sees a row about them.

After a change to a `Cargo.toml` or to `Cargo.lock`, `dev/cargo-nix.sh` regenerates `Cargo.nix`. The
pre-commit hook does it for you, and the Nix build stops with a message when the file is stale.
