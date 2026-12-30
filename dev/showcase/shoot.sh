#!/usr/bin/env bash
# The pictures of sway and SwayFX in the README and docs/OTHER_COMPOSITORS.md. Each is a desktop of
# its own in a sandbox: a user "demo", no network, and no program, file or setting of whoever runs it.
# The compositor's config is the one that the page gives its readers, word for word.
#
#   dev/showcase/shoot.sh [--bin PATH] [SCENE...]     # all of dev/showcase/scenes without a name
#
# SHOWCASE_WORK keeps the downloads and the raw pictures (~/.cache/posture-showcase).
# SHOWCASE_LIMIT: seconds for one scene (300); a busy computer needs more.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)" repo="$(cd "$(dirname "$0")/../.." && pwd)"
bin="$repo/target/release/posture"
[ "${1:-}" != --bin ] || { bin="$2"; shift 2; }
bin="$(realpath "$bin")"
work="${SHOWCASE_WORK:-${XDG_CACHE_HOME:-$HOME/.cache}/posture-showcase}"; mkdir -p "$work"
built() { nix build --impure -f "$here/apps.nix" "$1" --no-link --print-out-paths; }
# shellcheck disable=SC2034 # shoot picks one of the two by name
apps="$(built apps)" sway="$(built sway)" swayfx="$(built swayfx)"
export PATH="$apps/bin:$PATH"
bash "$here/get.sh" "$work/assets"

shoot() {
  local scene="$1" shell out="$work/$1" dir
  shell="$(sed -n 's/^# on: //p' "$here/scenes/$scene.sh")"
  dir="$(mktemp -d /tmp/pstr-show-XXXX)"
  rm -rf "$out"; mkdir -p "$out" "$dir"/{home,run}; chmod 700 "$dir/run"
  printf 'demo:x:1000:1000:Demo:/home/demo:/bin/sh\n' >"$dir/passwd"; printf 'demo:x:1000:\n' >"$dir/group"
  # A battery that is always as full.
  mkdir -p "$dir"/power/{AC,BAT0}; printf 'Mains\n' >"$dir/power/AC/type"; printf '0\n' >"$dir/power/AC/online"
  local fact; for fact in type=Battery scope=System present=1 status=Discharging capacity=82 power_now=7200000 \
    energy_now=46740000 energy_full=57000000 energy_full_design=60000000 voltage_now=11800000; do
    printf '%s\n' "${fact#*=}" >"$dir/power/BAT0/${fact%%=*}"; done
  # The blocks of the page: the first is for both, the second is what SwayFX adds.
  python3 -I - "$repo/docs/OTHER_COMPOSITORS.md" "$shell" >"$dir/config" <<'PY'
import re, sys
blocks = re.findall(r"^```sway\n(.*?)^```$", open(sys.argv[1], encoding="utf-8").read(), re.S | re.M)
print("\n".join(blocks[: 2 if sys.argv[2] == "swayfx" else 1]))
PY
  local gl=(); [ ! -e /run/opengl-driver ] || gl=(--ro-bind /run/opengl-driver /run/opengl-driver)
  timeout "${SHOWCASE_LIMIT:-300}" bwrap --unshare-all --die-with-parent --hostname demo --uid 1000 --gid 1000 \
    --ro-bind /nix /nix --proc /proc --dev /dev --dev-bind /dev/dri /dev/dri --ro-bind /sys /sys \
    --ro-bind "$dir/power" /sys/class/power_supply --tmpfs /tmp --tmpfs /run "${gl[@]}" --tmpfs /etc \
    --symlink "$apps/bin" /bin --dir /usr/bin --symlink "$apps/bin/env" /usr/bin/env --symlink "$apps/share" /usr/share \
    --ro-bind "$dir/passwd" /etc/passwd --ro-bind "$dir/group" /etc/group \
    --ro-bind "$repo/dist/sway/posture.conf" /etc/sway/config.d/posture.conf \
    --bind "$dir/home" /home/demo --bind "$dir/run" /run/user/1000 --ro-bind "$dir/config" /config \
    --ro-bind "$here" /show --ro-bind "$repo/crates" /crates --ro-bind "$work/assets" /assets --bind "$out" /out \
    --ro-bind "$(dirname "$bin")" /posture --ro-bind "$repo/dev/pointer.py" /pointer.py \
    --clearenv --setenv PATH "${!shell}/bin:$apps/bin" --setenv HOME /home/demo --setenv USER demo \
    --setenv SHELL /bin/sh --setenv LANG C.UTF-8 --setenv TZ UTC --setenv XDG_RUNTIME_DIR /run/user/1000 \
    --setenv XDG_DATA_DIRS "$apps/share" --setenv FONTCONFIG_FILE /show/fonts.conf --setenv GSETTINGS_BACKEND keyfile \
    --setenv XCURSOR_PATH "$apps/share/icons" --setenv XCURSOR_THEME Adwaita --setenv GDK_DEBUG no-portals \
    --setenv GTK_A11Y none --setenv WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS 1 --setenv GST_PLUGIN_SYSTEM_PATH_1_0 "$apps/lib/gstreamer-1.0" \
    --setenv DBUS_SYSTEM_BUS_ADDRESS unix:path=/nonexistent --setenv POSTURE_DRY_SESSION 1 --setenv POSTURE_HOST showcase \
    --chdir /home/demo dbus-run-session --config-file=/show/bus.conf -- bash /show/inside.sh "$scene" \
    >"$out/log" 2>&1 || true
  rm -rf --one-file-system "$dir"
  for picture in "$out"/*.png; do
    [ -e "$picture" ] || { echo "$scene: no picture, see $out/log"; return 1; }
    cwebp -quiet -q 88 -m 6 -sharp_yuv "$picture" -o "$repo/docs/screenshots/$(basename "$picture" .png).webp"
    echo "$(basename "$picture" .png): $(du -h "$repo/docs/screenshots/$(basename "$picture" .png).webp" | cut -f1)"
  done
}

[ $# -gt 0 ] || { set -- "$here"/scenes/*.sh; set -- "${@##*/}"; set -- "${@%.sh}"; }
for scene in "$@"; do shoot "$scene"; done
