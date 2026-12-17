#!/bin/sh
# Tries Rustlook on Linux, in a container, with a real Microsoft 365 session.
#
#   scripts/linux-trial/run.sh start        builds the image and starts the desktop
#   scripts/linux-trial/run.sh read-check   signs in if needed (on the desktop), then reads
#   scripts/linux-trial/run.sh write-check  the same writes as on macOS, to yourself only
#   scripts/linux-trial/run.sh app          the app itself, on the desktop
#   scripts/linux-trial/run.sh stop         stops the container (the session stays)
#   scripts/linux-trial/run.sh forget       removes the container and its volumes
#
# The desktop is at http://localhost:6080/vnc.html, on this machine only. The browser
# profile, which holds the session, stays in the volume rustlook-trial-home.
set -e
NAME=rustlook-linux-trial
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
# A terminal when there is one, so that Ctrl+C reaches the check.
in_container() {
    if [ -t 0 ]; then docker exec -it "$NAME" bash -lc "$*"; else docker exec "$NAME" bash -lc "$*"; fi
}
build() { in_container "cargo build --locked -q -p $1"; }
case "$1" in
start)
    docker build -t "$NAME" "$ROOT/scripts/linux-trial"
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" --shm-size=1g -p 127.0.0.1:6080:6080 \
        -v "$ROOT":/src:ro -v rustlook-trial-target:/target -v rustlook-trial-home:/home/trial \
        "$NAME" >/dev/null
    docker exec -u root "$NAME" chown trial /target /home/trial
    build rustlook-dev
    echo "Desktop: http://localhost:6080/vnc.html"
    ;;
read-check)
    build rustlook-dev
    in_container "/target/debug/rustlook-dev read-check --browser /usr/local/bin/chromium-trial"
    ;;
write-check)
    build rustlook-dev
    in_container "/target/debug/rustlook-dev write-check --browser /usr/local/bin/chromium-trial --drafts --marks --moves --send-to-self --attachments"
    ;;
app)
    build rustlook-ui
    in_container 'mkdir -p "$RUSTLOOK_HOME/config" && cp -n /opt/rustlook-trial-config.toml "$RUSTLOOK_HOME/config/config.toml"; /target/debug/rustlook'
    ;;
stop) docker stop "$NAME" ;;
forget)
    docker rm -f "$NAME"
    docker volume rm rustlook-trial-target rustlook-trial-home
    ;;
*) sed -n '2,13p' "$0" ;;
esac
