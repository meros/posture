# Developer tools

Everything in this folder is for people who change Posture. To use Posture, follow
[Install](../docs/INSTALL.md); nothing here is needed for it.

A contributor needs three:

| Script | What it does |
|---|---|
| `dev/check.sh` | Format, clippy and every test. Run it before a pull request |
| `dev/render.sh` | Saves a picture of one part of the shell, in a compositor of its own |
| `dev/cargo-nix.sh` | Writes `Cargo.nix` again after a change to `Cargo.toml` or `Cargo.lock` |

[Developing Posture](../docs/internals/DEVELOPMENT.md) describes these and the rest: measuring, taking
pictures of a whole run, and what GitHub runs. Scripts that belong to the workflows, a release or a
maintainer's own computer say so in their first lines.
