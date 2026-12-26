#!/usr/bin/env bash
# Closes the issues fixed by a release, once it is published.
#
#   scripts/close-fixed-issues.sh VERSION COMMIT [--dry-run]
#
# Reads the commit messages between the previous full release and COMMIT. An issue is fixed
# when a message says `Fixes-in-release: #12`, or uses a closing keyword of GitHub
# (`Fixes #12`). Issues already closed, and pull requests, are left alone.
#
# Needs gh, with GH_TOKEN and GITHUB_REPOSITORY (owner/name) set, and the tags of the repository.
set -euo pipefail

version="${1:?the version released, without the v}"
commit="${2:?the commit released}"
dry_run="${3:-}"
repository="${GITHUB_REPOSITORY:?owner/name}"

# The changes of a pre-release belong to the full release that follows it.
previous="$(git describe --tags --abbrev=0 --match 'v*' --exclude '*-*' "$commit^" 2>/dev/null || true)"
range="${previous:+$previous..}$commit"
echo "Commits read: $range"

keywords='(close[sd]?|fix(e[sd])?|resolve[sd]?|fixes-in-release)'
issues="$(git log --format=%B "$range" |
  { grep -oiE "(^|[^[:alnum:]_-])$keywords:?[[:space:]]+#[0-9]+" || true; } |
  { grep -oE '[0-9]+$' || true; } | sort -nu)"

failed=0
for issue in $issues; do
  if ! state="$(gh api "repos/$repository/issues/$issue" \
    --jq 'if has("pull_request") then "a pull request" else .state end')"; then
    echo "::warning::could not read #$issue"
    failed=1
  elif [ "$state" != open ]; then
    echo "#$issue: $state, left alone"
  elif [ "$dry_run" = --dry-run ]; then
    echo "#$issue: would be closed"
  elif gh issue close "$issue" --repo "$repository" --reason completed \
    --comment "Released in [v$version](https://github.com/$repository/releases/tag/v$version)."; then
    echo "#$issue: closed"
  else
    echo "::warning::could not close #$issue"
    failed=1
  fi
done
exit "$failed"
