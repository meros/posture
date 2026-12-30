# shellcheck shell=bash
# Runs in the sandbox of shoot.sh: sound with a speaker that is not there, the compositor with the
# page's config, and then the scene, which uses the words below.
scene="$1"
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1
# What the pictures add to the page's config: a screen, and where each scene's windows stand.
touch /tmp/windows
printf 'include /config\ninclude /tmp/windows\noutput HEADLESS-1 mode 2880x1800 scale 2\nxwayland disable\n' >/tmp/config
sway -c /tmp/config >/out/sway.log 2>&1 &
for _ in $(seq 100); do SWAYSOCK=$(ls /run/user/1000/sway-ipc.*.sock 2>/dev/null) && break; sleep .1; done
export SWAYSOCK WAYLAND_DISPLAY=wayland-1
pipewire >/dev/null 2>&1 & sleep .5
wireplumber >/dev/null 2>&1 & pipewire -c pipewire-pulse.conf >/dev/null 2>&1 & sleep .5
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=speakers node.description="Speakers" media.class=Audio/Sink object.linger=true audio.position=[FL FR] }' >/dev/null 2>&1

m() { swaymsg -- "$@" >/dev/null || echo "$scene: refused: $*"; }
windows() { swaymsg -r -t get_tree | jq '[.. | objects | select(.pid? and .app_id?)] | length'; }
open() { # COMMAND...: start it, and wait for its window
  local n; n=$(windows); m "exec $*"
  for _ in $(seq 300); do [ "$(windows)" -gt "$n" ] && { sleep .4; return; }; sleep .1; done; echo "$scene: no window of $*"
}
key() { wtype -s 300 "$@"; }
shot() { sleep "${2:-2}"; grim "/out/$1.png" && echo "$1"; }
stands() { echo "for_window [$1] floating enable, resize set $4 $5, move position $2 $3" >>/tmp/windows; }

editor() { mkdir -p ~/notes; cp "$1" ~/notes/; open "foot --title=$(basename "$1") --working-directory=/home/demo/notes hx $(basename "$1"):$2"; key j; }
reader() { open "foliate /assets/books/$1.epub"; }
# Amberol tells nobody that it plays a file it was started with, so pause it and play on.
player() {
  open "amberol /assets/music/$1.mp3"; sleep 3
  for _ in 1 2 3 4 5; do key -k space; sleep 1; [ "$(playerctl status 2>/dev/null)" = Playing ] && return; done
  echo "$scene: no music"
}

# desktop MODE WALLPAPER HELIX-THEME BADGE: Posture with its colours from the wallpaper, and apps
# to match. foot takes the colours that Posture writes for it, and so does the reader's page.
desktop() {
  local mode="$1" file=~/.local/state/posture/colours/foot.ini
  mkdir -p ~/Pictures ~/.config/{posture,foot,helix/themes,glib-2.0/settings,com.github.johnfactotum.Foliate/themes} "$(dirname "$file")"
  cp "/assets/wall/$2.jpg" ~/Pictures/; touch "$file"
  cat >~/.config/posture/settings.json <<END
{ "wallpaper": { "path": "/home/demo/Pictures/$2.jpg", "mode": "fill" },
  "look": { "mode": "$mode", "neutral": "slate", "tint": "full", "tint_colour": ${TINT_COLOUR:-0}, "colours_foot": true } }
END
  cat >~/.config/foot/foot.ini <<END
include=~/.local/state/posture/colours/foot.ini
font=JetBrains Mono:size=${MONO:-10}
line-height=${LINE:-15}
pad=16x14
[csd]
preferred=none
[cursor]
style=beam
${ALPHA:+[colors-$mode]
alpha=$ALPHA}
END
  cat >~/.config/helix/config.toml <<END
theme = "desk"
[editor]
true-color = true
color-modes = true
gutters = ["line-numbers", "spacer"]
[editor.statusline]
left = ["mode", "spacer", "file-name"]
center = []
right = ["position"]
[editor.lsp]
enable = false
END
  cat >~/.config/helix/themes/desk.toml <<END
inherits = "$3"
"ui.background" = {}
"ui.gutter" = {}
"ui.cursorline.primary" = {}
"ui.linenr" = { fg = "$5" }
"ui.linenr.selected" = { fg = "$5" }
"ui.statusline" = { fg = "$5" }
"ui.statusline.inactive" = { fg = "$5" }
"ui.statusline.normal" = { fg = "$6", bg = "$4", modifiers = ["bold"] }
END
  cat >~/.config/glib-2.0/settings/keyfile <<END
[org/gnome/desktop/interface]
font-name='Ubuntu Sans 11'
icon-theme='Papirus'
color-scheme='prefer-$mode'
[com/github/johnfactotum/Foliate]
color-scheme=$([ "$mode" = light ] && echo 1 || echo 4)
[com/github/johnfactotum/Foliate/viewer]
fold-sidebar=true
[com/github/johnfactotum/Foliate/viewer/view]
line-height=1.55
justify=false
hyphenate=false
theme='desk.json'
gap=0.07
max-column-count=uint32 1
animated=false
[com/github/johnfactotum/Foliate/viewer/font]
default-size=uint32 ${READER:-17}
serif='Literata'
END
  m reload; sleep .5
  /posture/posture >/out/posture.log 2>&1 &
  for _ in $(seq 100); do [ -s "$file" ] && break; sleep .1; done; sleep 2.5
  colour() { sed -n "/colors-$mode/,\$ s/^$1=\([0-9a-f]*\).*/#\1/p" "$file" | head -1; }
  local page; page="{\"bg\":\"$(colour background)\",\"fg\":\"$(colour foreground)\",\"link\":\"$(colour regular4)\"}"
  echo "{\"label\":\"Desk\",\"light\":$page,\"dark\":$page}" >~/.config/com.github.johnfactotum.Foliate/themes/desk.json
}

# shellcheck source=/dev/null
. "/show/scenes/$scene.sh"
swaymsg exit >/dev/null 2>&1
exit 0
