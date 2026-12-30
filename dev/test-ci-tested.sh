#!/usr/bin/env bash
# Tests ci-tested.sh, with a repository and a GitHub that are made up. Needs jq.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
t="$(mktemp -d)"
trap 'rm -rf "$t"' EXIT
export GITHUB_REPOSITORY=o/r GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null T="$t" PATH="$t/bin:$PATH"
mkdir "$t/bin"
# `gh api PATH --jq FILTER` answers from the file with the name of the path's last part.
cat >"$t/bin/gh" <<'GH'
#!/usr/bin/env bash
file="${2%%\?*}"
[[ -f "$T/${file##*/}" ]] || exit 1
[[ "$2" != *name=* || "$(cat "$T/name")" == "$(sed 's/.*name=\([^&]*\).*/\1/' <<<"$2")" ]] || { echo; exit; }
jq -r "$4" "$T/${file##*/}"
GH
chmod +x "$t/bin/gh"

git init -q -b main "$t/repo"
cd "$t/repo"
git config user.name t
git config user.email t@example.org
mkdir dev
cp "$here/ci-tested.sh" dev/
commit() { # FILE: a new text in it, as a commit
    mkdir -p "$(dirname "$1")"
    echo "$RANDOM $RANDOM" >>"$1"
    git add -A
    git commit -q -m "$1"
}
failed=0
expect() { # yes|no WHAT ARGUMENT...
    local want="$1" what="$2" got=no
    shift 2
    ! dev/ci-tested.sh "$@" >"$t/out" 2>&1 || got=yes
    [[ "$got" == "$want" ]] || { echo "FAIL: $what: $got, not $want: $(cat "$t/out")"; failed=1; }
}
run() { # NUMBER CONCLUSION [EVENT] [WORKFLOW]
    jq -n --arg c "$2" --arg e "${3:-pull_request}" --arg w "${4:-checks.yml}" \
        '{path: ".github/workflows/\($w)", event: $e, status: "completed", conclusion: $c, html_url: "url"}' >"$t/$1"
}
artifact() { # NUMBER REPOSITORY
    jq -n --argjson n "$1" --argjson h "$2" \
        '{artifacts: [{workflow_run: {id: $n, repository_id: 1, head_repository_id: $h}}]}' >"$t/artifacts"
}
passed() { jq -n --arg sha "$(git rev-parse "$1")" '{workflow_runs: [{head_sha: $sha}]}' >"$t/runs"; }

commit crates/a.rs
commit crates/a.rs
dev/ci-tested.sh name >"$t/name"
expect no "GitHub does not answer" tree
artifact 7 1
run 7 success
passed HEAD
expect no "the commit before did not pass" tree
passed HEAD^
expect yes "the same files passed" tree
artifact 7 2
expect no "they passed in a fork" tree
artifact 7 1
run 7 failure
expect no "they failed" tree
run 7 success push
expect no "not on a pull request" tree
run 7 success pull_request main.yml
expect no "another workflow" tree
run 7 success
commit crates/b.rs
passed HEAD^
expect no "other files" tree

passed HEAD
expect no "only this commit itself passed" before main.yml
for file in docs/A.md docs/internals/B.md README.md; do
    commit "$file"
    expect yes "$file after one that passed" before main.yml
done
for file in crates/c/README.md LICENSE flake.lock; do
    passed HEAD
    commit "$file"
    expect no "$file after one that passed" before main.yml
done
passed HEAD
git mv crates/a.rs docs/a.rs
git commit -q -m moved
expect no "code that moved to docs/" before main.yml
[[ $failed == 0 ]] && echo "test-ci-tested: good"
exit "$failed"
