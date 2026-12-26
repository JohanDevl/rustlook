#!/usr/bin/env bash
# Moves the issues that commits fix: in review once on develop, closed once released.
#
#   scripts/fixed-issues.sh in-review BEFORE COMMIT [--dry-run]     commits pushed to develop
#   scripts/fixed-issues.sh released VERSION COMMIT [--dry-run]     commits since the last release
#
# An issue is fixed when a commit message says `Fixes-in-release: #12`, or uses a closing
# keyword of GitHub (`Fixes #12`). GitHub closes the issue by itself for the latter as soon as
# it reaches develop: `in-review` opens it again. Pull requests are left alone, as are issues
# closed as not planned or duplicate.
#
# Needs gh, with GH_TOKEN and GITHUB_REPOSITORY (owner/name) set, and the history and tags of
# the repository.
set -euo pipefail

mode="${1:?in-review or released}"
commit="${3:?the last commit to read}"
dry_run="${4:-}"
repository="${GITHUB_REPOSITORY:?owner/name}"

case "$mode" in
  in-review)
    previous="$2"
    # A forced push or a new branch: the commit before is not in the history.
    git cat-file -e "$previous^{commit}" 2>/dev/null || previous="$commit^"
    ;;
  released)
    version="$2"
    # The changes of a pre-release belong to the full release that follows it.
    previous="$(git describe --tags --abbrev=0 --match 'v*' --exclude '*-*' "$commit^" 2>/dev/null || true)"
    ;;
  *)
    echo "unknown mode: $mode" >&2
    exit 2
    ;;
esac
range="${previous:+$previous..}$commit"
echo "Commits read: $range"

keywords='(close[sd]?|fix(e[sd])?|resolve[sd]?|fixes-in-release)'
issues="$(git log --format=%B "$range" |
  { grep -oiE "(^|[^[:alnum:]_-])$keywords:?[[:space:]]+#[0-9]+" || true; } |
  { grep -oE '[0-9]+$' || true; } | sort -nu)"

move() {
  if [ "$mode" = in-review ]; then
    gh api --method PATCH "repos/$repository/issues/$1" -f status='In review' --silent
  else
    gh issue close "$1" --repo "$repository" --reason completed \
      --comment "Released in [v$version](https://github.com/$repository/releases/tag/v$version)."
  fi
}

failed=0
for issue in $issues; do
  if ! state="$(gh api "repos/$repository/issues/$issue" --jq \
    'if has("pull_request") then "a pull request"
     elif .state == "open" then "open"
     else "closed as \(.state_reason)" end')"; then
    echo "::warning::could not read #$issue"
    failed=1
    continue
  fi
  case "$mode/$state" in
    */open | "in-review/closed as completed") ;;
    *)
      echo "#$issue: $state, left alone"
      continue
      ;;
  esac
  if [ "$dry_run" = --dry-run ]; then
    echo "#$issue: $state, would be moved ($mode)"
  elif move "$issue"; then
    echo "#$issue: moved ($mode)"
  else
    echo "::warning::could not move #$issue"
    failed=1
  fi
done
exit "$failed"
