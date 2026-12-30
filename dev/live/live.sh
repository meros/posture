#!/usr/bin/env bash
# Developer tool: puts a tested commit of main on the developer's own computer. Users do not need it (docs/INSTALL.md).
#
# Moves the running session to that commit, without a system switch. Apps stay open.
# dev/live/README.md says what it needs, what it changes and how to stop it.
#
#   dev/live/live.sh COMMIT               install it now, or at the unlock
#   dev/live/live.sh --unmeasured COMMIT  the same without the measurements of this computer
#   dev/live/live.sh --back               the version before; the system's own when there is none
#   dev/live/live.sh --auto               for a timer: the newest tested commit, once it can be
#   dev/live/live.sh --status             which version runs, and whether it was measured
#
# It installs only what passed the workflows Checks and Main on GitHub, for exactly this commit. When
# something changed that draws, dev/gate.sh --bin here must pass too. On battery, or when the computer is too
# busy, the timer installs first and measures later.
#
# Posture is the lock screen. So nothing is restarted unless every sign says that the screen is open
# and that nobody types a password; a sign that cannot be read counts as a locked screen.
#
# Exit 0: done. 1: this commit failed. 2: not now, a later try may work.
set -euo pipefail

# A Run card of Fyr has neither these nor the user's programs.
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export DBUS_SESSION_BUS_ADDRESS="${DBUS_SESSION_BUS_ADDRESS:-unix:path=$XDG_RUNTIME_DIR/bus}"
PATH="$PATH:$HOME/.nix-profile/bin:/etc/profiles/per-user/$(id -un)/bin:/run/current-system/sw/bin"

PROFILE="$HOME/.local/state/nix/profiles/posture"
# One file for each commit: `ready STORE measured|same|busy|unmeasured`, `live`, `1 attempt` or `failed: why`.
# Beside it, `COMMIT.build` links to the package and keeps it from garbage collection.
# `measured` has the last commit that was measured, or that draws the same as that one.
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/posture/live"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}/posture"
OFF="$CONFIG/no-live"
UNITS=(posture-idle.service posture.service posture-polkit-agent.service)

# Settings, in seconds and numbers. The file is shell; the environment wins over it.
given="$(export -p | grep ' POSTURE_LIVE_' || true)"
# shellcheck source=/dev/null
[[ ! -e "$CONFIG/dev-live.conf" ]] || source "$CONFIG/dev-live.conf"
eval "$given"
WAIT="${POSTURE_LIVE_WAIT:-3000}"
JOBS="${POSTURE_LIVE_JOBS:-2}"
CORES="${POSTURE_LIVE_CORES:-4}"
KEEP="${POSTURE_LIVE_KEEP:-5}"
TURN="${POSTURE_LIVE_TURN:-180}"
UNIT="${POSTURE_LIVE_UNIT:-posture-live.service}"
# For the test.
POLL="${POSTURE_LIVE_POLL:-2}"
WATCH="${POSTURE_LIVE_WATCH:-8}"
START="${POSTURE_LIVE_START:-30}"
PRESSURE="${POSTURE_LIVE_PRESSURE:-/proc/pressure/cpu}"

say() { echo "live: $*"; }
refuse() { echo "live: $*" >&2; exit 2; }
tell() { notify-send --app-name Posture --icon posture --urgency "$1" "$2" "$3" || true; }

# The comment at the top of this file.
help() { sed -n '2,/^[^#]/s/^# \{0,1\}//p' "${BASH_SOURCE[0]}"; }

main() {
    local mode=install here
    case "${1:-}" in
        -h | --help) help; return ;;
        --auto | --back | --status) mode="${1#--}"; shift; [[ $# == 0 ]] || mode=usage ;;
        --unmeasured) mode=unmeasured; shift; [[ $# == 1 ]] || mode=usage ;;
        -* | "") mode=usage ;;
        *) [[ $# == 1 ]] || mode=usage ;;
    esac
    [[ $mode != usage ]] || refuse "usage: dev/live/live.sh [--unmeasured] COMMIT | --back | --auto | --status"

    here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    CHECKOUT="$(dirname "$(git -C "$here" rev-parse --path-format=absolute --git-common-dir)")"
    mkdir -p "$STATE" "$(dirname "$PROFILE")"
    in_use >/dev/null || refuse "this system's Posture does not follow a profile (dev/live/README.md)"
    [[ -e "$STATE/measured" ]] || in_use | cut -d' ' -f2 >"$STATE/measured"
    [[ $mode != status ]] || { status; return; }
    exec 9>"$STATE/lock"
    if ! flock -n 9; then
        [[ $mode != auto ]] || refuse "another one is at work"
        # The timer's may wait for hours. In the middle of an install it finishes that first.
        systemctl --user stop "$UNIT"
        flock -w 60 9 || refuse "another one is at work"
    fi

    case $mode in
        auto) while look; do :; done ;;
        back) back ;;
        *) by_hand "$1" "$mode" ;;
    esac
}

# `STORE COMMIT` of the version that the commands and the services start. The system decides between
# its own and the profile's, in one place, so nothing here repeats the rule.
in_use() { posture-in-use; }

record() { cat "$STATE/$1" 2>/dev/null || true; }
# Commit $1 can be installed at once.
ready() {
    local store
    store="$(readlink -f "$STATE/$1.build")" && [[ -e "$store" && "$(record "$1")" == "ready $store "* ]]
}
short() { echo "${1:0:12}"; }
generation() {
    local link
    link="$(readlink "$PROFILE" 2>/dev/null)" || return 0
    link="${link%-link}"
    echo "${link##*-}"
}

by_hand() {
    local sha code=0
    git -C "$CHECKOUT" fetch --quiet origin main || refuse "GitHub does not answer"
    sha="$(git -C "$CHECKOUT" rev-parse --verify --quiet "$1^{commit}")" || refuse "no commit $1"
    git -C "$CHECKOUT" merge-base --is-ancestor "$sha" origin/main || refuse "$(short "$sha") is not on main at GitHub"
    [[ "$(github "$sha^" "$sha" | cut -d' ' -f2)" == passed ]] || refuse "GitHub has not passed $(short "$sha")"
    prepare "$sha" "$2" || exit $?
    # A Run card ends after an hour, so this gives up before that.
    wait_until_free "$WAIT" || refuse "still not possible, and nothing has changed: run this again"
    install "$sha" || code=$?
    exit "$code"
}

# One look of the timer. True: look again now. It ends when there is nothing to wait for, and the
# timer starts the next one.
look() {
    trap - TERM
    [[ ! -e "$OFF" ]] || { say "off: $OFF"; return 1; }
    # The first install is by hand.
    [[ -e "$PROFILE" ]] || { say "nothing was installed by hand yet"; return 1; }
    local running sha state newest="" target="" waiting=""
    read -r _ running <<<"$(in_use)"
    crash_loop "$running"
    read -r _ running <<<"$(in_use)"

    git -C "$CHECKOUT" fetch --quiet origin main || { say "GitHub does not answer"; return 1; }
    git -C "$CHECKOUT" merge-base --is-ancestor "$running" origin/main 2>/dev/null \
        || { say "$(short "$running") is not on main: leaving it"; return 1; }
    [[ "$(git -C "$CHECKOUT" rev-parse origin/main)" != "$running" ]] || { say "up to date"; late; return 1; }

    local states
    states="$(github "$running" origin/main)" || { say "GitHub does not answer"; return 1; }
    while read -r sha state; do
        case "$(record "$sha")" in
            # Somebody went back from it: nothing before it comes in by itself either.
            live) break ;;
            failed*) continue ;;
        esac
        case "$state" in
            passed)
                target="${target:-$sha}"
                # Maybe an older one: it stays installable while the target is prepared.
                ! ready "$sha" || { waiting="$sha"; break; } ;;
            pending) [[ -n "$target$newest" ]] || newest="$sha" ;;
        esac
    done <<<"$states"

    # What GitHub still tests is prepared meanwhile, so that a pass is all it waits for.
    sha="${target:-$newest}"
    [[ -n "$sha" ]] || { say "no newer commit has passed"; late; return 1; }
    local code=0
    prepare_beside "$sha" "$waiting" || code=$?
    case $code in
        0) ;;
        1) attempt_failed "$sha" "it could not be built, or it draws too slowly here"; return 0 ;;
        *) return 1 ;;
    esac
    [[ -n "$target" ]] || { sleep "$(jq -n "$POLL * 15")"; return 0; }
    # Then look again: a night behind the lock screen can bring a newer one.
    wait_until_free 600 || return 0
    update "$sha" || true
}

# Prepares commit $1, for many minutes, and installs $2 meanwhile when the screen opens: an unlock can be
# short, and must not find nothing to install. $2 can be empty, or $1 itself.
prepare_beside() {
    local child code=0 waiting="$2"
    [[ "$waiting" != "$1" ]] || waiting=""
    [[ -z "$waiting" ]] || say "$(short "$waiting") is ready, and is installed when the screen is open"
    { prepare "$1" auto || exit $?; } &
    child=$!
    while kill -0 "$child" 2>/dev/null; do
        if [[ -n "$waiting" ]] && free; then
            update "$waiting" || true
            waiting=installed
            break
        fi
        sleep "$POLL"
    done
    wait "$child" || code=$?
    # The restart may have disturbed the measurements: the next look takes them again.
    [[ $code != 1 || "$waiting" != installed ]] || code=2
    return "$code"
}

update() {
    [[ ! -e "$OFF" ]] || return 1
    install "$1" || return 1
    tell low "Posture was updated" "$(git -C "$CHECKOUT" log -1 --format=%s "$1")"
}

# The newest first: `COMMIT passed|pending|failed|none` for the commits after $1 up to $2. On main
# GitHub skips a commit when a newer one follows quickly (none).
github() {
    local runs state sha
    runs="$(cd "$CHECKOUT" && gh run list --branch main --limit 100 \
        --json headSha,workflowName,event,status,conclusion,createdAt)" || return 1
    state="$(jq -r '[.[] | select(.event != "pull_request")] | group_by(.headSha)[] | .[0].headSha as $sha
        | [("Checks", "Main") as $name | map(select(.workflowName == $name)) | sort_by(.createdAt) | last
            | if . == null then "none" elif .status != "completed" then "pending"
              elif .conclusion == "success" then "passed" elif .conclusion == "cancelled" then "none"
              else "failed" end]
        | "\($sha) \(if any(. == "failed") then "failed" elif any(. == "none") then "none"
            elif any(. == "pending") then "pending" else "passed" end)"' <<<"$runs")" || return 1
    while read -r sha; do
        echo "$sha $({ grep "^$sha " <<<"$state" || echo "$sha none"; } | cut -d' ' -f2)"
    done < <(git -C "$CHECKOUT" rev-list --first-parent "$1..$2")
}

# The slow work, which changes nothing: build the package, and measure it when it draws differently from
# the version in use. On battery, or when the computer is too busy, the timer leaves that for later (late).
# 1: this commit failed. 2: not now.
prepare() {
    local sha="$1" how="$2" store running code=0 kind=same must="" was link
    read -r _ running <<<"$(in_use)"
    if draws "$running" "$sha"; then
        kind=unmeasured
        [[ "$how" == unmeasured ]] || { [[ "$how" == auto ]] && ! systemd-ac-power; } || must=1
    fi
    was="$(record "$sha")"
    if ready "$sha"; then
        case "$was" in
            *" measured") return 0 ;;
            # Tried once. Trying again and again would only add to the load.
            *" busy") [[ -n "$must" && "$how" != auto ]] || return 0 ;;
            *) [[ -n "$must" ]] || return 0 ;;
        esac
    fi
    say "preparing $(short "$sha")"
    # Below the desktop: it may run while somebody works. The link keeps it from garbage collection.
    nix build --max-jobs "$JOBS" --cores "$CORES" --out-link "$STATE/$sha.build" --impure --expr "$(package "$sha")" || return 1
    store="$(readlink -f "$STATE/$sha.build")"
    # It loads here, and a password could open its lock.
    "$store/bin/posture" lock --check || return 1

    if [[ -n "$must" ]]; then
        measure "$store" "$sha" || code=$?
        # 2: no GPU. 3: the computer was busy.
        case $code in
            0) kind=measured ;;
            1) return 1 ;;
            *) say "$(short "$sha") could not be measured: the computer is busy"
                [[ "$how" == auto ]] || return 2
                kind=busy
                touch "$STATE/busy" ;;
        esac
    fi
    echo "ready $store $kind" >"$STATE/$sha"
    # Only now: until here the one before was the newest that could be installed.
    for link in "$STATE"/*.build "$STATE/next"; do
        [[ "$link" == "$STATE/$sha.build" ]] || rm -f "$link"
    done
}

# Posture as the flake has it, beside a file `commit` for whoever chooses between this and the
# system's: when the commit was made, the version of the C library, and the commit.
package() {
    cat <<NIX
let
  flake = builtins.getFlake "git+file://$CHECKOUT?rev=$1";
  system = builtins.currentSystem;
  pkgs = flake.inputs.nixpkgs.legacyPackages.\${system};
in
pkgs.runCommandLocal "posture-live" { } ''
  mkdir \$out
  ln -s \${flake.packages.\${system}.posture}/* \$out/
  echo "\${toString flake.lastModified} \${pkgs.stdenv.cc.libc.version} $1" >\$out/commit
''
NIX
}

# When it cannot say, it is measured.
draws() {
    local kinds
    kinds="$(cd "$CHECKOUT" && dev/changed.sh "$1" "$2" 2>/dev/null)" || return 0
    grep -qx drawing <<<"$kinds"
}

# In a tree of its own that stays, so that the next time compiles little.
measure() {
    local tree="${XDG_CACHE_HOME:-$HOME/.cache}/posture-live"
    if [[ -e "$tree/.git" ]]; then
        git -C "$tree" checkout --quiet --force --detach "$2" || return 2
    else
        git -C "$CHECKOUT" worktree prune
        git -C "$CHECKOUT" worktree add --quiet --detach "$tree" "$2" || return 2
    fi
    (cd "$tree" && dev/gate.sh --bin "$1/bin/posture") 9>&-
}

# The version in use, when it draws differently from the last one that was measured: `STORE COMMIT`.
unmeasured() {
    local store running last
    read -r store running <<<"$(in_use)"
    last="$(record measured)"
    # Not after going back, and not for a working tree.
    [[ "$running" != "$last" ]] && has "$running" "$last" || return 0
    if draws "$last" "$running"; then echo "$store $running"; else echo "$running" >"$STATE/measured"; fi
}
# The commits after the last measured one, up to $1, that draw differently.
suspects() {
    local sha
    for sha in $(git -C "$CHECKOUT" rev-list --first-parent "$(record measured)..$1"); do
        ! draws "$sha^" "$sha" || git -C "$CHECKOUT" log -1 --format='%h %s' "$sha"
    done
}

# Measures what was installed without it, once the computer has mains power and is calm. After a busy one
# not again for half an hour. A version that is too slow stays, and the owner decides.
late() {
    local store sha _ code list
    read -r store sha <<<"$(unmeasured)"
    [[ -n "$sha" ]] || return 0
    if [[ -n "$(find "$STATE/busy" -mmin -30 2>/dev/null)" ]] || ! calm; then
        say "$(short "$sha") is installed, not yet measured: the computer is busy"
        return 0
    fi
    # Twice, because the first time something else can have been in the way.
    for _ in 1 2; do
        systemd-ac-power || { say "$(short "$sha") is installed, not yet measured: on battery"; return 0; }
        say "measuring $(short "$sha"), which is installed"
        code=0
        measure "$store" "$sha" || code=$?
        [[ $code == 1 ]] || break
    done
    case $code in
        0) say "$(short "$sha") is measured: good"; rm -f "$STATE/slow" ;;
        1) systemd-ac-power || return 0
            list="$(suspects "$sha")"
            say "SLOW: $(short "$sha") draws too slowly here. One of these did it: $list"
            printf '%s draws too slowly here, since one of these:\n%s\n' "$(short "$sha")" "$list" >"$STATE/slow"
            tell critical "Posture draws too slowly" "It stays installed. One of these did it: $list" ;;
        *) say "$(short "$sha") is installed, not yet measured: the computer is busy"; touch "$STATE/busy"; return 0 ;;
    esac
    echo "$sha" >"$STATE/measured"
}
# Under a fifth of the last minute had something waiting for a CPU, the limit of dev/gate.sh.
calm() { [[ "$(sed -nE 's/^some .*avg60=([0-9]+).*/\1/p' "$PRESSURE" 2>/dev/null || true)" -lt 20 ]]; }

status() {
    local sha
    read -r _ sha <<<"$(in_use)"
    echo "Posture $(git -C "$CHECKOUT" log -1 --format='%h %s' "$sha" 2>/dev/null || echo "$sha")"
    read -r _ sha <<<"$(unmeasured)"
    [[ -z "$sha" ]] || printf 'Installed, not yet measured:\n%s\n' "$(suspects "$sha")"
    [[ ! -e "$STATE/slow" ]] || cat "$STATE/slow"
    [[ ! -e "$OFF" ]] || echo "The timer is off: $OFF"
}

# Why a restart would lock the owner out or disturb them. Nothing when it would not.
in_the_way() {
    local id type seen="" sock status file
    for id in $(loginctl show-user "$(id -u)" -P Sessions 2>/dev/null); do
        type="$(loginctl show-session "$id" -P Type 2>/dev/null)" || { echo "a session does not answer"; return; }
        case "$type" in wayland | x11) ;; *) continue ;; esac
        [[ "$(loginctl show-session "$id" -P State)" != closing ]] || continue
        [[ "$(loginctl show-session "$id" -P LockedHint)" == no ]] || { echo "the screen is locked"; return; }
        seen=1
    done
    [[ -n "$seen" ]] || { echo "no session says that its screen is open"; return; }
    # What the compositor itself holds, from the moment a lock is asked for.
    for sock in "$XDG_RUNTIME_DIR"/wayland-*.host; do
        listens "$sock" || continue
        status="$(host "$sock" status)" || { echo "Poise does not answer"; return; }
        [[ "$(jq -r '"\(.locked) \(.lock // "unlocked") \(.switching)"' <<<"$status")" == "false unlocked false" ]] \
            || { echo "the screen is locked, or Poise is being replaced"; return; }
    done
    for file in "$XDG_RUNTIME_DIR"/posture/asking/*; do
        # The question holds a lock on its file, which ends with the process.
        (exec 8<"$file" || { [[ ! -e "$file" ]]; exit; }; flock --shared --nonblock 8) 2>/dev/null \
            || { echo "Posture asks for a password"; return; }
    done
    # The same for a version of Posture that has no such file: polkit's helper runs while its card is open.
    ! pgrep -x polkit-agent-he >/dev/null || { echo "Posture asks for a password"; return; }
    # NixOS switches the system. That restarts the user's systemd too, in the middle of what is asked of it.
    ! pgrep -x '\.switch-to-conf|switch-to-confi' >/dev/null || { echo "the system is being switched"; return; }
    # A child of Posture, which a restart ends.
    ! pgrep -x -u "$(id -u)" wf-recorder >/dev/null || echo "the screen is recorded"
}
listens() { grep -q " 00010000 .* $1\$" "${POSTURE_LIVE_SOCKETS:-/proc/net/unix}"; }
host() { timeout 5 poise-host --admin-socket "$1" ctl "$2" 2>/dev/null; }

free() { [[ -z "$(in_the_way)" ]] && sleep "$POLL" && [[ -z "$(in_the_way)" ]]; }
# Free twice in a row, so not in the second of the unlock itself.
wait_until_free() {
    local until=$((SECONDS + $1)) why said=""
    while true; do
        why="$(in_the_way)"
        if [[ -z "$why" ]]; then
            sleep "$POLL"
            [[ -n "$(in_the_way)" ]] || return 0
            continue
        fi
        [[ "$why" == "$said" ]] || say "waiting: $why"
        said="$why"
        ((SECONDS < until)) || return 1
        sleep "$POLL"
    done
}

# Commit $1 is ready and nothing is in the way. Back to what was there when it does not work.
install() {
    local sha="$1" store kind was before used commit started=$SECONDS
    read -r _ store kind <<<"$(record "$sha")"
    read -r _ was <<<"$(in_use)"
    before="$(generation)"
    # Stopped halfway, the commands and the services would be two versions.
    trap '' TERM
    nix build --no-link --profile "$PROFILE" "$store" || { attempt_failed "$sha" "it could not be put in the profile"; return 1; }
    read -r used commit <<<"$(in_use)"
    if [[ "$used" != "$store" ]]; then
        put_back "$before"
        ! has "$commit" "$sha" || { say "the system has a newer one by now: $(short "$commit")"; return 1; }
        given_up "$sha" "the system starts $used instead: it is newer, or its C library is"
        return 1
    fi
    if start_used; then
        read -r used commit <<<"$(in_use)"
        [[ "$used" == "$store" ]] || { say "a system switch brought $(short "$commit") meanwhile, which runs now"; return 1; }
        echo live >"$STATE/$sha"
        rm -f "$STATE/$sha.build"
        case $kind in
            measured) echo "$sha" >"$STATE/measured"; rm -f "$STATE/slow" ;;
            same) [[ "$(record measured)" != "$was" ]] || echo "$sha" >"$STATE/measured" ;;
            *) say "$(short "$sha") is installed, not yet measured" ;;
        esac
        nix-env --profile "$PROFILE" --delete-generations "+$KEEP" 2>/dev/null || true
        # What runs next comes from the checkout. One that stands on a branch stays.
        [[ "$(git -C "$CHECKOUT" symbolic-ref --short HEAD 2>/dev/null)" != main ]] \
            || git -C "$CHECKOUT" merge --quiet --ff-only "$sha" 2>/dev/null || true
        say "LIVE: $(short "$sha") after $((SECONDS - started)) s, $(($(date +%s) - $(git -C "$CHECKOUT" log -1 --format=%ct "$sha"))) s after its merge"
        return
    fi
    put_back "$before"
    failed "$sha" "it did not start, or not for long"
    return 1
}

# Commit $1 is $2 or comes after it.
has() { git -C "$CHECKOUT" merge-base --is-ancestor "$2" "$1" 2>/dev/null; }

put_back() {
    if [[ -n "$1" ]]; then nix-env --profile "$PROFILE" --switch-generation "$1"; else rm -f "$PROFILE"; fi
}

# The services on the version that is in use now, after something failed.
return_to_used() {
    if start_used; then say "back on $(in_use)"; return; fi
    tell critical "Posture does not start" "Neither the new version nor the one before. Log: journalctl --user -u posture"
    return 1
}

# Restarts the services on the version in use, and looks whether it is well. A system switch at the same
# time restarts them too, and can change which version is in use. That looks like a broken version and is
# none, so once more when the switch is over.
start_used() {
    local system store
    while true; do
        system="$(system)"
        read -r store _ <<<"$(in_use)"
        ! { restart && healthy "$store"; } || return 0
        [[ "$(system)" != "$system" ]] || return 1
        say "the system was switched meanwhile: once more"
        sleep "$START"
    done
}
# What a system switch replaces: the system, the program that chooses, and the units.
system() {
    local unit
    readlink -f /run/current-system || true
    readlink -f "$(type -P posture-in-use)"
    for unit in "${UNITS[@]}"; do readlink -f "$(systemctl --user show "$unit" -P FragmentPath)" || true; done
}

# All at once, so that they are the same version. The last look is right before, however long the screen
# stays locked.
restart() {
    local why sock session _
    while true; do
        while why="$(in_the_way)" && [[ -n "$why" ]]; do
            say "waiting: $why"
            wait_until_free 3600 || true
        done
        # Shared with Poise's dev/live/live.sh, which holds it while it replaces Poise. Both at once made
        # the screen stand still for 5 s.
        exec 7>"$XDG_RUNTIME_DIR/desktop-switch.lock"
        ! flock -n 7 || break
        say "another installer switches now; it goes on after that"
        flock -w "$TURN" 7 || say "that takes too long: it goes on now"
        # Something can have come in the way since. If so, the other does not wait for it too.
        [[ -n "$(in_the_way)" ]] || break
        exec 7>&-
    done
    # Or a version that crashed often stands in the way of the one that comes back.
    systemctl --user reset-failed "${UNITS[@]}" 2>/dev/null || true
    # Its answer says little: a system switch that begins now cuts the connection, and the services restart
    # all the same. `healthy` looks at the services themselves.
    systemctl --user restart "${UNITS[@]}" || say "systemctl did not see the restart end"
    exec 7>&-
    # A lock that began in that instant has lost its lock screen before logind knew of it, which is
    # what a new Posture goes by. Ask for one until it is there: the new idle manager may not listen yet.
    for sock in "$XDG_RUNTIME_DIR"/wayland-*.host; do
        listens "$sock" || continue
        session="$(loginctl show-user "$(id -u)" -P Display)"
        for _ in {1..30}; do
            [[ "$(host "$sock" status | jq -r .locked)" == true ]] || break
            [[ "$(loginctl show-session "$session" -P LockedHint)" != yes ]] || break
            loginctl lock-session "$session" || true
            sleep "$POLL"
        done
    done
}

# Every service runs from $1 and stays, the shell answers, and the next lock screen is warm.
healthy() {
    local until=$((SECONDS + START)) before
    until up "$1"; do
        [[ -z "$(crashed 1)" ]] || { say "$(crashed 1) crashed"; return 1; }
        ((SECONDS < until)) || { say "not up: $(up "$1" say)"; return 1; }
        sleep 0.3
    done
    before="$(pids)"
    sleep "$WATCH"
    if [[ "$(pids)" != "$before" ]] || ! up "$1"; then
        say "it did not stay up: $(up "$1" say)"
        return 1
    fi
}
pids() { local unit; for unit in "${UNITS[@]}"; do systemctl --user show "$unit" -P MainPID; done; }
# The first service that has crashed $1 times since it was started.
crashed() {
    local unit
    for unit in "${UNITS[@]}"; do
        [[ "$(systemctl --user show "$unit" -P NRestarts)" -lt "$1" ]] || { echo "$unit"; return; }
    done
}
up() {
    local unit pid shell="" idle="" child programs
    programs="$(readlink -f "$1/bin")"
    for unit in "${UNITS[@]}"; do
        pid="$(systemctl --user show "$unit" -P MainPID)"
        [[ "$(exe "$pid")" == "$programs"/* ]] || { [[ -z "${2:-}" ]] || echo "$unit"; return 1; }
        case $unit in posture.service) shell=$pid ;; posture-idle.service) idle=$pid ;; esac
    done
    # It has the desktop's notifications, so its main loop runs.
    [[ "$(busctl --user status org.freedesktop.Notifications 2>/dev/null | sed -n 's/^PID=//p')" == "$shell" ]] \
        || { [[ -z "${2:-}" ]] || echo "the notifications"; return 1; }
    for child in $(pgrep -P "$idle"); do
        [[ "$(exe "$child")" != "$programs"/* ]] || return 0
    done
    [[ -z "${2:-}" ]] || echo "the lock screen"
    return 1
}
exe() { readlink "${POSTURE_LIVE_PROC:-/proc}/$1/exe" 2>/dev/null || true; }

# Goes back from a version that was well for the first seconds and then kept crashing, within its first hour.
crash_loop() {
    local unit
    [[ "$(record "$1")" == live && -n "$(find "$STATE/$1" -mmin -60)" ]] || return 0
    unit="$(crashed 3)"
    [[ -n "$unit" ]] || return 0
    nix-env --profile "$PROFILE" --rollback || put_back ""
    failed "$1" "$unit crashed again and again"
}

back() {
    local before
    [[ -e "$PROFILE" ]] || refuse "the system's own version runs, and there is none before it"
    before="$(in_use)"
    nix-env --profile "$PROFILE" --rollback || put_back ""
    [[ "$(in_use)" != "$before" ]] || refuse "the system's own version runs, and is newer than the one before"
    say "going back to $(in_use)"
    return_to_used
}

# The network can be the reason, or a computer under load: one more attempt.
attempt_failed() {
    if [[ "$(record "$1")" == "1 attempt" ]]; then given_up "$1" "$2, twice"; return; fi
    echo "1 attempt" >"$STATE/$1"
    say "$(short "$1"): $2; one more attempt"
}

given_up() {
    echo "failed: $2" >"$STATE/$1"
    rm -f "$STATE/$1.build"
    say "$(short "$1") failed: $2"
    # Posture itself shows it, so not before one runs.
    tell critical "Posture was not updated" "$(short "$1"): $2. A version that works stays. Log: journalctl --user -u $UNIT"
}

# The same after a restart: first back to a version that works.
failed() {
    echo "failed: $2" >"$STATE/$1"
    return_to_used || true
    given_up "$1" "$2"
}

# In a function, so that bash has read all of it before an install moves the checkout.
main "$@"
exit
