#!/bin/sh
# A virtual screen, a window manager, and noVNC to see it from a browser on the host.
set -e
Xvfb :1 -screen 0 1400x900x24 -nolisten tcp &
sleep 1
fluxbox >/dev/null 2>&1 &
x11vnc -display :1 -forever -shared -nopw -localhost -quiet &
exec websockify --web /usr/share/novnc 6080 localhost:5900
