# Contributing to Posture

Issues and pull requests are welcome. Replies are not guaranteed, so for anything large, open an issue
or a small draft first. Check the [roadmap](docs/ROADMAP.md#left-out-on-purpose) for what is left out on
purpose.

## Build and see it

```sh
git clone https://github.com/meros/posture && cd posture
nix develop
cargo build
dev/render.sh --bin target/debug/posture --mode panel --out /tmp/panel.png
```

The last line opens the panel in a compositor of its own, without a screen, and saves a picture. It
needs sway or Poise on your `PATH`, and does not touch your session.

## Before a pull request

`dev/check.sh` runs the format check, clippy and every test, and GitHub runs them again.
[Developing Posture](docs/internals/DEVELOPMENT.md) covers the tools and the crate layout.

- [I want to change ...](docs/internals/ARCHITECTURE.md#i-want-to-change-) says where things are.
- Anything on screen takes its colours, sizes and durations from the
  [design system](docs/internals/design-system.md). A lint checks this.
- For a visible change, add a picture in dark and in light.
- Documentation describes Posture as it is; see [the writing rules](docs/README.md#writing-these-pages).

## Report a problem

[Problem reports](docs/QUALITY.md) are saved on your computer and hold a picture and logs, so read one
before you share any of it. Security problems go through [SECURITY.md](SECURITY.md).
