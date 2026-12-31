#!/bin/sh
# Runs the ignored X11 tests on a virtual display, inside the image built from ./Dockerfile:
#   docker build -t layoutfix-x11-test crates/platform/tests/x11
#   docker run --rm -v "$PWD:/src" -w /src layoutfix-x11-test crates/platform/tests/x11/run.sh
set -e
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/target}" DISPLAY=:99
Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 &
sleep 1
openbox >/dev/null 2>&1 &
sleep 1
exec cargo test --locked -p layoutfix-platform --test x11 -- --ignored --nocapture --test-threads=1 "$@"
