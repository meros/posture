#!/usr/bin/env bash
# Can a program in a private session (dev/private-session.sh) reach a service of this computer? It
# must not: a test once asked the real face login service to register it. Seconds.
#
# It listens on sockets of its own in the places where real ones are, sees that they answer out here,
# and tries them again from a private session. Of the real services it only looks for the sockets.
#
# Wants on PATH: python3, bwrap, dbus-run-session. Exit 0: none could be reached. 1: some, named. 2: no test.
set -uo pipefail

# connects SOCKET: a path, or @NAME for one without a file.
connects() {
  python3 -c '
import socket, sys
name = sys.argv[1]
with socket.socket(socket.AF_UNIX) as s:
    s.settimeout(5)
    s.connect("\0" + name[1:] if name.startswith("@") else name)' "$1" 2>/dev/null
}

if [ -z "${PSTR_TEST_SOCKETS:-}" ]; then
  work="$(mktemp -d /tmp/private-test-XXXXXX)" && near="$(mktemp -d "$HOME/.private-test-XXXXXX")" || exit 2
  listeners=()
  trap 'kill "${listeners[@]}" 2>/dev/null; wait; rm -rf "$work" "$near" "${in_run:-}"' EXIT
  sockets=("$work/s" "$near/s" "@private-test-$$")
  # The one place in /run where a user can listen. A computer without it has the system bus to look for.
  real="/run/user/$(id -u)"
  if in_run="$(mktemp -d "$real/private-test-XXXXXX" 2>/dev/null)"; then sockets+=("$in_run/s")
  elif [ -S /run/dbus/system_bus_socket ]; then sockets+=(/run/dbus/system_bus_socket)
  else echo "no socket in /run to try" >&2; exit 2; fi
  for socket in "${sockets[@]}"; do
    [ "$socket" != /run/dbus/system_bus_socket ] || continue
    python3 -c '
import socket, sys, time
name = sys.argv[1]
s = socket.socket(socket.AF_UNIX)
s.bind("\0" + name[1:] if name.startswith("@") else name)
s.listen(16)
time.sleep(120)' "$socket" &
    listeners+=($!)
  done
  for socket in "${sockets[@]}"; do
    for _ in $(seq 50); do connects "$socket" && continue 2; sleep 0.1; done
    echo "$socket does not answer out here either" >&2; exit 2
  done
  # As a session has them, and each leads to the real one whatever the runtime folder is.
  PSTR_TEST_SOCKETS="${sockets[*]}" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$work/s" \
    WAYLAND_DISPLAY="$work/s" DISPLAY=:0 PULSE_SERVER="unix:$work/s" PIPEWIRE_REMOTE="$work/s" \
    SSH_AUTH_SOCK="$work/s" GNOME_KEYRING_CONTROL="$work" I3SOCK="$work/s" SWAYSOCK="$work/s" "$0"
  status=$?

  # Without bubblewrap nothing may run. A PATH with all that the script needs before it, and no bwrap.
  mkdir "$work/bin"
  for tool in bash env dirname mktemp mkdir id cp rm cat ln realpath dbus-run-session; do
    ln -s "$(command -v "$tool")" "$work/bin/$tool"
  done
  said="$(PATH="$work/bin" PSTR_TEST_SOCKETS=none "$0" 2>&1)" && {
    echo "without bubblewrap it goes on"; status=1; }
  grep -q bubblewrap <<<"$said" || { echo "without bubblewrap it does not say so: $said"; status=1; }
  [ "$status" != 0 ] || echo "private session: no socket of this computer can be reached"
  exit "$status"
fi

. "$(dirname "$0")/private-session.sh"

status=0
[ "$PSTR_TEST_SOCKETS" != none ] || { echo "ran"; exit 0; }
for socket in $PSTR_TEST_SOCKETS; do
  ! connects "$socket" || { echo "REACHED $socket"; status=1; }
done
found="$(find /run/ /var/run/ -type s 2>/dev/null)"
[ -z "$found" ] || { echo "in /run: $(wc -l <<<"$found") sockets, such as $(head -n 1 <<<"$found")"; status=1; }
for name in DBUS_SYSTEM_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY PULSE_SERVER PIPEWIRE_REMOTE SSH_AUTH_SOCK \
  GNOME_KEYRING_CONTROL I3SOCK SWAYSOCK; do
  [ -z "${!name:-}" ] || { echo "$name is the session's: ${!name}"; status=1; }
done
exit "$status"
