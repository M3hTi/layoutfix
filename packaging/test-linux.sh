#!/bin/bash
# Uses a package on a clean system, inside a throwaway container:
#   docker run --rm --shm-size=1g -v "$PWD:/src:ro" ubuntu:24.04 bash /src/packaging/test-linux.sh /src/target/linux/X.deb
# Works for a .deb (install, use, remove) and an AppImage.
set -u
pkg=$1
export DEBIAN_FRONTEND=noninteractive DISPLAY=:99 HOME=/root LANG=C.UTF-8 XDG_RUNTIME_DIR=/tmp/xdg
mkdir -m 700 -p $XDG_RUNTIME_DIR
failed=0
check() { if [ "$2" = "$3" ]; then echo "PASS  $1"; else echo "FAIL  $1: got '$2', want '$3'"; failed=1; fi; }

apt-get update -qq
if [[ $pkg == *.deb ]]; then
  apt-get install -y -qq --no-install-recommends "$pkg" >/dev/null 2>/tmp/apt || { cat /tmp/apt; exit 1; }
  app=/usr/bin/layoutfix
  check "menu entry" "$(grep -h ^Name= /usr/share/applications/layoutfix.desktop)" "Name=LayoutFix"
  check "licence files" "$(find /usr/lib/layoutfix -name '*LICENSE*.txt' -size +0 -o -name 'THIRD_PARTY_NOTICES.md' | wc -l)" 3
  check "no missing libraries" "$(ldd $app | grep -c 'not found')" 0
else
  cp "$pkg" /tmp/layoutfix.AppImage && chmod +x /tmp/layoutfix.AppImage
  app=/tmp/layoutfix.AppImage
  export APPIMAGE_EXTRACT_AND_RUN=1 # containers have no FUSE
  # What every desktop has, and AppImages leave to the system.
  apt-get install -y -qq --no-install-recommends libgl1 libegl1 libfontconfig1 libfribidi0 libharfbuzz0b libthai0 >/dev/null 2>&1
fi
apt-get install -y -qq --no-install-recommends xvfb openbox xterm xdotool xclip dbus-x11 zenity \
  stalonetray x11-xkb-utils procps imagemagick fonts-dejavu-core >/dev/null 2>&1

Xvfb :99 -screen 0 1024x768x24 >/dev/null 2>&1 &
sleep 2
eval "$(dbus-launch --sh-syntax)"
openbox >/dev/null 2>&1 &
stalonetray --geometry 1x1-0-0 --window-type normal >/dev/null 2>&1 &
sleep 1
dbus-monitor "interface='org.freedesktop.Notifications'" >/tmp/notes 2>&1 &
WAYLAND_DISPLAY=wayland-0 GDK_BACKEND=x11 timeout 30 $app >/dev/null 2>&1
check "says that Wayland isn't supported" "$(grep -c 'string "Wayland' /tmp/notes)" 1

LAYOUTFIX_LOG=1 $app >/tmp/app.log 2>&1 &
sleep 12
check "running" "$(pgrep layoutfix >/dev/null && echo yes)" yes
blue=$(import -window root -crop 40x40+984+728 png:- | convert - -fuzz 25% -fill black +opaque '#3878f0' -fill white -opaque '#3878f0' -format '%[fx:int(mean*w*h)]' info:)
check "tray icon" "$([ "$blue" -gt 40 ] && echo shown || echo "none ($blue)")" shown

printf KEEP | xclip -i -selection clipboard
zenity --entry --text=test --entry-text=sghl >/tmp/answer 2>/dev/null & # opens with the text selected
sleep 4
xdotool search --name . >/dev/null 2>&1
xdotool key ctrl+a
xdotool key ctrl+alt+space
sleep 3
check "clipboard restored" "$(timeout 3 xclip -o -selection clipboard)" KEEP
xdotool key Return
sleep 1
check "hotkey fixes selected text" "$(cat /tmp/answer)" سلام

$app >/dev/null 2>&1 &
sleep 10
import -window root /tmp/settings.png
check "second start opens Settings" "$(xdotool search --onlyvisible --name 'LayoutFix Settings' | wc -l)" 1
if [[ $pkg == *.deb ]]; then
  pkill -x layoutfix
  apt-get purge -y -qq layoutfix >/dev/null 2>&1
  check "nothing left after removal" "$(find /usr -ipath '*layoutfix*' | wc -l)" 0
fi
[ -d /out ] && cp /tmp/settings.png "/out/$(. /etc/os-release; echo "$ID$VERSION_ID")-${pkg##*.}.png"
[ $failed = 0 ] || grep -v dbind /tmp/app.log | tail -20
exit $failed
