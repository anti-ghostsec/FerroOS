#!/bin/sh
# The screen test VM's job, run by `cargo xtask screen-test` inside the
# minimal Debian that tools/vm/init.sh installs: a real display server on
# QEMU's graphics card, whose screen really changes its size. Display
# Properties' Screen tab must set a size, ask, go back by itself, keep what's
# answered Keep, and the window manager must set that again at the next logon.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    xserver-xorg-core x11-xserver-utils x11-utils x11-apps netpbm xdotool procps >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
for p in ferro-wm ferro-appearance; do install -m 755 /in/$p /usr/local/bin/$p || fail "install $p"; done
[ -e /dev/dri/card0 ] || fail "no graphics card"
cat >/tmp/x.conf <<'X'
Section "Device"
    Identifier "d"
    Driver "modesetting"
    Option "kmsdev" "/dev/dri/card0"
    Option "AccelMethod" "none"
EndSection
Section "Screen"
    Identifier "s"
    Device "d"
    DefaultDepth 24
EndSection
Section "ServerFlags"
    Option "AutoAddDevices" "false"
EndSection
X
mkdir -p /out
export DISPLAY=:1 HOME=/tmp/home PATH=/usr/local/bin:$PATH
mkdir -p $HOME/.config/ferro
SCREEN=$HOME/.config/ferro/screen.conf
LOOK=$HOME/.config/ferro/appearance.conf

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}
shot() { xwd -root -silent | xwdtopnm 2>/dev/null | pnmtopng >"/out/$1.png" || echo "screenshot $1 failed"; }
size() { xrandr --current | sed -n 's/.*current \([0-9]*\) x \([0-9]*\),.*/\1x\2/p'; }
until_size() { for _ in $(seq 20); do [ "$(size)" = "$1" ] && break; sleep 0.25; done; size; }
logon() {
    Xorg :1 -config /tmp/x.conf -logfile /tmp/xorg.log -nolisten tcp -noreset -sharevts vt1 >/tmp/x.out 2>&1 &
    X=$!
    for _ in $(seq 40); do xrandr >/dev/null 2>&1 && break; sleep 0.25; done
    xrandr >/dev/null 2>&1 || { tail -20 /tmp/x.out /tmp/xorg.log; fail "Xorg"; }
    ferro-wm >/tmp/wm.log 2>&1 &
    WM=$!
    sleep 3
}
logoff() { kill $WM $X; wait $WM $X 2>/dev/null; sleep 1; }
# click X Y: that place in Display Properties.
click() { xdotool mousemove --window "$WIN" "$1" "$2" click 1; sleep 0.5; }
window() { xdotool search --onlyvisible --name "^Display Properties$" 2>/dev/null | tail -n1; }
open() {
    ferro-appearance >/tmp/appearance.log 2>&1 &
    for _ in $(seq 20); do WIN=$(window); [ -n "$WIN" ] && break; sleep 0.25; done
    [ -n "$WIN" ] || fail "Display Properties didn't open"
    sleep 1
    click 400 15
}

logon
xrandr --current | head -n 12
own=$(size)
echo "the screen's own size: $own"
OUTPUT=$(xrandr --current | awk '/ connected/ { print $1; exit }')

echo "== by command"
ferro-appearance --set-screen-size 800x600 || echo "exit $?"
check "a size is set" "$(until_size 800x600)" 800x600
ferro-appearance --set-screen-size "$own" || echo "exit $?"
check "and set back" "$(until_size "$own")" "$own"
ferro-appearance --set-screen-size 10x10 2>/dev/null
check "one too small is refused" "$?/$(size)" "2/$own"

echo "== in the window"
rm -f "$SCREEN"
open
shot 1-screen-tab
click 282 182
click 377 381
sleep 1
changed=$(size)
check "a smaller size is shown" "$([ "$changed" != "$own" ] && echo yes)" yes
shot 2-asking
check "nothing's kept before the answer" "$(cat "$SCREEN" 2>/dev/null)" ""
sleep 16
check "with no answer it goes back" "$(size)" "$own"
click 282 182
click 377 381
sleep 1.5
click 270 235
check "Go back" "$(until_size "$own")" "$own"
click 309 228
click 377 381
sleep 1.5
shot 3-larger
bigger=$(size)
check "everything larger: a smaller desktop" "$([ "${bigger%x*}" -lt "${own%x*}" ] && echo yes)" yes
click 170 235
sleep 1
check "Keep" "$(size)" "$bigger"
echo "kept: $(grep -v '^#' "$SCREEN")"
check "it's written down" "$(grep -c "^$OUTPUT = " "$SCREEN")" 1
xdotool key --window "$WIN" Escape
sleep 1
check "Esc closes the window" "$(window)" ""

echo "== icons and text"
ferro-appearance --set-icon-size 64 --set-text-size 150
sleep 2
shot 4-large-icons
check "the icons' size is kept" "$(sed -n 's/^icon_size *= *//p' "$LOOK")" 64
check "programs are told the text's size" "$(xrdb -query | sed -n 's/^Xft.dpi:[[:space:]]*//p')" 144
ferro-appearance --set-color 0x182026
check "another setting leaves them" "$(grep -cE '^(icon_size *= *64|text_size *= *150)$' "$LOOK")" 2

echo "== the next logon"
logoff
logon
check "the kept size is set again" "$(until_size "$bigger")" "$bigger"
check "and the text's" "$(xrdb -query | sed -n 's/^Xft.dpi:[[:space:]]*//p')" 144
shot 5-next-logon

tar -cf /dev/vda -C /out . || echo "couldn't write the screenshots"
echo "FERRO-BUILD-OK screen test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || for f in /tmp/appearance.log /tmp/wm.log; do echo "== $f"; tail -n 30 "$f"; done
