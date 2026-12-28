#!/usr/bin/env bash
# The video wallpaper for real: posture, mpvpaper, a systemd user manager and
# a headless sway, all of its own, and what is on the screen at each step.
# Nothing of it reaches the desktop it runs on. About a minute.
#
#   dev/video-wallpaper.sh [--bin PATH] [--keep DIR]    # --keep: the shots
#
# The still is red and its video blue, so one pixel says which is showing.
# MPVPAPER_BIN, SWAY_BIN, GRIM_BIN and SOCAT_BIN name the programs; all but
# sway come from nixpkgs without them.
set -uo pipefail

# The manager needs a cgroup it may divide, for the freezer.
if [ -z "${PSTR_SCOPE:-}" ]; then
  export PSTR_SCOPE=1 XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
  exec systemd-run --user --scope --quiet --property=Delegate=yes -- "$0" "$@"
fi
if [ -z "${PSTR_SESSION:-}" ]; then
  built() { echo "$(nix build "nixpkgs#$1" --no-link --print-out-paths)/bin/$1"; }
  export MPVPAPER_BIN="${MPVPAPER_BIN:-$(built mpvpaper)}" GRIM_BIN="${GRIM_BIN:-$(built grim)}"
  export SOCAT_BIN="${SOCAT_BIN:-$(built socat)}"
fi
. "$(dirname "$0")/private-session.sh"

BIN="${POSTURE_BIN:-target/debug/posture}" KEEP=""
while [ $# -gt 0 ]; do
  case "$1" in
    --bin) BIN="$2"; shift 2;; --keep) KEEP="$2"; shift 2;;
    *) echo "unknown arg: $1" >&2; exit 2;;
  esac
done
BIN="$(realpath "$BIN")"
W="$PSTR_SESSION/work"; mkdir -p "$W/player" "$W/shots"
UNIT=posture-wallpaper-video.service
SOCK="$XDG_RUNTIME_DIR/posture/wallpaper-video.sock"
unset POSTURE_DRY_SESSION I3SOCK
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$W/no-system-bus" POSTURE_HOST=video-wallpaper
export SWAYSOCK="$XDG_RUNTIME_DIR/sway.sock" RUST_LOG=info

failed=0
ok() { if [ "$1" = "$2" ]; then echo "ok    $3"; else echo "FAIL  $3: $1, not $2"; failed=1; fi; }
unit() { systemctl --user show "$UNIT" -P "$1"; }
# Poll until `$2...` prints $1, at most 12 s; print what it last said.
until_is() {
  local want="$1" got=""; shift
  for _ in $(seq 60); do got="$("$@")"; [ "$got" = "$want" ] && break; sleep 0.2; done
  echo "$got"
}
# The colour near the top of the screen, away from the bar.
colour() {
  "$GRIM_BIN" -g "200,100 8x8" -t ppm "$W/shots/now.ppm" 2>/dev/null
  tail -c 3 "$W/shots/now.ppm" | od -An -tu1 | awk '
    { r = $1; g = $2; b = $3 }
    r < 12 && g < 12 && b < 12 { print "black"; exit }
    r > 150 && b < 90 { print "red"; exit }
    b > 150 && r < 90 { print "blue"; exit }
    g > 100 && r < 90 && b < 90 { print "green"; exit }
    { print r "," g "," b }'
}
keep() { [ -z "$KEEP" ] || { mkdir -p "$KEEP"; "$GRIM_BIN" "$KEEP/$1.png"; }; }
mpv() { printf '{"command":["get_property","%s"]}\n' "$1" | timeout 2 "$SOCAT_BIN" - "UNIX-CONNECT:$SOCK" 2>/dev/null | sed -n 's/.*"data":\([^,}]*\).*/\1/p' | head -1; }
panel() { env "$@" "$BIN" >>"$W/panel.log" 2>&1 & PANEL=$!; }
unpanel() { kill "$PANEL"; wait "$PANEL" 2>/dev/null; }

manager="$(dirname "$(readlink -f "$(command -v systemctl)")")/../lib/systemd/systemd"
# It knows no unit but these: with the usual folders it would start the
# person's own services and timers a second time. The bus is one of them,
# since a freeze is asked for over the bus and the manager joins only that.
mkdir "$W/units" "$W/none"
printf '[Unit]\nDescription=Nothing\n' | tee "$W/units/basic.target" > "$W/units/shutdown.target"
printf '[Socket]\nListenStream=%%t/bus\n' > "$W/units/dbus.socket"
printf '[Unit]\nRequires=dbus.socket\n[Service]\nType=notify\nExecStart=%s --config-file=%s --address=systemd: --nofork --nopidfile\n' \
  "$(command -v dbus-daemon)" "$PSTR_SESSION/bus.conf" > "$W/units/dbus.service"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
SYSTEMD_UNIT_PATH="$W/units" SYSTEMD_GENERATOR_PATH="$W/none" SYSTEMD_ENVIRONMENT_GENERATOR_PATH="$W/none" \
  "$manager" --user --unit=basic.target >"$W/systemd.log" 2>&1 &
MANAGER=$!
printf 'output * resolution 1280x800\noutput * bg #00a000 solid_color\n' > "$W/sway.conf"
WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 "${SWAY_BIN:-sway}" -d --config "$W/sway.conf" >"$W/sway.log" 2>&1 &
finish() {
  systemctl --user thaw "$UNIT" 2>/dev/null; systemctl --user stop "$UNIT" 2>/dev/null
  swaymsg exit >/dev/null 2>&1; kill -s RTMIN+24 "$MANAGER"; wait
  chmod -R u+rwX "$XDG_RUNTIME_DIR/systemd" 2>/dev/null
}
trap finish EXIT
for _ in $(seq 100); do
  WAYLAND_DISPLAY="$(grep -oE "wayland display '[^']+'" "$W/sway.log" | head -1 | cut -d"'" -f2)"
  [ -n "$WAYLAND_DISPLAY" ] && [ -S "$XDG_RUNTIME_DIR/systemd/private" ] && swaymsg -t get_version >/dev/null 2>&1 && break
  sleep 0.1
done
export WAYLAND_DISPLAY
systemctl --user start dbus.service

# A name with a space in it: the unit has to take it as it is.
name="$W/a beach"
ffmpeg -v error -f lavfi -i "color=red:s=640x400" -frames:v 1 "$name.png"
ffmpeg -v error -f lavfi -i "color=blue:s=640x400:r=30:d=4" -pix_fmt yuv420p "$name.mp4"
ffmpeg -v error -f lavfi -i "color=0x00a000:s=640x400" -frames:v 1 "$W/plain.png"
ln -s "$MPVPAPER_BIN" "$W/player/mpvpaper"
BARE="$PATH"
"$BIN" settings reset >/dev/null 2>&1

echo "Without mpvpaper"
"$BIN" settings set wallpaper.path "$name.png" 2>/dev/null
ok "$(until_is red colour)" red "the still shows"
ok "$(unit ActiveState)" inactive "nothing plays"
panel POSTURE_WALLPAPER_SCRIPT="black:6,play:99"
ok "$(until_is black colour)" black "a still goes black on battery"
ok "$(until_is red colour)" red "and comes back on mains"
unpanel

echo "With mpvpaper"
export PATH="$W/player:$BARE"
panel
ok "$(until_is blue colour)" blue "the shell plays the video at its start"
keep playing
pid="$(unit MainPID)"
ok "$(until_is 1.000000 mpv speed)" 1.000000 "it plays at its own speed"
unpanel
ok "$(colour)" blue "it plays on without the shell"
panel
sleep 3
ok "$(unit MainPID)" "$pid" "a restarted shell leaves it alone"
"$BIN" settings set look.video_speed 2
ok "$(until_is 2.000000 mpv speed)" 2.000000 "a new speed reaches it"
ok "$(unit MainPID)" "$pid" "without a restart"
kill -SEGV "$pid"
ok "$(until_is blue colour)" blue "it comes back after a crash"
ok "$(until_is 2.000000 mpv speed)" 2.000000 "at the speed set"
unpanel

panel POSTURE_WALLPAPER_SCRIPT="black:9,play:99"
ok "$(until_is black colour)" black "it goes black on battery"
ok "$(until_is frozen unit FreezerState)" frozen "and is frozen"
keep black
ok "$(until_is blue colour)" blue "it comes back on mains"
unpanel

panel POSTURE_WALLPAPER_SCRIPT="pause:99"
ok "$(until_is frozen unit FreezerState)" frozen "it is held on battery"
"$BIN" settings set wallpaper.path "$W/plain.png"
ok "$(until_is green colour)" green "another picture shows while it is held"
ok "$(until_is inactive unit ActiveState)" inactive "and the player is gone"
unpanel

others="$(systemctl --user list-units --all --plain --no-legend '*.service' '*.timer' '*.socket' | grep -cvE "^($UNIT|dbus\.)")"
ok "$others" 0 "no other unit was started"

if [ "$failed" = 1 ]; then
  systemctl --user list-units --all --plain --no-legend "*.service" "*.timer" "*.socket"
  echo "--- panel"; grep -i wallpaper "$W/panel.log" | tail -40
  echo "--- systemd"; tail -20 "$W/systemd.log"
fi
exit "$failed"
