#!/usr/bin/env bash
# The video wallpaper for real: posture, posture-video, a systemd user manager
# and a headless sway, all of its own, and what is on the screen at each step.
# Nothing of it reaches the desktop it runs on. Some two minutes.
#
#   dev/video-wallpaper.sh [--bin PATH] [--keep DIR]    # --keep: the shots
#   PSTR_GPU=1 dev/video-wallpaper.sh                   # and what it costs
#
# On the graphics card it also holds the player to its targets. They are
# counts and sizes, not times, so a busy computer does not change them. The
# measured costs are in docs/internals/VIDEO_WALLPAPER.md.
#
# The still is red and its video blue, so one pixel says which is showing.
# SWAY_BIN, GRIM_BIN and SOCAT_BIN name the programs; the last two come from
# nixpkgs without them. FFMPEG_BIN makes the video.
set -uo pipefail

if [ -z "${PSTR_SESSION:-}" ]; then
  built() { echo "$(nix build "nixpkgs#$1" --no-link --print-out-paths)/bin/$1"; }
  export GRIM_BIN="${GRIM_BIN:-$(built grim)}"
  export SOCAT_BIN="${SOCAT_BIN:-$(built socat)}"
fi
. "$(dirname "$0")/private-session.sh"

# One run at a time: the user managers of two would share a control group, and
# the one that stops its player would end the other's.
exec 9>"/tmp/pstr-video-wallpaper-$UID.lock"
flock 9

BIN="${POSTURE_BIN:-target/debug/posture}" KEEP=""
while [ $# -gt 0 ]; do
  case "$1" in
    --bin) BIN="$2"; shift 2;; --keep) KEEP="$2"; shift 2;;
    *) echo "unknown arg: $1" >&2; exit 2;;
  esac
done
BIN="$(realpath "$BIN")"
W="$PSTR_SESSION/work"; mkdir -p "$W/bare" "$W/shots"
UNIT=posture-wallpaper-video.service
SOCK="$XDG_RUNTIME_DIR/posture/wallpaper-video.sock"
unset POSTURE_DRY_SESSION I3SOCK
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$W/no-system-bus" POSTURE_HOST=video-wallpaper
export SWAYSOCK="$XDG_RUNTIME_DIR/sway.sock" RUST_LOG=info

failed=0
ok() { if [ "$1" = "$2" ]; then echo "ok    $3"; else echo "FAIL  $3: $1, not $2"; failed=1; fi; }
atmost() { if [ "$1" -le "$2" ]; then echo "ok    $1 $3 (at most $2)"; else echo "FAIL  $1 $3: more than $2"; failed=1; fi; }
unit() { systemctl --user show "$UNIT" -P "$1"; }
# Poll until `$2...` prints $1, at most 12 s; print what it last said.
until_is() {
  local want="$1" got=""; shift
  for _ in $(seq 60); do got="$("$@")"; [ "$got" = "$want" ] && break; sleep 0.2; done
  echo "$got"
}
# The colour near the top of the screen, away from the bar; with ON, in the
# last corner of that screen.
colour() {
  if [ -n "${ON:-}" ]; then "$GRIM_BIN" -o "$ON" -t ppm "$W/shots/now.ppm"
  else "$GRIM_BIN" -g "200,100 8x8" -t ppm "$W/shots/now.ppm"; fi 2>/dev/null
  tail -c 3 "$W/shots/now.ppm" | od -An -tu1 | awk '
    { r = $1; g = $2; b = $3 }
    r < 12 && g < 12 && b < 12 { print "black"; exit }
    r > 150 && b < 90 { print "red"; exit }
    b > 150 && r < 90 { print "blue"; exit }
    g > 100 && r < 90 && b < 90 { print "green"; exit }
    { print r "," g "," b }'
}
keep() { [ -z "$KEEP" ] || { mkdir -p "$KEEP"; "$GRIM_BIN" "$KEEP/$1.png"; }; }
# One thing that the player says of itself.
says() { printf status | timeout 2 "$SOCAT_BIN" -t 2 - "UNIX-CONNECT:$SOCK" 2>/dev/null | sed -n "s/.*\"$1\":\"\{0,1\}\([^,}\"]*\).*/\1/p"; }
# How often the player has gone to sleep, all threads together.
sleeps() { cat /proc/"$(unit MainPID)"/task/*/status | awk '/^voluntary/ { n += $2 } END { print n + 0 }'; }
# Never 0, which stands for this script and all that it started.
crash() { [ "${1:-0}" -gt 1 ] && kill -SEGV "$1"; }
panel() { env "$@" "$BIN" >>"$W/panel.log" 2>&1 & PANEL=$!; }
unpanel() { kill "$PANEL"; wait "$PANEL" 2>/dev/null; }
# A command for the background that names a picture, since line $1 of the
# compositor's log: a picture shown for one frame is one too many.
pictures() { tail -n "+$(($1 + 1))" "$W/sway.log" | grep -c 'output \* bg "'; }
lines() { wc -l < "$W/sway.log"; }

manager="$(dirname "$(readlink -f "$(command -v systemctl)")")/../lib/systemd/systemd"
# It knows no unit but these: with the usual folders it would start the
# person's own services and timers a second time. The bus is one of them,
# since a unit is made over the bus and the manager joins only that.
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
  systemctl --user stop "$UNIT" 2>/dev/null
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
"${FFMPEG_BIN:-ffmpeg}" -v error -f lavfi -i "color=red:s=640x400" -frames:v 1 "$name.png"
"${FFMPEG_BIN:-ffmpeg}" -v error -f lavfi -i "color=blue:s=640x400:r=30:d=4" -pix_fmt yuv420p "$name.mp4"
"${FFMPEG_BIN:-ffmpeg}" -v error -f lavfi -i "color=0x00a000:s=640x400" -frames:v 1 "$W/plain.png"
"$BIN" settings reset >/dev/null 2>&1

echo "Without the player"
# As a Posture that was built without it.
PLAYED="$BIN" BIN="$W/bare/posture"
ln "$PLAYED" "$BIN" 2>/dev/null || cp "$PLAYED" "$BIN"
"$BIN" settings set wallpaper.path "$name.png" 2>/dev/null
ok "$(until_is red colour)" red "the still shows"
ok "$(unit ActiveState)" inactive "nothing plays"
panel POSTURE_WALLPAPER_SCRIPT="black:6,play:99"
ok "$(until_is black colour)" black "a still goes black on battery"
ok "$(until_is red colour)" red "and comes back on mains"
unpanel

echo "With the player"
BIN="$PLAYED"
panel
ok "$(until_is blue colour)" blue "the shell plays the video at its start"
keep playing
pid="$(unit MainPID)"
ok "$(until_is 1.0 says speed)" 1.0 "it plays at its own speed"
if [ "${PSTR_GPU:-0}" = 1 ]; then
  ok "$(says hardware)" true "the graphics card decodes it"
  slept="$(sleeps)" shown="$(says shown)"; sleep 5
  shown="$(($(says shown) - shown))" slept="$(($(sleeps) - slept))"
  atmost "$((slept * 100 / (shown + 1)))" 150 "wake-ups for 100 pictures"
  [ "$shown" -ge 140 ]; ok $? 0 "all pictures are shown ($shown in 5 s)"
  atmost "$(awk '/^Pss:/ { print int($2 / 1024) }' "/proc/$pid/smaps_rollup")" 80 "MB of memory"
fi
unpanel
ok "$(colour)" blue "it plays on without the shell"
panel
sleep 3
ok "$(unit MainPID)" "$pid" "a restarted shell leaves it alone"
"$BIN" settings set look.video_speed 2
ok "$(until_is 2.0 says speed)" 2.0 "a new speed reaches it"
ok "$(unit MainPID)" "$pid" "without a restart"
crash "$pid"
ok "$(until_is blue colour)" blue "it comes back after a crash"
ok "$(until_is 2.0 says speed)" 2.0 "at the speed set"
unpanel

panel POSTURE_WALLPAPER_SCRIPT="black:9,play:99"
ok "$(until_is black colour)" black "it goes black on battery"
ok "$(until_is hide says state)" hide "and off the screen"
keep black
ok "$(until_is blue colour)" blue "it comes back on mains"
[ "$(pictures 0)" -gt 0 ]; ok $? 0 "a picture sent is seen in the compositor's log"
unpanel

echo "Restarted while black"
panel POSTURE_WALLPAPER_SCRIPT="black:99"
sleep 1
kill -KILL "$PANEL"; wait "$PANEL" 2>/dev/null
panel POSTURE_WALLPAPER_SCRIPT="black:99"
ok "$(until_is black colour)" black "stopped in the middle of the fade, it goes black"
ok "$(until_is hide says state)" hide "and the video goes"
unpanel
from="$(lines)"
panel POSTURE_WALLPAPER_SCRIPT="black:99"
sleep 5
ok "$(colour)" black "a restarted shell leaves it black"
keep black-restarted
ok "$(pictures "$from")" 0 "pictures sent meanwhile"
"$BIN" settings apply
"$BIN" settings set wallpaper.path "$W/plain.png"
"$BIN" settings set wallpaper.path "$name.png"
sleep 2
ok "$(colour)" black "and so do the settings from a terminal"
ok "$(until_is hide says state)" hide "with the video off the screen"
ok "$(pictures "$from")" 0 "pictures sent meanwhile"
swaymsg create_output >/dev/null
sleep 2
ok "$(ON=HEADLESS-2 colour)" black "a new screen is black"
swaymsg output HEADLESS-2 unplug >/dev/null
swaymsg reload >/dev/null
sleep 3
ok "$(colour)" black "it is black again after a reload of the config"
unpanel
# What a new login while black finds: the runtime directory may still have
# the files of the one before, the compositor shows its config's own picture,
# and no video plays.
systemctl --user stop "$UNIT"
swaymsg reload >/dev/null
sleep 1
ok "$(colour)" green "a new login starts with the config's own"
from="$(lines)"
panel POSTURE_WALLPAPER_SCRIPT="black:99"
ok "$(until_is black colour)" black "and goes black"
sleep 4
ok "$(colour) $(says state) $(says shown)" "black hide 0" "with no picture of the video before it"
ok "$(pictures "$from")" 0 "pictures sent meanwhile"
unpanel
panel
ok "$(until_is blue colour)" blue "restarted on mains, the video comes back"
ok "$(until_is play says state)" play "and plays"
swaymsg reload >/dev/null
sleep 3
ok "$(colour)" blue "a reload leaves the video there"
unpanel

panel POSTURE_WALLPAPER_SCRIPT="pause:99"
ok "$(until_is pause says state)" pause "it is held on battery"
ok "$(until_is false says decoding)" false "its decoder goes"
ok "$(colour)" blue "and its picture stays"
shown="$(says shown)"
unpanel
panel POSTURE_WALLPAPER_SCRIPT="pause:99"
sleep 4
ok "$(says state) $(says shown)" "pause $shown" "a restarted shell does not move it"
before="$(sleeps)"; sleep 5
ok "$(($(sleeps) - before))" 0 "it does not wake once in five seconds"
crash "$(unit MainPID)"
sleep 3
ok "$(until_is pause says state)" pause "a crash does not start it again"
ok "$(until_is blue colour)" blue "with its picture there"
"$BIN" settings set wallpaper.path "$W/plain.png"
ok "$(until_is green colour)" green "another picture shows while it is held"
ok "$(until_is inactive unit ActiveState)" inactive "and the player is gone"
unpanel

echo "A video by itself"
"${FFMPEG_BIN:-ffmpeg}" -v error -f lavfi -i "color=blue:s=640x400:r=30:d=2" -pix_fmt yuv420p "$W/a \"wave\".mp4"
panel
"$BIN" settings set wallpaper.path "$W/a \"wave\".mp4"
ok $? 0 "it can be chosen"
ok "$(until_is blue colour)" blue "it plays"
still="$("$BIN" settings get wallpaper.path)"
"${FFMPEG_BIN:-ffmpeg}" -v error -i "$still" -frames:v 1 -vf scale=1:1 -f rawvideo -pix_fmt rgb24 - | od -An -tu1 | grep -qE '^ +[0-9] +[0-9] +25[0-9]'
ok $? 0 "its still is its first picture"
# In HD, whose colours are coded another way than those of a small video: sway
# takes every video for a small one, so the player has to see to it.
exact() { "$GRIM_BIN" -g "200,100 1x1" -t ppm - 2>/dev/null | tail -c 3 | od -An -tu1; }
near() { echo "$1 $2" | awk '{ for (i = 1; i <= 3; i++) { d = $i - $(i + 3); if (d > 8 || d < -8) { print "off by " d; exit } } print "right" }'; }
"${FFMPEG_BIN:-ffmpeg}" -v error -f lavfi -i "color=0xc03030:s=1280x720:r=30:d=2" -vf scale=out_color_matrix=bt709:out_range=tv \
  -pix_fmt yuv420p -colorspace bt709 -color_range tv "$W/hd.mp4"
"$BIN" settings set wallpaper.path "$W/hd.mp4"
until_is red_enough eval 'set -- $(exact); [ "${1:-0}" -gt 150 ] && echo red_enough' >/dev/null
sleep 1
ok "$(near "$(exact)" "192 48 48")" right "the colours of an HD video are right"
echo no video > "$W/notes.mp4"
still="$("$BIN" settings get wallpaper.path)"
"$BIN" settings set wallpaper.path "$W/notes.mp4" 2>/dev/null
ok $? 2 "a file with no video is refused"
ok "$("$BIN" settings get wallpaper.path)" "$still" "and the choice stays"
unpanel

others="$(systemctl --user list-units --all --plain --no-legend '*.service' '*.timer' '*.socket' | grep -cvE "^($UNIT|dbus\.)")"
ok "$others" 0 "no other unit was started"

if [ "$failed" = 1 ]; then
  systemctl --user list-units --all --plain --no-legend "*.service" "*.timer" "*.socket"
  echo "--- panel"; grep -i wallpaper "$W/panel.log" | tail -40
  echo "--- systemd"; tail -${PSTR_LOG_LINES:-20} "$W/systemd.log"
fi
exit "$failed"
