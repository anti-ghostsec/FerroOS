#!/bin/sh
# The Snipping Tool test VM's job, run by `cargo xtask snip-test` inside the
# minimal Debian that tools/vm/init.sh installs, on a virtual screen: it must
# keep a box of the screen as a picture, and film one until Stop or Esc, with
# nothing on disk before it's saved.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    xvfb xauth x11-xserver-utils x11-utils x11-apps netpbm xdotool xterm webp procps >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
for p in ferro-wm ferro-snip; do install -m 755 /in/$p /usr/local/bin/$p || fail "install $p"; done
mkdir -p /out
export DISPLAY=:1 HOME=/tmp/home PATH=/usr/local/bin:$PATH
mkdir -p $HOME/Pictures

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
window() { xdotool search --onlyvisible --name "^$1$" 2>/dev/null | tail -n1; }
until_window() { for _ in $(seq 40); do [ -n "$(window "$1")" ] && break; sleep 0.25; done; window "$1"; }
# Files anywhere the tool could write, newer than its start.
written() { find $HOME /tmp /var/tmp /dev/shm -xdev -type f -newer /tmp/start 2>/dev/null | grep -vE '/(snip|wm|xvfb|xterm)\.log$|/\.config/' | sort -u | tr '\n' ' '; }
begin() {
    touch /tmp/start
    sleep 0.1
    ferro-snip 2>>/tmp/snip.log &
    SNIP=$!
    sleep 1.5
}
# drag X Y X2 Y2
drag() { xdotool mousemove "$1" "$2" mousedown 1 sleep 0.2 mousemove $((($1 + $3) / 2)) $((($2 + $4) / 2)) sleep 0.2 mousemove "$3" "$4" sleep 0.2 mouseup 1; }
save_as() {
    xdotool key --clearmodifiers ctrl+a
    xdotool type --delay 20 "$1"
    xdotool key Return
    sleep 1
}
gone() { for _ in $(seq 20); do kill -0 "$1" 2>/dev/null || break; sleep 0.25; done; kill -0 "$1" 2>/dev/null && echo running || echo gone; }

Xvfb :1 -screen 0 1024x768x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &
sleep 3
ferro-wm >/tmp/wm.log 2>&1 &
sleep 3
# Something that moves.
xterm -geometry 40x10+100+100 -T Counting -e sh -c 'i=0; while :; do i=$((i + 1)); echo "line $i"; sleep 0.2; done' >/tmp/xterm.log 2>&1 &
sleep 2

echo "== a picture"
begin
shot 1-picture
drag 100 100 300 250
D=$(until_window "Save Screenshot")
check "it asks where to save" "$([ -n "$D" ] && echo yes)" yes
check "nothing's on disk yet" "$(written)" ""
save_as "$HOME/Pictures/one"
check "it's a PNG of the box" "$(pngtopnm "$HOME/Pictures/one.png" 2>/dev/null | pnmfile | grep -c '20[01] by 15[01]')" 1
check "and the tool's closed" "$(gone $SNIP)" gone

echo "== a recording, stopped with Stop"
begin
xdotool mousemove $((512 - 200 + 296)) $((12 + 20)) click 1
sleep 0.5
shot 2-recording-chosen
drag 100 100 400 300
sleep 3
xdotool mousemove 200 200
sleep 2
shot 3-recording
check "nothing's on disk while it films" "$(written)" ""
# The bar: 330 x 32, below the box and in its middle; Stop at its right end.
xdotool mousemove $((250 - 165 + 290)) $((301 + 6 + 16)) click 1
D=$(until_window "Save Recording")
check "Stop asks where to save" "$([ -n "$D" ] && echo yes)" yes
sleep 0.5
shot 4-save
check "the line round the box is gone" "$(xdotool search --onlyvisible --class '^ferro-snip$' 2>/dev/null | wc -l)" 1
check "still nothing on disk" "$(written)" ""
xdotool key Escape
sleep 0.5
check "Esc doesn't throw it away" "$(window "Save Recording")" "$D"
shot 5-not-saved-yet
save_as "$HOME/Pictures/film"
check "only the recording is written" "$(written)" "$HOME/Pictures/film.webp "
webpinfo "$HOME/Pictures/film.webp" >/tmp/info 2>&1
check "it's a sound WebP" "$(tail -n1 /tmp/info)" "No error detected."
check "of the box" "$(grep -c 'Canvas size 30[01] x 20[01]' /tmp/info)" 1
frames=$(grep -c '^Chunk ANMF' /tmp/info)
echo "$frames frames, $(stat -c %s "$HOME/Pictures/film.webp") bytes"
check "with frames of what moved" "$([ "$frames" -ge 10 ] && echo yes)" yes
length=$(awk '/Duration:/ { ms += $NF } END { print ms }' /tmp/info)
check "about five seconds of it" "$([ "$length" -ge 4500 ] && [ "$length" -le 9000 ] && echo yes || echo "$length")" yes
check "with nothing else in it" "$(grep -cE '^Chunk (EXIF|XMP|ICCP|UNKNOWN)' /tmp/info)" 0
webpmux -get frame 1 "$HOME/Pictures/film.webp" -o /tmp/f1.webp >/dev/null 2>&1 && dwebp /tmp/f1.webp -o /out/6-first-frame.png >/dev/null 2>&1
check "the first frame's a picture" "$([ -s /out/6-first-frame.png ] && echo yes)" yes

echo "== a recording of the whole screen, stopped with Esc"
begin
xdotool key Tab
sleep 0.3
drag 0 100 1023 767
sleep 2
shot 7-large-box
xdotool key Escape
D=$(until_window "Save Recording")
check "Esc stops it" "$([ -n "$D" ] && echo yes)" yes
eval "$(xdotool getwindowgeometry --shell "$D")"
xdotool mousemove --window "$D" $((WIDTH - 50)) 106 click 1
check "Cancel throws it away" "$(gone $SNIP) $(written)" "gone "

echo "== Esc before a box"
begin
xdotool key Escape
check "cancels" "$(gone $SNIP) $(written)" "gone "

echo "== another program's own Esc"
xev -event keyboard >/tmp/xev.log 2>&1 &
sleep 1
xdotool key Escape
sleep 1
check "Esc is given back afterwards" "$([ "$(grep -c 'keysym 0xff1b, Escape' /tmp/xev.log)" -ge 1 ] && echo yes)" yes

tar -cf /dev/vda -C /out . || echo "couldn't write the screenshots"
echo "FERRO-BUILD-OK snip test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || for f in /tmp/snip.log /tmp/wm.log /tmp/info; do echo "== $f"; tail -n 30 "$f"; done
