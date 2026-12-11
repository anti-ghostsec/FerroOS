#!/bin/sh
# The viewer test VM's job, run by `cargo xtask viewer-test` inside the
# minimal Debian that tools/vm/init.sh installs: the real Image Viewer, in
# its sandbox, on a virtual screen, as an ordinary account. A comic is
# opened, "Remember your page?" answered Yes, pages turned, the viewer
# closed; opened again, it must be at the page it was left at.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    xvfb xauth x11-utils x11-apps netpbm xdotool python3 procps zip >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
install -m 755 /in/ferro-viewer /usr/local/bin/ferro-viewer || fail "install ferro-viewer"
useradd -m -s /bin/sh reader || fail "useradd"
mkdir -p /out
shot() { xwd -display :9 -root -silent | xwdtopnm 2>/dev/null | pnmtopng >"/out/$1.png" || echo "screenshot $1 failed"; }

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}

Xvfb :9 -screen 0 1024x768x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &
export DISPLAY=:9
sleep 2
as_reader() { su reader -s /bin/sh -c "cd; export DISPLAY=:9; $*"; }

# A comic of 8 small pages, made as the reader.
cat >/tmp/make-comic.py <<'EOF'
import struct, zlib, zipfile, sys
def png(shade):
    w, h = 60, 90
    raw = b"".join(b"\0" + bytes([shade, 255 - shade, 128]) * w for _ in range(h))
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for i in range(8):
        z.writestr("page%02d.png" % (i + 1), png(i * 30))
EOF
as_reader "mkdir -p Comics && python3 /tmp/make-comic.py Comics/test.cbz" || fail "make the comic"

title() { xprop -display :9 -id "$1" _NET_WM_NAME 2>/dev/null | sed 's/^[^"]*"//; s/"$//'; }
viewer_window() {
    for _ in $(seq 1 40); do
        w=$(xdotool search --onlyvisible --name "FerroOS Viewer" 2>/dev/null | head -n1)
        [ -n "$w" ] && { echo "$w"; return; }
        sleep 0.25
    done
}
key() { # key WINDOW KEY...
    w=$1
    shift
    DISPLAY=:9 xdotool windowfocus --sync "$w" 2>/dev/null
    for k in "$@"; do
        DISPLAY=:9 xdotool key "$k"
        sleep 0.4
    done
}

# As an earlier viewer left it for many: "remember no", written when the
# wheel turned, with the pointer over the question's No, as the comic
# opened. It's asked again; the wheel over No (or anywhere) answers nothing.
as_reader "mkdir -p .config/ferro/viewer && printf 'remember no\\n' >.config/ferro/viewer/pages"
as_reader "/usr/local/bin/ferro-viewer Comics/test.cbz" >/tmp/viewer1.log 2>&1 &
w=$(viewer_window)
[ -n "$w" ] || { cat /tmp/viewer1.log; fail "no viewer window"; }
sleep 1
echo "first title: $(title "$w")"
check "the desktop can remember its size (its class)" "$(xprop -display :9 -id "$w" WM_CLASS | sed 's/^[^=]*= //')" '"ferro-viewer", "ferro-viewer"'
eval "$(xwininfo -display :9 -id "$w" | awk '/Width:/ { print "ww=" $2 } /Height:/ { print "wh=" $2 }')"
# No's middle (dialog_rect, dialog_buttons in ferro-viewer).
nx=$(((ww - 360) / 2 + 360 - 87 + 37))
ny=$(((wh - 130) / 2 + 130 - 34 + 12))
yx=$((nx - 83))
for at in "$nx $ny" "$yx $ny"; do
    DISPLAY=:9 xdotool mousemove --window "$w" $at
    for b in 5 5 4 5 3 2; do
        DISPLAY=:9 xdotool click "$b"
        sleep 0.2
    done
done
sleep 0.5
check "the wheel over No answers nothing" "$(cat /home/reader/.config/ferro/viewer/pages)" "remember no"
check "and the page isn't turned under the question" "$(title "$w" | grep -o 'page [0-9]* of 8')" "page 1 of 8"
key "$w" y
sleep 0.5
check "Yes, now that it's asked" "$(head -n1 /home/reader/.config/ferro/viewer/pages)" "remember yes"
sleep 0.5
key "$w" Right Right Right
sleep 1
echo "after turning: $(title "$w")"
check "turned to page 4" "$(title "$w" | grep -o 'page [0-9]* of 8')" "page 4 of 8"
echo "== kept:"
cat /home/reader/.config/ferro/viewer/pages 2>&1 | sed 's/^key .*/key (hidden)/'
pkill -x ferro-viewer
sleep 1

# Again: at page 4, with no question.
as_reader "/usr/local/bin/ferro-viewer Comics/test.cbz" >/tmp/viewer2.log 2>&1 &
w=$(viewer_window)
[ -n "$w" ] || { cat /tmp/viewer2.log; fail "no viewer window the second time"; }
sleep 2
echo "second title: $(title "$w")"
check "opened again at page 4" "$(title "$w" | grep -o 'page [0-9]* of 8')" "page 4 of 8"

# Help (F1): the keys, and that pages are kept now; any key closes it,
# Esc too without closing the viewer, and nothing else happens.
key "$w" F1
sleep 0.5
shot help
key "$w" Escape
sleep 0.5
check "Esc closes Help, not the viewer" "$(pgrep -cx ferro-viewer)" 1
key "$w" h
key "$w" Right
sleep 0.5
check "a key closing Help turns no page" "$(title "$w" | grep -o 'page [0-9]* of 8')" "page 4 of 8"
pkill -x ferro-viewer
sleep 1

# The same, closed with Q (the viewer's own way out).
as_reader "/usr/local/bin/ferro-viewer Comics/test.cbz" >/tmp/viewer3.log 2>&1 &
w=$(viewer_window)
sleep 2
key "$w" Right
sleep 1
key "$w" q
sleep 1
as_reader "/usr/local/bin/ferro-viewer Comics/test.cbz" >/tmp/viewer4.log 2>&1 &
w=$(viewer_window)
sleep 2
check "after Q: at page 5" "$(title "$w" | grep -o 'page [0-9]* of 8')" "page 5 of 8"
pkill -x ferro-viewer

tar -cf /dev/vda -C /out . || echo "couldn't write the screenshots"
echo "FERRO-BUILD-OK viewer test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || for f in /tmp/viewer1.log /tmp/viewer2.log /tmp/viewer3.log /tmp/viewer4.log; do
    echo "== $f"
    cat "$f"
done
