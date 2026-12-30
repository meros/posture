#!/usr/bin/env bash
# Whether a commit of main has been tested before it came there. For .github/workflows: what has
# passed need not run again. Needs GITHUB_REPOSITORY, GH_TOKEN and the commits before this one.
#
#   dev/ci-tested.sh name               the name for the artifact that a pull request's run leaves
#   dev/ci-tested.sh tree               has Checks passed on a pull request with exactly these files, on
#                                       top of the same commit, and on main for that one?
#   dev/ci-tested.sh before WORKFLOW    has WORKFLOW passed on a commit of main before this one, from
#                                       which only documents differ?
#
# 0: yes, and which. Anything else: no, or GitHub does not say, and then all of it runs.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
api="repos/${GITHUB_REPOSITORY:?}/actions"

# All files, and the commit they were compared with: a pull request's run leaves out what the change
# cannot break (dev/changed.sh), so it says something only where that one passed.
name() { echo "tree-$(git rev-parse 'HEAD^{tree}')-on-$(git rev-parse 'HEAD^1')"; }
passed_on_main() {
    gh api "$api/workflows/$1/runs?branch=main&event=push&status=success&per_page=50" \
        --jq '.workflow_runs[].head_sha'
}
# Neither the package nor a trial reads these. (Tests do: dev/changed.sh.)
only_documents() {
    local paths path
    paths="$(git -c core.quotePath=false diff --name-only --no-renames "$1" HEAD)" || return 1
    while IFS= read -r path; do
        case "$path" in "" | docs/*) ;; */*) return 1 ;; *.md) ;; *) return 1 ;; esac
    done <<<"$paths"
}

case "${1:-}" in
    name) name; exit 0 ;;
    tree)
        passed="$(passed_on_main checks.yml)"
        grep -qx "$(git rev-parse 'HEAD^1')" <<<"$passed" \
            || { echo "the commit before has not passed"; exit 1; }
        # Not one from a fork: anybody can write what runs there.
        runs="$(gh api "$api/artifacts?name=$(name)&per_page=20" --jq '.artifacts[].workflow_run
            | select(.head_repository_id == .repository_id) | .id')"
        for run in $runs; do
            passed="$(gh api "$api/runs/$run" --jq 'select((.path | startswith(".github/workflows/checks.yml"))
                and .event == "pull_request" and .status == "completed" and .conclusion == "success") | .html_url')"
            [[ -z "$passed" ]] || { echo "the same files passed on a pull request: $passed"; exit 0; }
        done
        echo "no pull request's run has passed on these files"
        ;;
    before)
        passed="$(passed_on_main "${2:?}")"
        for sha in $(git rev-list --first-parent --skip=1 HEAD); do
            only_documents "$sha" || break
            ! grep -qx "$sha" <<<"$passed" || { echo "$2 passed on $sha, and only documents differ"; exit 0; }
        done
        echo "$2 has not passed on a commit from which only documents differ"
        ;;
    *) echo "usage: dev/ci-tested.sh name | tree | before WORKFLOW" >&2; exit 2 ;;
esac
exit 1
