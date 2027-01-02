#!/usr/bin/env bash
# Cargo's runner for the tests (dev/check.sh): starts a test program and does
# not wait for it, so that several run beside each other. Cargo runs them one
# after the other, and most of their time is spent waiting.
#
# On file descriptor 9 is a pipe with a line for each program that may run at
# once: one is taken here, and put back when the program is done. So all are
# done once every line is back. In PSTR_TEST_OUT each program leaves
# NAME.log, and NAME.failed when it failed. One that has not ended after five
# minutes never will: it is stopped, and fails with exit code 124.
set -u
read -r -u 9 _ || exit 1
out="$PSTR_TEST_OUT/$(basename "$1")"
(
  trap 'echo >&9' EXIT
  timeout -k 5 300 "$@" </dev/null >"$out.log" 2>&1 9>&- || echo "$1: exit $?" >"$out.failed"
) >/dev/null 2>&1 &
