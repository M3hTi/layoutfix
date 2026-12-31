FROM rust:1-trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
  xvfb openbox xterm xclip xdotool x11-utils x11-xkb-utils xkb-data dbus dbus-x11 imagemagick \
  python3 python3-xlib python3-gi gir1.2-gtk-3.0 gir1.2-gtk-4.0 python3-pyqt6 firefox-esr chromium \
  fonts-dejavu-core fonts-noto-core \
  && rm -rf /var/lib/apt/lists/*
RUN apt-get update && apt-get install -y --no-install-recommends \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libxdo-dev librsvg2-dev libssl-dev stalonetray \
  && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy rustfmt && useradd -m tester
