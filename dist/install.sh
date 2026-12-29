#!/bin/sh
# For packagers, not an installer: docs/INSTALL.md has the way to install Posture. It compiles
# nothing and sets up no PAM.
#
# Installs what belongs beside the `posture`, `posture-idle` and `posture-video` programs:
# the systemd user units, the keys for sway and Poise, the icon, and the short commands. The Nix
# package runs it too, so this is the one list.
#
#   dist/install.sh PREFIX [DESTDIR]
#
# PREFIX is where the programs run from (/usr, or a store path). DESTDIR is
# put in front of it while a package is built.
set -eu

prefix=${1:?usage: dist/install.sh PREFIX [DESTDIR]}
root=${2:-}$prefix
here=$(cd "$(dirname "$0")" && pwd)

install -d "$root/bin" "$root/lib/systemd/user" "$root/share/posture/sway"
for unit in "$here"/systemd/*.service "$here"/systemd/*.target; do
  sed "s|/usr/bin/|$prefix/bin/|" "$unit" > "$root/lib/systemd/user/$(basename "$unit")"
done

install -m644 "$here"/sway/*.conf "$root/share/posture/sway/"

icons="$root/share/icons/hicolor"
install -d "$icons/scalable/apps" "$icons/symbolic/apps" "$root/share/applications"
install -m644 "$here/icons/posture.svg" "$icons/scalable/apps/"
install -m644 "$here/icons/posture-symbolic.svg" "$icons/symbolic/apps/"
# Not in a launcher's list: it gives Posture's own windows their name and icon.
install -m644 "$here/dev.posture.panel.desktop" "$root/share/applications/"

# A command per verb that a compositor binds or another program calls
# (crates/posture/src/main.rs).
for verb in osd polkit-agent screenshot label pin keybinds lock; do
  printf '#!/bin/sh\nexec %s %s "$@"\n' "$prefix/bin/posture" "$verb" > "$root/bin/posture-$verb"
  chmod 755 "$root/bin/posture-$verb"
done
