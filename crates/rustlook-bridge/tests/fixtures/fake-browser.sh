#!/bin/sh
# Stands in for a Chromium browser in the tests of the engine. Files in the profile folder say
# what it does: `failures` holds how many of its starts fail, `failure` how they do, and `port`
# the debugging port it claims to open. Each start adds a line to `starts`.
for argument; do
    case $argument in
    --user-data-dir=*) profile=${argument#*=} ;;
    esac
done
echo start >>"$profile/starts"
if [ "$(wc -l <"$profile/starts")" -le "$(cat "$profile/failures")" ]; then
    case $(cat "$profile/failure") in
    crash) kill -ABRT $$ ;;
    hang) exec sleep 60 ;;
    hand-over) exit 0 ;;
    esac
fi
printf '%s\n/devtools/browser/fake\n' "$(cat "$profile/port")" >"$profile/DevToolsActivePort"
exec sleep 60
