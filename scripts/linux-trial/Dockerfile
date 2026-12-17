# A Linux desktop in a container, to try Rustlook on a real Microsoft 365 session from a
# machine that is not running Linux. See scripts/linux-trial/run.sh.
FROM rust:1.100-trixie

RUN apt-get update && apt-get install --no-install-recommends -y \
        chromium fonts-dejavu fonts-noto-color-emoji \
        xvfb x11vnc novnc websockify fluxbox xterm \
        build-essential pkg-config libfontconfig-dev libwayland-dev \
        libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libx11-xcb-dev libxcb1-dev \
        libvulkan1 mesa-vulkan-drivers \
    && rm -rf /var/lib/apt/lists/*

# Chromium's own sandbox needs namespaces a container does not give; the container is the
# sandbox here. Rustlook is told to use this launcher with --browser.
RUN printf '#!/bin/sh\nexec /usr/bin/chromium --no-sandbox "$@"\n' > /usr/local/bin/chromium-trial \
    && chmod +x /usr/local/bin/chromium-trial

# The app on this desktop uses that launcher too.
RUN printf '[engine]\nkind = "chromium"\nbrowser_path = "/usr/local/bin/chromium-trial"\n' \
        > /opt/rustlook-trial-config.toml

RUN useradd --create-home --shell /bin/bash trial
COPY desktop.sh /usr/local/bin/desktop.sh
RUN chmod +x /usr/local/bin/desktop.sh

# Every Rustlook folder (cache, browser profile with the session, settings) in the volume.
ENV DISPLAY=:1 CARGO_TARGET_DIR=/target RUSTUP_TOOLCHAIN=1.100 RUSTLOOK_HOME=/home/trial/rustlook
USER trial
WORKDIR /src
CMD ["/usr/local/bin/desktop.sh"]
