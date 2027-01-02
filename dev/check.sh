#!/usr/bin/env bash
# Everything that says whether a change is right, in one command: format,
# every test in the workspace with real widgets, and clippy with warnings as
# errors. Run it after an edit instead of picking crates by hand.
#
#   dev/check.sh            all three
#   dev/check.sh --tests    the tests alone
#
# Always the whole workspace: cargo compiles only the crates an edit reaches,
# and running all the tests takes a few seconds. dev/check-features.py sees to
# it that `cargo test -p one-crate` uses the same build.
#
# The widget tests get a headless sway of their own (nix/headless-session.sh),
# never the session's, and a home of their own.
#
# The test programs run beside each other (dev/test-beside.sh), as many as
# PSTR_TEST_JOBS says: one for each processor, but at most eight. There are no
# documentation tests, whose empty runs took longer than the tests;
# crates/posture/tests/layering.rs fails when somebody writes one.
#
# PSTR_JOBS sets how many crates compile at once: two.
# After an edit in `ui` eight took 5.4 GB and two 1.3 GB, and a third job
# added memory and no speed (2026-12-25, a busy laptop).
set -uo pipefail
self="$(realpath "$0")"
cd "$(git rev-parse --show-toplevel)" || exit 2
# Always this repo's own dev shell: IN_NIX_SHELL may be another project's.
if [ -z "${PSTR_CHECK_SHELL:-}" ]; then
  exec env PSTR_CHECK_SHELL=1 nix develop -c "$self" "$@"
fi
tests_only=""
case "${1:-}" in
  "") ;;
  --tests) tests_only=1 ;;
  *) echo "usage: dev/check.sh [--tests]" >&2; exit 2 ;;
esac
export CARGO_BUILD_JOBS="${PSTR_JOBS:-2}"
target="${CARGO_TARGET_DIR:-target}"
mkdir -p "$target"
log="$target/check-tests.log" lint="$target/check-clippy.log"
# What cargo built or found built, for dev/warm.sh.
used="$target/check-used"
status=0

if [ -z "$tests_only" ] && ! cargo fmt --all --check >/dev/null 2>&1; then
  echo "check: not formatted (cargo fmt --all)"; status=1
fi
# Nothing to do while the manifests are as at its last pass.
if [ -z "$tests_only" ] && ! dev/check-features.py >/dev/null; then status=1; fi

SECONDS=0
if ! cargo test --workspace --no-run --quiet --message-format=json-render-diagnostics \
  2>"$log" >"$used-tests.json"; then
  grep -E '^(error|warning)|^ *-->' "$log" | head -n 60 | grep . || tail -n 20 "$log"
  echo "check: does not compile (whole log: $log)"; exit 1
fi

compiled=$SECONDS

# Clippy needs the build directory, which the tests, once compiled, do not.
if [ -z "$tests_only" ]; then
  nice cargo clippy --workspace --all-targets --quiet --message-format=json-render-diagnostics \
    -- -D warnings 2>"$lint" >"$used-clippy.json" &
  clippy=$!
fi

# What the person who runs this has saved: no test may change it. Their state
# folder is not compared, since the panel they use writes there all day; the
# planted files below stand for it.
settings="${XDG_CONFIG_HOME:-$HOME/.config}/posture"
saved() { find "$@" -printf '%p %i %s %T@\n' 2>/dev/null | sort; }
before="$(saved "$settings")"

# In a subshell: the session changes the environment (the home, the
# runtime directory), which clippy must not see.
if (
  TMPDIR="$(mktemp -d /tmp/pstr-check-XXXXXX)" || exit 1
  export TMPDIR HEADLESS_SWAY_CONFIG="$PWD/nix/headless-sway.conf"
  trap 'headless_session_stop 2>/dev/null; rm -rf --one-file-system "$TMPDIR"' EXIT
  # shellcheck source=nix/headless-session.sh
  source nix/headless-session.sh || exit 1
  # A test program has a home of its own (crates/base-core/src/paths.rs). One
  # that goes around it, or starts another program, meets these.
  own=("$XDG_CONFIG_HOME/posture" "$XDG_STATE_HOME/posture" "$XDG_CACHE_HOME/posture")
  mkdir "${own[@]}" || exit 1
  for file in "${own[0]}"/{settings,glass}.json \
    "${own[1]}"/{launcher-frecency,workspace-labels}.json "${own[2]}/wallpaper-source"; do
    echo '{}' >"$file"
  done
  planted="$(saved "${own[@]}")"
  export PSTR_TEST_OUT="$TMPDIR/tests"
  jobs="${PSTR_TEST_JOBS:-$(nproc)}"
  jobs=$((jobs < 8 ? jobs : 8))
  mkdir "$PSTR_TEST_OUT" && mkfifo "$TMPDIR/turns" && exec 9<>"$TMPDIR/turns" || exit 1
  for ((i = 0; i < jobs; i++)); do echo >&9; done
  host="$(rustc -vV | sed -n 's/^host: //p')" runner="$PWD/dev/test-beside.sh"
  cargo --config "target.$host.runner='$runner'" \
    test --workspace --lib --bins --tests --quiet --no-fail-fast || failed=1
  for ((i = 0; i < jobs; i++)); do read -r -u 9 _; done
  exec 9>&-
  cat "$PSTR_TEST_OUT"/*.log
  # A crash leaves no line of its own in the program's log.
  ! cat "$PSTR_TEST_OUT"/*.failed 2>/dev/null || failed=1
  if ! diff <(echo "$planted") <(echo "$(saved "${own[@]}")"); then
    echo "a test changed files in the home folder (< before, > after): take the path from posture_base_core::paths"
    failed=1
  fi
  exit "${failed:-0}"
) >"$log" 2>&1; then
  awk '/^test result: ok/ { n += $4 } END { print "check: " n " tests passed" }' "$log"
  echo "check: compiled in $compiled s, tests ran in $((SECONDS - compiled)) s"
else
  grep -vE '^(running [0-9]+ tests?|test result: ok\..*|[.iF]+( [0-9]+/[0-9]+)?|)$' "$log" | tail -n 300
  sed -nE 's/^---- (.*) stdout ----$/  failed: \1/p' "$log"
  echo "check: tests failed (whole log: $log)"; status=1
fi
if ! diff <(echo "$before") <(echo "$(saved "$settings")"); then
  echo "check: $settings changed while the tests ran (< before, > after): unless you changed a setting, a test did"
  status=1
fi

if [ -z "$tests_only" ]; then
  if wait "$clippy"; then
    echo "check: clippy is clean"
  else
    grep -E '^(error|warning)|^ *-->' "$lint" | head -n 60
    echo "check: clippy failed (whole log: $lint)"; status=1
  fi
  # What that compiled, for the next new worktree to start from. Not having it
  # costs time only.
  [ "$status" != 0 ] || [ -n "${CARGO_TARGET_DIR:-}" ] || dev/warm.sh refresh || true
fi
exit "$status"
