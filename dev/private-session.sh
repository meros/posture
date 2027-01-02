# shellcheck shell=bash
# Sourced, not run, as the first thing a harness that boots a nested sway
# does, with the harness's own arguments still in "$@":
#
#   . "$(dirname "$0")/private-session.sh"
#
# It runs the harness again inside a session of its own, removes that
# session when the harness ends, and exits with the harness's status. In
# the second run it only returns. What is the harness's own then:
#
# - XDG_RUNTIME_DIR. The session's has the live panel's pid file, and the
#   sockets of its keyring, portals and pam-race. A private bus alone keeps
#   none of them apart: they are found by path, not by bus.
# - The session bus (so GApplication does not hand off to the live panel),
#   and it starts no services. A keyring started on it once replaced the
#   session's (the user's service file for it runs `--replace`), a dozen
#   times in one soak, and a document portal mounted over the live one.
#   What the panel asks for that is not here, it does without.
# - The panel's cache and state, as copies: it reads what the user has, and
#   its writes stay here. The wallpaper's colours are in that cache, and
#   every posture process reads them. An XDG_CACHE_HOME or XDG_STATE_HOME
#   that is not the default is the caller's own, and is kept.
# - The panel's settings, as a copy: a render shows the user's, and a key it
#   sends (PSTR_KEYS) can change one, which the running panel would follow.
#   The lists of default apps and the apps that open at login are copies too:
#   Settings writes them. The rest of ~/.config is linked. An XDG_CONFIG_HOME that is not the
#   default is the caller's own, and is kept.
# - Every other service of the computer (bubblewrap). /run is empty, so there is
#   no system bus and no face login, polkit, logind, NetworkManager or sound
#   server: posture-polkit-agent once asked the real face login to register it.
#   The network is its own and empty, which leaves out the sockets that have a
#   name and no file. The sockets that listen elsewhere, as X does in /tmp,
#   refuse; one that appears there later is not covered. The variables that
#   name a service are gone. Back in /run:
#     /run/current-system   NixOS: programs on PATH, and the locales
#     /run/opengl-driver    NixOS: Mesa, also for software drawing
#     /run/systemd/system   an empty folder: without it a systemd user manager
#                           of the test's own does not start
#   Files, /sys and the GPU are the computer's. Without bubblewrap, or where it
#   may not make a namespace, nothing runs: exit 2. PSTR_BWRAP names the program.
#
# PSTR_LIVE=1 links the session's sound server and elephant into the
# runtime directory, for a picture that needs their rows. What the harness
# does to the sound then happens to the real one.
#
# Everything in it draws in software: the compositor, the panel and the
# windows. The kernel's GPU driver has locks that every program using the
# GPU shares, so a harness drawing on it in the background can stop the
# desktop's own frames for a tenth of a second and more. PSTR_GPU=1 draws on
# the GPU; a harness that measures frames or counts GPU buffers sets it.
#
# In the harness, $PSTR_SESSION is the directory all of this is in.

if [ -z "${PSTR_SESSION:-}" ]; then
  _ps_bwrap="${PSTR_BWRAP:-bwrap}"
  if ! command -v "$_ps_bwrap" >/dev/null; then
    echo "private session: needs bubblewrap (bwrap), which keeps the computer's own services out of reach; \`nix develop\` has it" >&2
    exit 2
  fi
  if ! "$_ps_bwrap" --dev-bind / / --unshare-net true; then
    echo "private session: bubblewrap may not make a namespace here, so nothing runs (on Ubuntu: sysctl kernel.apparmor_restrict_unprivileged_userns)" >&2
    exit 2
  fi
  # /run is empty in there.
  case "${TMPDIR:-}" in /run/* | /var/run/*) export TMPDIR=/tmp ;; esac
  # Short: a Unix socket's path must fit in 108 bytes, and the longest here
  # (sway's, the panel's) want about 45 of them.
  _ps_tmp="${TMPDIR:-/tmp}"
  [ "${#_ps_tmp}" -le 40 ] || _ps_tmp=/tmp
  PSTR_SESSION="$(mktemp -d "$_ps_tmp/pstr-XXXXXX")" || exit 2
  mkdir -m 700 "$PSTR_SESSION/run"
  mkdir "$PSTR_SESSION/cache" "$PSTR_SESSION/state"
  cat > "$PSTR_SESSION/bus.conf" <<XML
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$PSTR_SESSION/run</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
XML

  _ps_cache="$HOME/.cache" _ps_state="$HOME/.local/state" _ps_config="$HOME/.config"
  if [ "${XDG_CACHE_HOME:-$_ps_cache}" = "$_ps_cache" ]; then
    cp -r "$_ps_cache/posture" "$PSTR_SESSION/cache/" 2>/dev/null
    # The compiled shaders and the font index stay warm: a cold one is
    # seconds in the first frame, which the frame gate reads.
    for _ps_d in fontconfig gtk-4.0 mesa_shader_cache mesa_shader_cache_db radv_builtin_shaders; do
      [ -d "$_ps_cache/$_ps_d" ] && ln -s "$_ps_cache/$_ps_d" "$PSTR_SESSION/cache/"
    done
    export XDG_CACHE_HOME="$PSTR_SESSION/cache"
  fi
  if [ "${XDG_STATE_HOME:-$_ps_state}" = "$_ps_state" ]; then
    cp -r "$_ps_state/posture" "$PSTR_SESSION/state/" 2>/dev/null
    # Not the user's problem reports: private, and no part of a picture.
    rm -rf "$PSTR_SESSION/state/posture/reports"
    export XDG_STATE_HOME="$PSTR_SESSION/state"
  fi
  if [ "${XDG_CONFIG_HOME:-$_ps_config}" = "$_ps_config" ]; then
    mkdir "$PSTR_SESSION/user-config"
    for _ps_d in "$_ps_config"/* "$_ps_config"/.[!.]*; do
      [ -e "$_ps_d" ] || continue
      case "${_ps_d##*/}" in
        posture) ;;
        *mimeapps.list | *xdg-terminals.list | autostart)
          # A link into the Nix store stays one, since the page says so. It
          # cannot be written; any other link could be, so what it leads to
          # is copied.
          case "$(realpath "$_ps_d")" in
            /nix/store/*) ln -s "$(realpath "$_ps_d")" "$PSTR_SESSION/user-config/${_ps_d##*/}" ;;
            *) cp -rL "$_ps_d" "$PSTR_SESSION/user-config/" || exit 2 ;;
          esac ;;
        *) ln -s "$_ps_d" "$PSTR_SESSION/user-config/" ;;
      esac
    done
    if [ -e "$_ps_config/posture" ]; then
      cp -rL "$_ps_config/posture" "$PSTR_SESSION/user-config/" || exit 2
    fi
    export XDG_CONFIG_HOME="$PSTR_SESSION/user-config"
  fi
  _ps_box=(--dev-bind / / --unshare-net)
  # Nix's build sandbox has no /run.
  [ ! -d /run ] || _ps_box+=(--tmpfs /run)
  [ ! -d /run/systemd/system ] || _ps_box+=(--dir /run/systemd/system)
  for _ps_d in /run/current-system /run/opengl-driver; do
    [ ! -e "$_ps_d" ] || _ps_box+=(--symlink "$(realpath "$_ps_d")" "$_ps_d")
  done
  # What listens (flag 10000) outside /run. Not the other private sessions,
  # which come and go. Read whole and three times: line by line, the kernel's
  # list leaves out sockets when others open and close meanwhile. An open
  # connection has the path of its listener, so those go before the sort.
  while read -r _ _ _ _ _ _ _ _ps_d; do
    case "$_ps_d" in
      /run/* | /var/run/* | */pstr-*) ;;
      /*) [ ! -S "$_ps_d" ] || _ps_box+=(--dev-bind /dev/null "$_ps_d") ;;
    esac
  done < <(cat /proc/net/unix /proc/net/unix /proc/net/unix | grep ' 00010000 ' | sort -u -k 8)
  unset DBUS_SYSTEM_BUS_ADDRESS AT_SPI_BUS_ADDRESS DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET SWAYSOCK I3SOCK \
    PULSE_SERVER PULSE_RUNTIME_PATH PIPEWIRE_REMOTE PIPEWIRE_RUNTIME_DIR SSH_AUTH_SOCK GNOME_KEYRING_CONTROL NOTIFY_SOCKET

  if [ -n "${PSTR_LIVE:-}" ]; then
    _ps_live="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
    # libpulse refuses a `pulse` directory that is a link.
    mkdir -m 700 "$PSTR_SESSION/run/pulse"
    for _ps_d in pipewire-0 pulse/native elephant; do
      [ -e "$_ps_live/$_ps_d" ] || continue
      ln -s "$_ps_live/$_ps_d" "$PSTR_SESSION/run/$_ps_d"
      _ps_box+=(--bind "$_ps_live/$_ps_d" "$_ps_live/$_ps_d")
    done
  fi

  if [ "${PSTR_GPU:-0}" != 1 ]; then
    # Mesa: llvmpipe for every GL context (Poise's, GTK's, the windows').
    export LIBGL_ALWAYS_SOFTWARE=1
    # No Vulkan driver at all, so nothing finds the GPU that way: Poise then
    # draws with GLES.
    export VK_DRIVER_FILES=/nonexistent
    # wlroots opens the GPU itself unless told not to. GLES and not pixman,
    # which has no blur and no glass.
    export WLR_RENDERER_FORCE_SOFTWARE=1 WLR_RENDERER="${WLR_RENDERER:-gles2}"
    # GTK's own choice on a software GL is cairo, which draws some shadows
    # and gradients differently from what the desktop shows.
    export GSK_RENDERER="${GSK_RENDERER:-ngl}"
  fi

  export PSTR_SESSION XDG_RUNTIME_DIR="$PSTR_SESSION/run"
  # The panel tells a nested bus from the session's by the `bus` socket in
  # the runtime directory, which this one does not have. Say it: the apps'
  # dark mode is the session's.
  export POSTURE_APPS="${POSTURE_APPS:-off}"

  # A signal ends the harness, whose own trap cleans up; then this goes on.
  trap : INT TERM HUP
  "$_ps_bwrap" "${_ps_box[@]}" -- \
    dbus-run-session --config-file="$PSTR_SESSION/bus.conf" -- "$0" "$@"
  _ps_status=$?
  # Never across a mount, whatever got mounted in there.
  rm -rf --one-file-system "$PSTR_SESSION"
  exit "$_ps_status"
fi
