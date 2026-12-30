#!/bin/sh
# The packaged apps' test VM's job, run by `cargo xtask apps-test` inside the
# minimal Debian that tools/vm/init.sh installs: Folio, Leaflet, PawKey, Wisp and
# the Sound Enhancer, put where the image has them and started by the names
# in its menu, on ferro-wm. Each must open a window, at its own size and at a
# small one, and is pictured. PawKey makes a new vault here.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

# The packages the image gives them (heavy/packages.txt), then the tools.
apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    libwebkitgtk-6.0-4 glib-networking librsvg2-common python3 python3-gi gir1.2-gtk-4.0 gir1.2-webkit-6.0 \
    fonts-dejavu-core \
    xvfb x11-xserver-utils x11-utils x11-apps netpbm xdotool procps dbus dbus-x11 >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
L=/usr/local/lib/ferro-heavy
mkdir -p $L /out /usr/local/share/applications
cp -r /in/folio /in/leaflet /in/pawkey /in/wisp $L/ || fail "copy the apps"
chmod 755 $L/pawkey/pawkey $L/wisp/wisp
for p in ferro-wm ferro-enhancer; do install -m 755 /in/$p /usr/local/bin/$p || fail "install $p"; done
install -m 755 /in/heavy/leaflet /usr/local/bin/leaflet
printf '#!/bin/sh\nexec python3 %s/folio/folio.py "$@"\n' $L >/usr/local/bin/folio
printf '#!/bin/sh\nexec %s/pawkey/pawkey "$@"\n' $L >/usr/local/bin/pawkey
chmod 755 /usr/local/bin/folio /usr/local/bin/pawkey
ldd $L/pawkey/pawkey | grep "not found" && fail "PawKey is missing a library"

export DISPLAY=:1 HOME=/root/test PATH=/usr/local/bin:$PATH LANG=C.UTF-8
mkdir -p $HOME/.config
# This VM's root is a chroot, where WebKit's own sandbox can't be set up.
# Only here: on an installed system it's always on.
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
# (-noreset: or it starts over when xset, its first client, leaves.)
Xvfb :1 -screen 0 1280x800x24 -noreset >/tmp/xvfb.log 2>&1 &
for _ in $(seq 40); do xset q >/dev/null 2>&1 && break; sleep 0.25; done
eval "$(dbus-launch --sh-syntax)"
ferro-wm >/tmp/wm.log 2>&1 &
sleep 2
pgrep -x ferro-wm >/dev/null || { cat /tmp/wm.log; fail "ferro-wm isn't running"; }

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
# start CLASS COMMAND...: WIN is its window, or empty.
start() {
    class=$1; shift
    began=$(date +%s%N)
    "$@" >"/tmp/$class.log" 2>&1 &
    WIN=
    for _ in $(seq 120); do
        WIN=$(xdotool search --onlyvisible --class "$class" 2>/dev/null | tail -n1)
        [ -n "$WIN" ] && break
        sleep 0.25
    done
    echo "$class: window after $((($(date +%s%N) - began) / 1000000)) ms, class $(xprop -id "${WIN:-0}" WM_CLASS 2>/dev/null)"
    check "$class opens" "$([ -n "$WIN" ] && echo yes)" yes
    [ -n "$WIN" ] || tail -n 20 "/tmp/$class.log"
}
small() { xdotool windowsize "$WIN" "$1" "$2"; sleep 2; }
finish() { pkill -f "$1"; sleep 1.5; }

echo "== Folio"
cat >$HOME/notes.md <<'E'
# Shopping

- bread
- **milk**

Some plain writing, with `code` in it.
E
start folio folio $HOME/notes.md
sleep 6
shot 1-folio
small 460 420
shot 2-folio-small
finish folio.py

echo "== Leaflet"
start leaflet leaflet
sleep 6
shot 3-leaflet
small 460 420
shot 4-leaflet-small
finish leaflet.py

echo "== PawKey"
start pawkey pawkey
sleep 3
shot 5-pawkey-new
xdotool windowfocus "$WIN" 2>/dev/null
xdotool type --delay 40 "a test vault 42"
xdotool key Tab
xdotool type --delay 40 "a test vault 42"
xdotool key Return
sleep 6
shot 6-pawkey-vault
check "PawKey made its vault" "$(find $HOME/.local/share/pawkey -name '*.vault' 2>/dev/null | wc -l)" 1
small 330 400
shot 7-pawkey-small
finish pawkey/pawkey
start pawkey pawkey
sleep 3
shot 8-pawkey-locked
finish pawkey/pawkey

echo "== Sound Enhancer"
start ferro-enhancer ferro-enhancer
sleep 2
shot 9-enhancer

finish ferro-enhancer

echo "== Wisp and VidGrab's pop-up"
start wisp $L/wisp/wisp about:blank
sleep 6
# Its first question, answered "Don't use a password".
q=$(xdotool search --onlyvisible --name '^Wisp password$' | head -1)
if [ -n "$q" ]; then
    xdotool windowfocus --sync "$q"
    xdotool key Tab
    xdotool key Tab
    xdotool key space
fi
sleep 4
check "Wisp's first question is answered" "$(xdotool search --onlyvisible --name '^Wisp password$' | wc -l)" 0
WIN=$(xdotool search --onlyvisible --name 'Wisp$' | head -1)
xdotool windowsize "$WIN" 1100 640 windowmove "$WIN" 60 40
sleep 2
shot 10-wisp
# Its windows: the browser's own, and a pop-up while one is open.
wins() { xdotool search --onlyvisible --class wisp 2>/dev/null | wc -l; }
before=$(wins)
# The pop-up's own picture (it isn't in one of the whole screen), and its size.
# (Its button's tooltip is a window of the same kind: the pop-up is the tall
# one.)
floating() { for w in $(xdotool search --onlyvisible --class wisp); do xwininfo -id "$w" 2>/dev/null | awk -v w="$w" '/^ *Width:/ {x=$2} /^ *Height:/ {y=$2} /Override Redirect State: yes/ {print w, x, y}'; done; }
popup() { floating | awk '$3 > 100 {print $1; exit}'; }
popups() { floating | awk '$3 > 100' | wc -l; }
shot_popup() { xwd -id "$(popup)" -silent | xwdtopnm 2>/dev/null | pnmtopng >"/out/$1.png" || echo "screenshot $1 failed"; }
# (xwininfo's place: xdotool's is the frame's width off.)
at() { xwininfo -id "$WIN" | sed -n "s/^ *$1: *//p"; }
X=$(at 'Absolute upper-left X') Y=$(at 'Absolute upper-left Y') WIDTH=$(at Width) HEIGHT=$(at Height)
echo "wisp: at $X,$Y, $WIDTH x $HEIGHT, $before windows"
xdotool mousemove $((X + WIDTH - ${VIDGRAB_X:-62})) $((Y + ${VIDGRAB_Y:-22})) click 1
sleep 3
shot 11-vidgrab-asks
xwd -id "$(xdotool getactivewindow)" -silent | xwdtopnm 2>/dev/null | pnmtopng >/out/11-vidgrab-question.png
# Its helper is asked about first, and nothing else is up meanwhile. Allowed
# (the second button), the pop-up follows by itself and stays.
check "VidGrab's helper is asked about, alone" "$(wins)" $((before + 1))
xdotool key Tab
sleep 0.5
shot 12-vidgrab-allow
xdotool key space
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16; do
    printf '%s ' "$(wins)"
    sleep 0.25
done
echo "windows after allowing it"
shot_popup 13-vidgrab
size=$(xwininfo -id "$(popup)" | sed -n 's/^ *Height: *//p')
echo "the pop-up is $size high"
# (336 is what it opens with before its page is measured.)
check "it's as high as what's in it" "$([ "${size:-0}" -gt 0 ] && [ "$size" -ne 336 ] && echo yes)" yes
check "VidGrab's helper is allowed" "$(python3 -c 'import json, sys; print(len(json.load(open(sys.argv[1]))["allowed_native_helpers"]))' $HOME/.config/wisp/config.json)" 1
check "VidGrab's pop-up opens by itself then, and stays" "$(wins)" $((before + 1))
xdotool key Escape
sleep 1
check "Escape closes it" "$(popups)" 0
xdotool mousemove $((X + WIDTH - ${VIDGRAB_X:-62})) $((Y + ${VIDGRAB_Y:-22})) click 1
sleep 4
shot_popup 14-vidgrab-again
check "one click opens it again" "$(popups)" 1
# Every time, not most times. Each round waits for the pop-up to be there
# (its page can take 2.5 s) before the key, so a miss is the key's.
until_popups() { # COUNT: waits up to 6 s for it
    for _ in $(seq 60); do [ "$(popups)" = "$1" ] && return 0; sleep 0.1; done
    return 1
}
closed=0
for i in 1 2 3 4 5 6 7 8; do
    until_popups 1 || echo "round $i: the pop-up didn't open"
    # At once, a moment later, or when it has settled.
    sleep "0.$((i * 3 % 10))"
    xdotool key Escape; sleep 0.7
    [ "$(popups)" = 0 ] && closed=$((closed + 1))
    echo "round $i: after Escape, floating windows (id, width, height): $(floating | tr '\n' ';')"
    [ "$(popups)" = 0 ] || { xdotool key Escape; until_popups 0; }
    xdotool mousemove $((X + WIDTH - ${VIDGRAB_X:-62})) $((Y + ${VIDGRAB_Y:-22})) click 1
done
check "and Escape closes it each time" "$closed" 8

tar -cf /dev/vda -C /out . || echo "couldn't write the screenshots"
echo "FERRO-BUILD-OK apps test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || for f in /tmp/folio.log /tmp/leaflet.log /tmp/pawkey.log /tmp/ferro-enhancer.log /tmp/wisp.log /tmp/wm.log; do echo "== $f"; tail -n 20 "$f"; done
