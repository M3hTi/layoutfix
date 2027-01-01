# Builds the .deb and the AppImage. Ubuntu 22.04 is the oldest supported system: building on a newer
# one would raise the minimum glibc.
#   docker build -t layoutfix-linux packaging
#   docker run --rm -v "$PWD:/src:ro" -v "$PWD/target/linux:/out" layoutfix-linux
FROM ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends \
  build-essential ca-certificates curl file pkg-config xz-utils patchelf xdg-utils desktop-file-utils \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev \
  && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL https://nodejs.org/dist/v24.22.0/node-v24.22.0-linux-x64.tar.xz | tar xJ -C /usr/local --strip-components=1
ENV PATH=/root/.cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal
# AppImage tools need FUSE otherwise, which containers don't have.
ENV APPIMAGE_EXTRACT_AND_RUN=1 CARGO_TARGET_DIR=/target
# A copy, because the host's node_modules and ui/dist belong to another system.
CMD mkdir -p /work && cd /src \
  && tar cf - --exclude=./target --exclude=./.git --exclude=node_modules --exclude=./ui/dist . | tar xf - -C /work \
  && cd /work && npm --prefix ui ci && ui/node_modules/.bin/tauri build -- --locked \
  && cp /target/release/bundle/deb/*.deb /target/release/bundle/appimage/*.AppImage /out/
