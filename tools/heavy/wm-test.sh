#!/bin/sh
# The window-manager test VM's job, run by `cargo xtask wm-test` inside the
# minimal Debian that tools/vm/init.sh installs. Starts a virtual screen,
# ferro-wm and two ordinary programs, works the mouse like a person would
# (drag a title bar, press Close, go full screen, go from desktop to
# desktop), and takes a screenshot after each step. The pictures and logs go onto /dev/vda as a tar stream.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

mkdir -p /out

echo "== installing a virtual screen and test programs"
apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    xvfb xterm x11-apps x11-utils x11-xserver-utils xauth xclip xdotool wmctrl netpbm psmisc sudo argon2 file alsa-utils bubblewrap dbus dbus-x11 gnome-keyring libsecret-tools mpv mpv-mpris xdg-dbus-proxy socat dunst libnotify-bin >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
apt-get clean
rm -rf /var/lib/apt/lists/* /tmp/apt.log /var/cache/* 2>/dev/null || true
sync

shot() {
    xwd -root -silent | xwdtopnm 2>/dev/null | pnmtopng > "/out/$1.png" || echo "screenshot $1 failed"
}

cp /in/ferro-wm /in/ferro-files /in/ferro-taskmgr /in/ferro-appearance /tmp/ && chmod +x /tmp/ferro-wm /tmp/ferro-files /tmp/ferro-taskmgr /tmp/ferro-appearance || fail "copy our programs"
mkdir -p /usr/local/bin /usr/bin
cp /tmp/ferro-appearance /tmp/ferro-taskmgr /tmp/ferro-files /tmp/ferro-wm /usr/local/bin/ 2>/dev/null || true
cp /tmp/ferro-appearance /tmp/ferro-taskmgr /tmp/ferro-files /tmp/ferro-wm /usr/bin/ 2>/dev/null || true
Xvfb :1 -screen 0 1024x768x24 >/out/xvfb.log 2>&1 &
sleep 3
export DISPLAY=:1
# This system has no pgrep or pkill (procps): the same from /proc.
# (The kernel keeps a program's name to its first 15 letters.)
pids() {
    n=$(printf %.15s "$1")
    for d in /proc/[0-9]*; do [ "$(cat "$d/comm" 2>/dev/null)" = "$n" ] && echo "${d#/proc/}"; done
    return 0
}
stop() { for p in $(pids "$1"); do kill "$p" 2>/dev/null; done; }
/tmp/ferro-wm >/out/ferro-wm.log 2>&1 &
sleep 2

echo "== two programs"
xterm -geometry 64x12 -T "Command Prompt" -bg "#000000" -fg "#33FF33" -cr "#33FF33" -fa "DejaVu Sans Mono" -fs 10 -e sh -c 'echo "FerroOS Command Prompt (C:\> ferro-cmd)"; sleep 900' &
sleep 3
xclock -geometry 180x180 &
sleep 5
shot 1-two-windows

echo "== drag the clock by its title bar"
# The second window opens at 56,56; its title bar is a few pixels in.
xdotool mousemove 140 68 mousedown 1 mousemove 400 250 mousemove 600 400 mouseup 1
sleep 2
shot 2-clock-moved

echo "== click the terminal: it comes forward"
xdotool mousemove 200 150 click 1
sleep 2
shot 3-terminal-in-front

echo "== full screen, as a game would ask"
wmctrl -r :ACTIVE: -b add,fullscreen
sleep 2
shot 4-fullscreen
wmctrl -r :ACTIVE: -b remove,fullscreen
sleep 2

echo "== close the clock with its Close button"
wmctrl -lG > /out/windows.txt 2>&1
# The clock's frame was dragged so its title bar's grab point is at 600,400:
# the frame starts 84,12 before that and is 188 wide; Close is 14 in from its right.
xdotool mousemove 690 398 click 1
sleep 3
shot 5-clock-closed

echo "== the terminal's taskbar button puts it away, then brings it back"
# The taskbar is the bottom 28 pixels; the first window's button starts at 62.
xdotool mousemove 120 754 click 1
sleep 2
shot 6-minimized
xdotool mousemove 120 754 click 1
sleep 2

echo "== maximize with the title bar button"
# The terminal's frame starts at 32,32; Maximize is the middle caption button.
W=$(wmctrl -lG | awk '/Command Prompt/ { print $5 }')
xdotool mousemove $((32 + W + 8 - 4 - 2 - 16 - 2 - 8)) 45 click 1
sleep 2
shot 7-maximized

echo "== Start menu: open it, point at Programs, see flyout submenu"
xdotool mousemove 28 754 click 1
sleep 2
xdotool mousemove 100 474
sleep 1
shot 8-start-menu
ls /usr/share/applications > /out/applications.txt 2>&1
# A click anywhere else closes it.
xdotool mousemove 600 300 click 1
sleep 1
cat > /usr/share/applications/zz-test-clock.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Zz Test Clock
Exec=xclock -geometry 160x160 %U
EOF
xdotool mousemove 28 754 click 1
sleep 2
xdotool mousemove 100 474
sleep 1
shot 9-start-menu-with-test-clock
N=$(ls /usr/share/applications/*.desktop | wc -l)
echo "$N entries" >> /out/applications.txt
wmctrl -l > /out/windows-before-launch.txt 2>&1
# "Zz Test Clock" sits in the Programs flyout at (268, 545).
xdotool mousemove 268 545 click 1
sleep 4
shot 10-launched-from-start
wmctrl -l > /out/windows-after.txt 2>&1

echo "== the file manager: a folder, then into one of its folders"
mkdir -p /home/ferro/Documents /home/ferro/Pictures
echo hello > /home/ferro/notes.txt
echo hi > /home/ferro/Documents/letter.txt
/tmp/ferro-files /home/ferro >/out/ferro-files.log 2>&1 &
sleep 3
shot 11-file-manager
# Double-click its first icon (Documents): 30,50 inside its window frame (4 left, 20 top).
set -- $(wmctrl -lG | awk '/ferro/ { print $3, $4 }')
xdotool mousemove $(($1 + 4 + 30)) $(($2 + 20 + 50)) click --repeat 2 --delay 120 1
sleep 2
shot 12-file-manager-in-documents
wmctrl -l > /out/windows-file-manager.txt 2>&1

echo "== right click in file manager to show its context menu"
xdotool mousemove $(($1 + 4 + 180)) $(($2 + 20 + 180)) click 3
sleep 2
shot 13-files-context-menu

echo "== right click a place down the left (My Computer, then Recycle Bin)"
xdotool key Escape
sleep 1
xdotool mousemove 120 133 click 3
sleep 2
shot 13b-files-place-menu
xdotool key Escape
sleep 1
xdotool mousemove 120 155 click 3
sleep 2
shot 13c-files-place-menu-2
xdotool key Escape
sleep 1

echo "== a folder added to the side, renamed there"
# Pictures' menu: Open, Open in New Window | Send To, Add to archive... | Add to the side.
xdotool mousemove 359 140 click 3
sleep 1
shot 13e-folder-menu-add-to-side
xdotool mousemove 400 249 click 1
sleep 1
shot 13f-added-to-side
# Documents too: third on the side, under Pictures.
xdotool mousemove 271 140 click 3
sleep 1
xdotool mousemove 312 249 click 1
sleep 1
# Its menu on the side: Open, Open in New Window | Move Up, Rename..., Remove | Properties.
xdotool mousemove 120 177 click 3
sleep 1
shot 13g-added-place-menu
xdotool mousemove 160 238 click 1
sleep 1
shot 13h-moved-up
# Pictures, second now: Open, Open in New Window | Move Up, Rename... Typed over its name.
xdotool mousemove 120 177 click 3
sleep 1
xdotool mousemove 160 258 click 1
sleep 1
shot 13i-rename-on-side
xdotool type Comics
xdotool key Return
sleep 1
shot 13j-renamed-on-side
{ echo "== places.conf"; cat "$HOME/.config/ferro/places.conf"; } >>/out/close-times.txt 2>&1

echo "== the X button: how long until the window has gone"
# close_time TITLE X Y: ms from the click to TITLE gone from the list.
close_time() {
    t0=$(date +%s%N)
    xdotool mousemove "$2" "$3" click 1
    i=0
    while wmctrl -l | grep -qF "$1" && [ $i -lt 200 ]; do
        sleep 0.025
        i=$((i + 1))
    done
    echo $((($(date +%s%N) - t0) / 1000000))
}
ms=$(close_time 'C:\home\ferro' 566 75)
echo "file manager closed in ${ms} ms" | tee -a /out/close-times.txt
shot 13d-files-closed
ms=$(close_time 'Command Prompt' 538 50)
echo "terminal closed in ${ms} ms" | tee -a /out/close-times.txt

echo "== close all windows to show clean desktop, and open desktop context menu"
killall -9 ferro-files xterm xclock 2>/dev/null || true
pkill -9 -f ferro-files 2>/dev/null || true
pkill -9 -f xterm 2>/dev/null || true
pkill -9 -f xclock 2>/dev/null || true
sleep 3
xdotool mousemove 400 350 click 3
sleep 2
shot 14-desktop-context-menu

echo "== dismiss menu, then click desktop icon (Files) to select it"
xdotool mousemove 600 300 click 1
sleep 1
xdotool mousemove 50 45 click 1
sleep 2
shot 15-desktop-files-selected

echo "== click taskbar tray to launch Task Manager"
xdotool mousemove 960 754 click 1
sleep 3
shot 16-task-manager-from-tray

echo "== launch ferro-appearance dialog"
killall -9 ferro-taskmgr 2>/dev/null || true
/tmp/ferro-appearance >/out/appearance.log 2>&1 &
sleep 3
shot 17-display-properties

echo "== a script's Properties: Run as a program, ticked"
killall -9 ferro-appearance 2>/dev/null || true
printf 'echo hello\n' >/tmp/hello.sh && chmod 755 /tmp/hello.sh
install -m 755 /in/ferro-properties /tmp/ferro-properties
/tmp/ferro-properties /tmp/hello.sh >/out/properties.log 2>&1 &
sleep 3
shot 17b-script-properties
killall -9 ferro-properties 2>/dev/null || true

echo "== switch to dark slate theme and dark UI mode"
/tmp/ferro-appearance --set-color 0x182026 --set-theme dark
sleep 2
xterm -geometry 60x12 -T "Command Prompt" -bg "#000000" -fg "#33FF33" -cr "#33FF33" -fa "DejaVu Sans Mono" -fs 10 -e sh -c 'echo "Dark mode active. Desktop: #182026"; sleep 900' &
sleep 2
shot 18-dark-mode-desktop

echo "== a wallpaper from a 4K picture: shown, and what the desktop keeps of it"
# dot X Y: the colour of that point of the screen.
dot() { xwd -root -silent | xwdtopnm 2>/dev/null | pnmcut -left "$1" -top "$2" -width 1 -height 1 | tail -c 3 | od -An -tx1 | tr -d ' \n'; }
wm_kb() { awk '/^RssAnon/ { print $2 }' "/proc/$(pids ferro-wm | head -1)/status"; }
{
    [ "$(dot 700 500)" = 182026 ] && echo "PASS the dark desktop's colour" || echo "FAIL the dark desktop's colour: $(dot 700 500)"
    plain=$(wm_kb)
    ppmmake '#a04020' 3840 2160 | pnmtopng >/tmp/big.png
    /tmp/ferro-appearance --set-wallpaper /tmp/big.png
    sleep 5
    [ "$(dot 700 500)" = a04020 ] && echo "PASS the wallpaper shows" || echo "FAIL the wallpaper shows: $(dot 700 500)"
    kept=$(wm_kb)
    echo "ferro-wm's own memory: $plain kB with a plain colour, $kept kB with the wallpaper"
    # One picture of this 1024x768 screen is 3,072 kB; the 4K one is 32,400.
    [ $((kept - plain)) -lt 8000 ] && echo "PASS only the screen's size is kept" || echo "FAIL only the screen's size is kept: $((kept - plain)) kB more"
    /tmp/ferro-appearance --set-wallpaper "" --set-color 0x182026
    sleep 2
    [ "$(dot 700 500)" = 182026 ] && echo "PASS back to the colour" || echo "FAIL back to the colour: $(dot 700 500)"
} >/out/desktop.txt 2>&1

echo "== desktops (workspaces): the keys, the taskbar's buttons, and pagers (wmctrl)"
# Each check says PASS or FAIL in workspaces.txt.
check() {
    if [ "$2" = "$3" ]; then echo "PASS $1"; else echo "FAIL $1: got '$2', wanted '$3'"; fi >> /out/workspaces.txt
}
current() { wmctrl -d | awk '$2 == "*" { print $1 }'; }
desk_of() { wmctrl -l | awk -v t="$1" 'index($0, t) { print $2 }'; }
shown() { xdotool search --onlyvisible --name "$1" >/dev/null 2>&1 && echo yes || echo no; }
: > /out/workspaces.txt
check "four desktops to start with" "$(wmctrl -d | wc -l)" 4
check "on the first" "$(current)" 0
xterm -geometry 50x8+100+100 -T "Desk One" -e sh -c 'sleep 900' &
sleep 3
check "a new window goes on the desktop shown" "$(desk_of 'Desk One')" 0
xdotool key ctrl+super+Right
sleep 2
check "Ctrl+Win+Right: the next desktop" "$(current)" 1
check "the first desktop's window is put away" "$(shown 'Desk One')" no
shot 19-desktop-2-empty
xterm -geometry 50x8+300+300 -T "Desk Two" -e sh -c 'sleep 900' &
sleep 3
check "opened here: on desktop 2" "$(desk_of 'Desk Two')" 1
shot 20-desktop-2-window
wmctrl -s 0
sleep 2
check "a pager shows desktop 1 again" "$(current)" 0
check "its window is back" "$(shown 'Desk One')" yes
check "desktop 2's window is away" "$(shown 'Desk Two')" no
shot 21-back-on-desktop-1
wmctrl -r "Desk One" -t 2
sleep 2
check "a pager moves a window to desktop 3" "$(desk_of 'Desk One')" 2
check "moved away, it's off this desktop" "$(shown 'Desk One')" no
xdotool key ctrl+super+d
sleep 2
check "Ctrl+Win+D adds a fifth desktop" "$(wmctrl -d | wc -l)" 5
check "and shows it" "$(current)" 4
shot 22-new-desktop
xdotool key ctrl+super+F4
sleep 2
check "Ctrl+Win+F4 closes it" "$(wmctrl -d | wc -l)" 4
check "to the one on its left" "$(current)" 3
# The desktops' buttons sit left of the clock's box (1024 - 215 - 4 = 805):
# 4 x 18 wide plus 4 of border, from 725; desktop 3's is the third.
xdotool mousemove $((727 + 2 * 18 + 9)) 748 click 1
sleep 2
check "clicking desktop 3's button shows it" "$(current)" 2
check "with its window" "$(shown 'Desk One')" yes
shot 23-taskbar-desktop-button
xdotool key ctrl+super+shift+Left
sleep 2
check "Ctrl+Win+Shift+Left takes the window along" "$(current) $(desk_of 'Desk One')" "1 1"
check "still shown, with desktop 2's" "$(shown 'Desk One') $(shown 'Desk Two')" "yes yes"
shot 24-window-taken-along
# (wmctrl's -t -1 means the desktop shown; sticky is EWMH's "on all of them".)
wmctrl -r "Desk One" -b add,sticky
sleep 1
check "sticky: on all desktops" "$(desk_of 'Desk One')" -1
wmctrl -s 0
sleep 2
check "on all desktops: shown on desktop 1 too" "$(shown 'Desk One')" yes
shot 25-on-all-desktops
wmctrl -r "Desk One" -b remove,sticky
sleep 1
check "not sticky: on the desktop shown only" "$(desk_of 'Desk One')" 0
cat /out/workspaces.txt

echo "== a dialog never gets stuck behind its window"
# Two terminals made dialogs, as a program marks its own: one of the window,
# one of that dialog (a folder picker opened from a Settings window).
dcheck() {
    if [ "$2" = "$3" ]; then echo "PASS $1"; else echo "FAIL $1: got '$2', wanted '$3'"; fi >> /out/dialogs.txt
}
: > /out/dialogs.txt
wid() { xdotool search --name "^$1\$" 2>/dev/null | tail -1; }
hex() { printf '0x%x' "$1"; }
# The one having the keyboard, by its title.
front() { xdotool getwindowname "$(xprop -root _NET_ACTIVE_WINDOW | awk '{ print $NF }')" 2>/dev/null; }
# Our three windows from the front one back, in the screen's own order.
stacked() {
    xwininfo -root -tree | awk '/"Dlg (Main|Ask|Pick)"/ { print $3 }' | tr -d '":' | tr '\n' ' '
}
modal() { xprop -id "$1" -f _NET_WM_STATE 32a -set _NET_WM_STATE _NET_WM_STATE_MODAL; }
belongs() { xprop -id "$1" -f WM_TRANSIENT_FOR 32x -set WM_TRANSIENT_FOR "$(hex "$2")"; }
is_modal() { xprop -id "$1" _NET_WM_STATE | grep -c _NET_WM_STATE_MODAL; }
xterm -geometry 80x24+60+60 -T "Dlg Main" -e sh -c 'sleep 900' &
sleep 2
xterm -geometry 40x8+500+400 -T "Dlg Ask" -e sh -c 'sleep 900' &
sleep 2
xterm -geometry 30x6+560+460 -T "Dlg Pick" -e sh -c 'sleep 900' &
sleep 2
M=$(wid "Dlg Main") A=$(wid "Dlg Ask") P=$(wid "Dlg Pick")
modal "$A"; modal "$P"
# Said only after they're shown, as some programs do.
belongs "$A" "$M"; belongs "$P" "$A"
sleep 1
xdotool windowactivate "$M"
sleep 1
dcheck "the window comes up with its dialog, and that one's own, over it" "$(stacked)" "Pick Ask Main "
dcheck "the one to answer has the keyboard" "$(front)" "Dlg Pick"
shot 26-dialogs-in-front
wmctrl -i -r "$(hex "$M")" -b add,fullscreen
sleep 1
dcheck "full screen doesn't cover them" "$(stacked)" "Pick Ask Main "
wmctrl -i -r "$(hex "$M")" -b remove,fullscreen
sleep 1
xdotool key super+d
sleep 1
dcheck "Windows+D puts them all away" "$(shown 'Dlg Main') $(shown 'Dlg Ask') $(shown 'Dlg Pick')" "no no no"
xdotool windowactivate "$M"
sleep 1
dcheck "the window back brings them back" "$(shown 'Dlg Main') $(shown 'Dlg Ask') $(shown 'Dlg Pick')" "yes yes yes"
dcheck "in front of it" "$(stacked)" "Pick Ask Main "
xdotool key super+Down
sleep 1
dcheck "minimizing the dialog takes its window along" "$(shown 'Dlg Main') $(shown 'Dlg Ask') $(shown 'Dlg Pick')" "no no no"
xdotool windowactivate "$M"
sleep 1
dcheck "and it comes back with it, with the keyboard" "$(shown 'Dlg Pick') $(front)" "yes Dlg Pick"
wmctrl -i -r "$(hex "$M")" -t 1
sleep 1
dcheck "to another desktop: they go along" "$(desk_of 'Dlg Main') $(desk_of 'Dlg Ask') $(desk_of 'Dlg Pick')" "1 1 1"
dcheck "and still say they're to be answered first" "$(is_modal "$A") $(is_modal "$P")" "1 1"
wmctrl -s 1
sleep 1
xdotool windowactivate "$M"
sleep 1
dcheck "in front there as well" "$(stacked) $(front)" "Pick Ask Main  Dlg Pick"
xdotool windowkill "$P"
sleep 1
dcheck "closed: the one before it has the keyboard" "$(front)" "Dlg Ask"
xdotool windowkill "$A"
sleep 1
dcheck "and then the window itself" "$(front)" "Dlg Main"
xdotool windowkill "$M"
wmctrl -s 0
sleep 1
cat /out/dialogs.txt

echo "== the gate (ferro-xgate): a program asks before it sees the screen"
# The display itself is :5, its cookie root's; the gate is :7, for the
# test user's programs. This script (root) answers the question on :5.
gcheck() {
    if [ "$2" = "$3" ]; then echo "PASS $1"; else echo "FAIL $1: got '$2', wanted '$3'"; fi >> /out/xgate.txt
}
: > /out/xgate.txt
install -m 755 /in/ferro-xgate /usr/local/bin/ferro-xgate || fail "copy ferro-xgate"
useradd -m gatetest || fail "a test user"
# The lock screen's own account and sudo rule, as harden.sh makes them,
# before the gate starts (it looks for them once).
sed -n '/^id ferro-lock /,/^chmod 0440 \/etc\/sudoers.d\/60-ferro-lock$/p' /in/heavy/harden.sh >/tmp/lock-account.sh
sh /tmp/lock-account.sh >/out/lock-account.log 2>&1 || fail "the lock's account"
xauth -q -f /tmp/x5.auth add :5 . "$(mcookie)" || fail "a cookie"
Xvfb :5 -screen 0 1024x768x24 -auth /tmp/x5.auth -nolisten tcp >/out/xvfb5.log 2>&1 &
sleep 3
real() { DISPLAY=:5 XAUTHORITY=/tmp/x5.auth "$@"; }
shot5() { real xwd -root -silent | xwdtopnm 2>/dev/null | pnmtopng > "/out/$1.png" || echo "screenshot $1 failed"; }
as_user() { su gatetest -s /bin/sh -c "cd; export DISPLAY=:7; $*"; }
/usr/local/bin/ferro-xgate serve --display 7 --upstream 5 --auth /tmp/x5.auth --uid "$(id -u gatetest)" 2>/out/xgate.log &
sleep 1
install -m 755 /in/ferro-wm /usr/local/bin/ferro-wm || fail "install ferro-wm"
as_user /usr/local/bin/ferro-wm >/out/ferro-wm-gated.log 2>&1 &
sleep 3
# (Each of its connections says so; it has more than one.)
gcheck "the window manager is let through as it is" "$(grep -q 'ferro-wm (process [0-9]*) connected, trusted' /out/xgate.log && ! grep -q 'ferro-wm .*looked at' /out/xgate.log && echo yes)" yes
gcheck "and runs" "$(real xprop -root _NET_NUMBER_OF_DESKTOPS | awk '{ print $3 }')" 4
as_user "xterm -geometry 60x10+80+80 -T Private -e sh -c 'echo my bank details; sleep 900'" &
sleep 2
# Its title (often the file that's open) is for the display, not other programs.
pw=$(real xdotool search --name '^Private$' | head -1)
gcheck "the display has its title" "$(real xprop -id "$pw" WM_NAME | grep -c '"Private"')" 1
gcheck "another program reads no title" "$(as_user "xprop -id $pw WM_NAME _NET_WM_NAME" | grep -c Private)" 0
gcheck "nor finds the window by it" "$(as_user "xdotool search --name Private" 2>/dev/null | wc -l)" 0
# The question's window, once it's up; its buttons (inside it): Allow once
# at 62,104, Allow until it quits at 206,104, Don't allow at 408,104.
question() {
    for _ in $(seq 40); do
        w=$(real xdotool search --name '^Screen access$' 2>/dev/null | head -1)
        [ -n "$w" ] && break
        sleep 0.1
    done
    echo "$w"
}
press() { real xdotool mousemove --window "$1" "$2" 104 click 1; }
probe() { grep "^$1:" "$2" | cut -d' ' -f2; }

# The desktop's start (xinitrc) sets the background and the mouse pointer:
# a cursor made from a picture of its own, which mustn't ask.
as_user "timeout 20 xsetroot -solid '#008080' -cursor_name left_ptr"
gcheck "setting the pointer doesn't ask" "$? $(real xdotool search --name '^Screen access$' 2>/dev/null | wc -l)" "0 0"

as_user /usr/local/bin/ferro-xgate probe >/tmp/p1.txt 2>&1 &
w=$(question)
gcheck "a screenshot puts up the question" "$([ -n "$w" ] && echo up)" up
gcheck "on every desktop" "$(real xprop -id "$w" _NET_WM_DESKTOP | awk '{ print $3 }')" 4294967295
# Pressed at once, Allow once does nothing: a click meant for something else mustn't allow it.
press "$w" 62
sleep 1.5
shot5 26-screen-access-question
gcheck "a click in its first second doesn't allow" "$(real xdotool search --name '^Screen access$' | wc -l)" 1
press "$w" 408
sleep 2
gcheck "Don't allow: a black picture" "$(probe getimage /tmp/p1.txt)" black
gcheck "copying the screen: nothing copied" "$(probe copyarea /tmp/p1.txt)" black
gcheck "MIT-SHM: nothing" "$(probe shmgetimage /tmp/p1.txt)" black
gcheck "XTEST (pretend input) hidden" "$(probe xtest /tmp/p1.txt)" hidden
gcheck "RECORD (keylogging) hidden" "$(probe record /tmp/p1.txt)" hidden
gcheck "the question is gone" "$(real xdotool search --name '^Screen access$' | wc -l)" 0

# What's where the question shows, without it (root's programs aren't asked).
DISPLAY=:7 timeout 10 /usr/local/bin/ferro-xgate probe >/tmp/p0.txt 2>&1
as_user /usr/local/bin/ferro-xgate probe >/tmp/p2.txt 2>&1 &
w=$(question)
sleep 1.5
press "$w" 62
sleep 2
gcheck "Allow once: it sees the screen" "$(probe getimage /tmp/p2.txt)" seen
# The question's grey (c0c0c0) where it was would mean the picture has it in.
gcheck "without the question in the picture" "$(probe middle /tmp/p2.txt)" "$(probe middle /tmp/p0.txt)"
gcheck "and may copy it" "$(probe copyarea /tmp/p2.txt)" seen
gcheck "and through MIT-SHM" "$(probe shmgetimage /tmp/p2.txt)" seen

as_user /usr/local/bin/ferro-xgate probe hold >/tmp/p3.txt 2>&1 &
w=$(question)
sleep 1.5
press "$w" 206
sleep 2
gcheck "Allow until it quits: it sees the screen" "$(probe getimage /tmp/p3.txt)" seen
gcheck "the taskbar is told who" "$(real xprop -root _FERRO_SCREEN | sed -n 's/.*= "\(.*\)"/\1/p')" ferro-xgate
shot5 27-screen-in-use-light
sleep 6
gcheck "once it's quit, nobody" "$(real xprop -root _FERRO_SCREEN | sed -n 's/.*= "\(.*\)"/\1/p')" ""

DISPLAY=:7 timeout 10 /usr/local/bin/ferro-xgate probe >/tmp/p4.txt 2>&1
gcheck "root's programs aren't asked" "$(probe getimage /tmp/p4.txt)" seen
# A program lying in wait (a window of one pixel, in the corner) can't
# take the keyboard, the mouse or the focus; nor under the pointer, which a
# window laid over another program's always is: only the program with the
# keyboard, or the window the desktop says is in use, may.
real xdotool mousemove 600 400
as_user "timeout 10 /usr/local/bin/ferro-xgate probe grab" >/tmp/g1.txt 2>&1
gcheck "in the background: no keyboard, mouse or focus" "$(probe keyboard /tmp/g1.txt) $(probe pointer /tmp/g1.txt) $(probe focus /tmp/g1.txt)" "refused refused kept"
real xdotool mousemove 0 0
as_user "timeout 10 /usr/local/bin/ferro-xgate probe grab" >/tmp/g2.txt 2>&1
gcheck "under the pointer: still none" "$(probe keyboard /tmp/g2.txt) $(probe pointer /tmp/g2.txt) $(probe focus /tmp/g2.txt)" "refused refused kept"
real xdotool mousemove 600 400
as_user "xterm -geometry 40x6+500+400 -T Still-works -e sh -c 'sleep 900'" &
sleep 2
gcheck "ordinary programs work through it" "$(real xdotool search --name '^Still-works$' | wc -l)" 1
# What's copied is for the program being used (xclip -o never is).
as_user "printf secret | xclip -selection clipboard" >/dev/null 2>&1 &
sleep 1
gcheck "the display has what's copied" "$(real timeout 5 xclip -o -selection clipboard)" secret
start=$(date +%s)
gcheck "a program in the background gets nothing" "$(as_user "timeout 5 xclip -o -selection clipboard" 2>/dev/null)" ""
gcheck "and isn't kept waiting" "$([ $(($(date +%s) - start)) -lt 4 ] && echo yes)" yes
as_user "printf picked | xclip -selection primary" >/dev/null 2>&1 &
sleep 1
gcheck "the display has the selected text" "$(real timeout 5 xclip -o -selection primary)" picked
gcheck "a program in the background doesn't" "$(as_user "timeout 5 xclip -o -selection primary" 2>/dev/null)" ""
# Which folder a File Manager window shows: the File Manager's only.
real xprop -id "$pw" -f _FERRO_CURRENT_DIR 8u -set _FERRO_CURRENT_DIR /home/gatetest/Taxes
gcheck "a window's folder: the display has it" "$(real xprop -id "$pw" _FERRO_CURRENT_DIR | grep -c Taxes)" 1
gcheck "another program doesn't" "$(as_user "xprop -id $pw _FERRO_CURRENT_DIR" | grep -c Taxes)" 0
shot5 28-through-the-gate
cat /out/xgate.txt

echo "== root's scripts: what a program running as an administrator can't do"
rcheck() {
    # (Also on the console, so a run that stops shows where.)
    if [ "$2" = "$3" ]; then echo "PASS $1"; else echo "FAIL $1: got '$2', wanted '$3'"; fi | tee -a /out/root.txt
}
: > /out/root.txt
mkdir -p /usr/local/sbin /usr/local/lib/ferro-heavy /etc/sudoers.d
install -m 755 /in/heavy/ferro-drive /in/heavy/ferro-vpn /usr/local/sbin/
install -m 755 /in/heavy/check-password /usr/local/lib/ferro-heavy/check-password
# Importing a VPN config leaves /etc/ferro root's alone.
/usr/local/sbin/ferro-vpn import </dev/null >/dev/null 2>&1
rcheck "importing a VPN config: /etc/ferro stays root's" "$(stat -c '%a %U' /etc/ferro)" "755 root"
# Saved by a Windows program (a byte-order mark, CRLF lines): taken, its
# commands left out.
printf '\357\273\277[Interface]\r\nPrivateKey = abc=\r\nPostUp = touch /tmp/pwned\r\n[Peer]\r\nEndpoint = 192.0.2.1:51820\r\nAllowedIPs = 0.0.0.0/0\r\n' >/tmp/win.conf
/usr/local/sbin/ferro-vpn import </tmp/win.conf >/dev/null 2>&1
rcheck "a config saved on Windows is taken, without its commands" "$? $(head -1 /etc/ferro/vpn.conf) $(grep -c PostUp /etc/ferro/vpn.conf) $(grep -c 'state=ready' /run/ferro/vpn-status)" "0 [Interface] 0 1"
rcheck "what isn't a config: refused, saying why" "$(echo hello | /usr/local/sbin/ferro-vpn import 2>&1 >/dev/null | tail -1)" "ferro-vpn: what was given isn't a WireGuard config (no [Interface] section)"
# The VPN on and not working: another config added is tried at once (here,
# with no WireGuard tools, switching on says so; it's still added).
mkdir -p /var/lib/ferro && printf '192.0.2.1 51820\n' >/var/lib/ferro/vpn-on
sed 's/abc=/def=/' /tmp/win.conf | /usr/local/sbin/ferro-vpn import other.conf >/dev/null 2>&1
rcheck "adding a config with the VPN on and not working: tried at once" "$? $(grep -c 'tools aren' /run/ferro/vpn-status) $(cat /var/lib/ferro/vpn-using)" "0 1 02-other"
rm -f /var/lib/ferro/vpn-on

# The drive list: only entries as ferro-drive writes them.
u=12345678-1234-1234-1234-123456789abc
mkdir -p -m 700 /etc/ferro/drive-keys
(umask 277 && head -c 64 /dev/urandom >/etc/ferro/drive-keys/$u.key)
drive() {
    printf '%s\n' "$1" >/etc/ferro/drives && chmod 644 /etc/ferro/drives
    /usr/local/sbin/ferro-drive open $u 2>&1 | sed 's/^ferro-drive: //'
}
rcheck "a drive as it's remembered: let through" "$(drive "$u|ferro-12345678|/Drives/Backup 2")" "that drive isn't plugged in"
rcheck "a made-up name for it: refused" "$(drive "$u|../../dev/sda|/Drives/Backup")" "$u's entry in /etc/ferro/drives has an unexpected name"
rcheck "mounted over a system folder: refused" "$(drive "$u|ferro-12345678|/usr/bin")" "$u's entry in /etc/ferro/drives has an unexpected place"
rcheck "nor through /Drives/..: refused" "$(drive "$u|ferro-12345678|/Drives/../usr")" "$u's entry in /etc/ferro/drives has an unexpected place"
chmod 775 /etc/ferro
rcheck "a list others could change: not trusted" "$(drive "$u|ferro-12345678|/Drives/Backup")" "/etc/ferro isn't root's alone: not trusted"
chmod 755 /etc/ferro

# A duress PIN someone else put there isn't one. (If it were taken for
# one, this machine would switch off here and the test would fail.)
salt=abcdefghijklmnop
h=$(printf %s 1234567890 | argon2 $salt -id -t 1 -m 10 -p 1 -l 32 -r)
echo "argon2id 1 10 $salt $h" >/etc/ferro/duress.hash
chown gatetest /etc/ferro/duress.hash && chmod 600 /etc/ferro/duress.hash
printf 'gatetest\n1234567890\n' | /usr/local/lib/ferro-heavy/check-password >/dev/null 2>&1
rcheck "a duress PIN that isn't root's: nothing erased, still running" "$?" 1
uid=$(id -u gatetest)
rcheck "a wrong answer is counted for that account alone" "$(cat /run/ferro/check-password/$uid.screen.fails 2>/dev/null | cut -d' ' -f1)" 1
# A real duress PIN that is also the account's password: that logs on,
# erasing nothing. (Taken for the PIN, this machine would switch off.)
chown root /etc/ferro/duress.hash
echo 'gatetest:1234567890' | chpasswd
printf 'gatetest\n1234567890\n' | /usr/local/lib/ferro-heavy/check-password >/dev/null 2>&1
rcheck "a duress PIN that is the account's password: logs on, nothing erased" "$?" 0
usermod -p '!' gatetest
rm -f /etc/ferro/duress.hash

# A new install: the microphone and camera off, as the taskbar shows them,
# and the network switch's table put back by a firewall reload (harden.sh's
# lines for it; this VM isn't the built image).
sed -n '/^# A new install starts with the microphone and camera off/,/^chmod 644 \/etc\/systemd\/system\/nftables.service.d\/62-ferro-switches.conf/p' /in/heavy/harden.sh >/tmp/switches.sh
sh /tmp/switches.sh >/tmp/switches.log 2>&1
rcheck "a new install: microphone and camera off, as shown" "$(ls /var/lib/ferro/mic-off /var/lib/ferro/cam-off /var/lib/ferro/switches-kept 2>/dev/null | wc -l) $(grep -c 'ferro-switch-hardware reapply$' /etc/systemd/system/nftables.service.d/62-ferro-switches.conf 2>/dev/null)" "3 3"

# The sudo rules as harden.sh writes them, for an administrator (sudo group).
for f in ferro-tor ferro-switch-hardware ferro-portal ferro-update-hold; do
    printf '#!/bin/sh\necho "$*" >>/tmp/ran\n' >/usr/local/sbin/$f && chmod 755 /usr/local/sbin/$f
done
sed -n '/^cat >\/etc\/sudoers.d\/60-ferro-tor/,/^chmod 0440 \/etc\/sudoers.d\/60-ferro-vpn/p' /in/heavy/harden.sh >/tmp/rules.sh
sh /tmp/rules.sh >/tmp/rules.log 2>&1
rcheck "harden.sh's sudo rules are valid" "$(visudo -c >/dev/null 2>&1 && echo yes)" yes
usermod -aG sudo gatetest
cp /usr/local/sbin/ferro-vpn /tmp/ferro-vpn.real
printf '#!/bin/sh\necho "$*" >>/tmp/ran\n' >/usr/local/sbin/ferro-vpn
ran() {
    rm -f /tmp/ran
    su gatetest -s /bin/sh -c "sudo -n $* </dev/null" >/dev/null 2>&1
    [ -s /tmp/ran ] && echo yes || echo no
}
rcheck "Tor on: no password" "$(ran /usr/local/sbin/ferro-tor on) $(ran /usr/local/sbin/ferro-tor on bridges)" "yes yes"
rcheck "Tor off: asks" "$(ran /usr/local/sbin/ferro-tor off)" no
rcheck "Wi-Fi sign-in page: on asks, off and status don't" "$(ran /usr/local/sbin/ferro-portal on) $(ran /usr/local/sbin/ferro-portal off) $(ran /usr/local/sbin/ferro-portal status)" "no yes yes"
rcheck "holding a part back from updates asks, letting it go doesn't" "$(ran /usr/local/sbin/ferro-update-hold hold wisp) $(ran /usr/local/sbin/ferro-update-hold release wisp)" "no yes"
rcheck "VPN and its kill switch on: no password" "$(ran /usr/local/sbin/ferro-vpn on) $(ran /usr/local/sbin/ferro-vpn killswitch on)" "yes yes"
rcheck "VPN off, kill switch off, another config: ask" "$(ran /usr/local/sbin/ferro-vpn off) $(ran /usr/local/sbin/ferro-vpn killswitch off) $(ran /usr/local/sbin/ferro-vpn import)" "no no no"
rcheck "microphone, camera, network off: no password" "$(ran /usr/local/sbin/ferro-switch-hardware mic off) $(ran /usr/local/sbin/ferro-switch-hardware cam off) $(ran /usr/local/sbin/ferro-switch-hardware net off)" "yes yes yes"
rcheck "back on: asks" "$(ran /usr/local/sbin/ferro-switch-hardware mic on) $(ran /usr/local/sbin/ferro-switch-hardware cam on) $(ran /usr/local/sbin/ferro-switch-hardware net on) $(ran /usr/local/sbin/ferro-switch-hardware apply-all on on on)" "no no no no"

# Tor's `on` (no password) never takes bridges away.
mkdir -p /var/lib/ferro
{ printf 'tor_on() { echo "bridges=$1"; }\nREMEMBER=/var/lib/ferro/tor-on\nset -- "$@"\ncase "$1" in\n'
  sed -n '/^on)$/,/^    ;;$/p' /in/heavy/ferro-tor; printf 'esac\n'; } >/tmp/tor-on.sh
echo 'bridges=1' >/var/lib/ferro/tor-on
rcheck "Tor on, after on with bridges: still bridges" "$(sh /tmp/tor-on.sh on)" "bridges=1"
echo 'bridges=0' >/var/lib/ferro/tor-on
rcheck "Tor on without them, before: as asked" "$(sh /tmp/tor-on.sh on) $(sh /tmp/tor-on.sh on bridges)" "bridges=0 bridges=1"
rm -f /var/lib/ferro/tor-on

# The password box gets what's typed: on its own, and when the network
# menu (which holds the keyboard and mouse while open) asks for it.
install -m 755 /in/ferro-askpass /in/ferro-flyout /usr/local/bin/
echo 'gatetest:Pass-1234' | chpasswd
askpass_up() {
    for _ in $(seq 50); do
        real xdotool search --name '^Run as administrator$' >/dev/null 2>&1 && return 0
        sleep 0.1
    done
    return 1
}
type_password() {
    askpass_up || { echo none; return; }
    sleep 0.5
    real xdotool type --delay 40 'Pass-1234'
    real xdotool key Return
    sleep 2
    stop ferro-askpass
    echo up
}
rm -f /tmp/ran
as_user "SUDO_ASKPASS=/usr/local/bin/ferro-askpass FERRO_ADMIN_FOR='Switching VPN off' sudo -k -A /usr/local/sbin/ferro-vpn off </dev/null" >/dev/null 2>&1 &
rcheck "the password box takes typing" "$(type_password) $(cat /tmp/ran 2>/dev/null)" "up off"
# While the password box has the keyboard, nothing else may take it, even
# under the pointer (where a program could keep a window of one pixel).
as_user "FERRO_ADMIN_FOR='A test' /usr/local/bin/ferro-askpass 'Password:' >/dev/null" >/dev/null 2>&1 &
askpass_up && sleep 1
real xdotool mousemove 0 0
as_user "timeout 10 /usr/local/bin/ferro-xgate probe grab" >/tmp/g3.txt 2>&1
rcheck "the password box up: no keyboard or focus for another" "$(grep '^keyboard:' /tmp/g3.txt | cut -d' ' -f2) $(grep '^focus:' /tmp/g3.txt | cut -d' ' -f2)" "refused kept"
stop ferro-askpass
real xdotool mousemove 600 400
rm -f /tmp/ran
as_user "mkdir -p .config/ferro && printf 'vpn = true\n' >.config/ferro/switches.conf"
as_user "/usr/local/bin/ferro-flyout network 500" >/out/flyout.log 2>&1 &
sleep 2
shot5 29-network-menu
real xdotool mousemove 498 591 click 1
rcheck "switching the VPN off from the network menu: the box takes typing" "$(type_password) $(cat /tmp/ran 2>/dev/null)" "up off"
rcheck "and the menu says it's off" "$(as_user "grep -c 'vpn = false' .config/ferro/switches.conf")" 1
stop ferro-flyout
cp /tmp/ferro-vpn.real /usr/local/sbin/ferro-vpn

# The update cleans up in each person's home as them, not as root: a second
# name (a hard link) for a file of root's there is only unlinked, its
# contents left alone, where root's shred would have overwritten them.
awk '/^# as_owner UID GID COMMAND/ { on = 1 } on { print } on && /^done$/ { exit }' /in/heavy/ferro-update >/tmp/homes.sh
printf 'root only\n' >/etc/ferro-victim && chmod 644 /etc/ferro-victim
home=$(getent passwd gatetest | cut -d: -f6)
rm -f "$home/.desktop.log" && ln /etc/ferro-victim "$home/.desktop.log"
timeout 60 sh /tmp/homes.sh
rcheck "the update in a home: a link to root's file is unlinked, root's file untouched" "$(cat /etc/ferro-victim) $([ -e "$home/.desktop.log" ] && echo there || echo gone)" "root only gone"
as_user "echo opened this >.desktop.log"
timeout 60 sh /tmp/homes.sh
rcheck "and the person's own old log still goes" "$([ -e "$home/.desktop.log" ] && echo there || echo gone)" gone

# Microphone off ends a recording already going (opened before the switch,
# it would go on: a device's mode only matters when it's opened).
cp /in/heavy/ferro-switch-hardware /tmp/ferro-switch-hardware
if modprobe snd-dummy 2>/dev/null && [ -e /dev/snd/pcmC0D0c ]; then
    arecord -q -D hw:0,0 -f S16_LE -r 48000 -d 60 /dev/null 2>/dev/null &
    rec=$!
    sleep 1
    rcheck "a recording is going" "$(kill -0 $rec 2>/dev/null && echo going)" going
    timeout 30 sh /tmp/ferro-switch-hardware mic off >/tmp/mic.log 2>&1
    sleep 0.5
    rcheck "microphone off: the recording is ended, and said so" "$(kill -0 $rec 2>/dev/null && echo going || echo ended) $(grep -c 'ending arecord' /tmp/mic.log)" "ended 1"
    timeout 30 sh /tmp/ferro-switch-hardware mic on >/dev/null 2>&1
else
    echo "SKIP microphone off ends a recording: no snd-dummy in this kernel" >>/out/root.txt
fi

# The logon screen (root) shows only a picture in its own folder, decoded
# by a process of its own as nobody.
install -m 755 /in/ferro-logon /usr/local/bin/ferro-logon
mkdir -p /etc/ferro/logon
ppmmake '#ff0000' 64 48 | pnmtopng >/etc/ferro/logon/wallpaper.png
rcheck "a picture decodes in its own process" "$(timeout 20 /usr/local/bin/ferro-logon --picture </etc/ferro/logon/wallpaper.png | head -c 8 | od -An -tu4 | tr -s ' ')" " 64 48"
rcheck "what isn't a picture: nothing" "$(timeout 20 /usr/local/bin/ferro-logon --picture </etc/passwd | wc -c) $?" "0 0"
logon_shot() {
    # (Its own output away from this one's: a $(...) waits for all of it.
    # Each step has a time limit, and what it says goes to the console.)
    real timeout 12 /usr/local/bin/ferro-logon /bin/false /tmp/logon-name >/dev/null 2>/tmp/logon.log </dev/null &
    sleep 4
    real timeout 10 xwd -root -silent >/tmp/logon.xwd 2>/dev/null </dev/null || echo "xwd: $?" >&2
    xwdtopnm </tmp/logon.xwd 2>/dev/null | pnmtopng >"/out/$1.png" 2>/dev/null
    xwdtopnm </tmp/logon.xwd 2>/dev/null | pnmcut 2 2 1 1 | pnmnoraw | tail -1 | tr -s ' ' | sed 's/^ //; s/ $//'
    stop ferro-logon
    sleep 1
    sed 's/^/ferro-logon: /' /tmp/logon.log >&2
}
printf 'desktop_color = 0x008080\nlogon_wallpaper = /etc/ferro/logon/wallpaper.png\n' >/etc/ferro/logon/appearance.conf
rcheck "the logon screen shows its own folder's picture" "$(logon_shot 29a-logon-picture)" "255 0 0"
cp /etc/ferro/logon/wallpaper.png /etc/ferro-elsewhere.png
printf 'desktop_color = 0x008080\nlogon_wallpaper = /etc/ferro-elsewhere.png\n' >/etc/ferro/logon/appearance.conf
rcheck "but not one named elsewhere" "$(logon_shot 29b-logon-elsewhere)" "0 128 128"
ln -sf /etc/ferro-elsewhere.png /etc/ferro/logon/wallpaper.png
printf 'desktop_color = 0x008080\nlogon_wallpaper = /etc/ferro/logon/wallpaper.png\n' >/etc/ferro/logon/appearance.conf
rcheck "nor a link put in its folder" "$(logon_shot 29c-logon-link)" "0 128 128"
rm -f /etc/ferro/logon/wallpaper.png /etc/ferro/logon/appearance.conf /etc/ferro-elsewhere.png
rmdir /etc/ferro/logon 2>/dev/null

# An update puts right a PC where /etc/ferro was opened to the sudo group.
awk '/^# \/etc\/ferro: root.s alone again/ { on = 1 } on { print } on && /^fi$/ { exit }' /in/heavy/ferro-update >/tmp/repair.sh
chgrp sudo /etc/ferro && chmod 775 /etc/ferro
printf 'desktop_color = 0x123456\n' >/etc/ferro/appearance.conf && chown gatetest /etc/ferro/appearance.conf
printf 'x\n' >/etc/ferro/planted && chown gatetest /etc/ferro/planted && chmod 666 /etc/ferro/planted
ln -sf /etc/passwd /etc/ferro/link
sh /tmp/repair.sh
rcheck "the update: /etc/ferro root's again" "$(stat -c '%a %U:%G' /etc/ferro)" "755 root:root"
rcheck "the logon screen's look kept, in its own folder" "$(cat /etc/ferro/logon/appearance.conf) $(stat -c '%a %G' /etc/ferro/logon)" "desktop_color = 0x123456 2775 sudo"
rcheck "and gone from /etc/ferro" "$([ -e /etc/ferro/appearance.conf ] && echo there || echo gone)" gone
rcheck "what someone else put there: root's, unwritable" "$(stat -c '%a %U' /etc/ferro/planted)" "644 root"
rcheck "a link in it isn't followed" "$(stat -c '%a %U' /etc/passwd)" "644 root"
rm -f /etc/ferro/logon/appearance.conf
ln -sf /etc/shadow /etc/ferro/appearance.conf
sh /tmp/repair.sh
rcheck "a logon look that's a link to root's: not copied" "$(cat /etc/ferro/logon/appearance.conf 2>/dev/null | grep -c root)" 0

# USB Kill: the service, watching made-up ports (the VM has no USB to plug
# in), set only to note what sets it off.
install -m 755 /in/ferro-usbkill /usr/local/sbin/ || fail "install ferro-usbkill"
U=/usr/local/sbin/ferro-usbkill
F=/tmp/fakebus
plug() { d=$F/usb/devices/$1; mkdir -p $d && echo $2 >$d/idVendor && echo $3 >$d/idProduct && echo $4 >$d/devnum && echo "Test $1" >$d/product; }
unplug() { rm -rf $F/usb/devices/$1; }
why() { cut -d' ' -f4- /run/ferro/usbkill-last 2>/dev/null; }
quiet() { rm -f /run/ferro/usbkill-last; }
printf 'enabled = maybe\n' >/tmp/bad.conf
$U apply /tmp/bad.conf >/dev/null 2>&1
rcheck "usbkill: rules that make no sense aren't taken" "$? $([ -e /etc/ferro/usbkill.conf ] && echo there || echo none)" "1 none"
plug 1-1 1c4f 0002 2
pcicard() { d=$F/pci/devices/$1; mkdir -p $d && echo 0x8086 >$d/vendor && echo $2 >$d/device && echo $3 >$d/class && { [ -z "${4:-}" ] || echo removable >$d/removable; }; }
pcicard 0000:00:14.0 0xa36d 0x0c0330
printf 'enabled = true\naction = note\ninterval_ms = 100\nallow = 1c4f:0002\nallow = 0951:1666\ntether = 0781:5583 serial=T1\nallow = tb:0002:0009 serial=D1\n' >/tmp/u.conf
# With root's umask on FerroOS (077), as when Settings saves through sudo.
(umask 077; $U apply /tmp/u.conf)
rcheck "usbkill: rules saved, root's, readable" "$(stat -c '%a %U' /etc/ferro/usbkill.conf)" "644 root"
rcheck "usbkill: says it's on" "$($U status)" on
rcheck "usbkill: says it's on to someone not root (as Settings reads it)" "$(su gatetest -s /bin/sh -c "$U status")" on
quiet
(umask 077; FERRO_USBKILL_SYS=$F exec $U watch 2>/out/usbkill.log) &
UK=$!
sleep 1
plug 1-2 0781 5583 3
echo T1 >$F/usb/devices/1-2/serial
plug 1-5 0951 1666 6
sleep 1
rcheck "usbkill: allowed devices plugged in: nothing" "$(why)" ""
unplug 1-5
sleep 1
plug 1-5 0951 1666 7
sleep 1
unplug 1-1
sleep 1
plug 1-1 1c4f 0002 8
sleep 1
rcheck "usbkill: allowed devices taken out and put back: nothing" "$(why)" ""
plug 1-3 dead beef 4
sleep 1
rcheck "usbkill: one not allowed, plugged in: set off" "$(why)" "plugged in: Test 1-3 (dead:beef): only noted (testing)"
rcheck "usbkill: what set it off, readable by Settings" "$(stat -c %a /run/ferro/usbkill-last)" 644
quiet
unplug 1-3
sleep 1
rcheck "usbkill: and taken out: set off" "$(why)" "taken out: Test 1-3 (dead:beef): only noted (testing)"
quiet
unplug 1-2
sleep 1
rcheck "usbkill: the tether taken out: set off" "$(why)" "tether taken out: Test 1-2 (0781:5583 serial=T1): only noted (testing)"
quiet
mkdir -p $F/thunderbolt/devices/0-1 && echo 0x1 >$F/thunderbolt/devices/0-1/vendor && echo 0x8 >$F/thunderbolt/devices/0-1/device && echo Dock >$F/thunderbolt/devices/0-1/device_name
sleep 1
rcheck "usbkill: a Thunderbolt device: set off" "$(why)" "plugged in: Dock (tb:0001:0008): only noted (testing)"
quiet
mkdir -p $F/firewire/devices/fw1 && echo 0xa0b0 >$F/firewire/devices/fw1/vendor && echo 0x1 >$F/firewire/devices/fw1/model && echo Audio >$F/firewire/devices/fw1/model_name
sleep 1
rcheck "usbkill: a FireWire device: set off" "$(why)" "plugged in: Audio (fw:00a0b0:000001): only noted (testing)"
quiet
# An allowed Thunderbolt dock, and the PCIe devices it brings: nothing.
mkdir -p $F/thunderbolt/devices/0-3 && echo 0x2 >$F/thunderbolt/devices/0-3/vendor && echo 0x9 >$F/thunderbolt/devices/0-3/device && echo D1 >$F/thunderbolt/devices/0-3/unique_id
sleep 1
pcicard 0000:07:00.0 0x15ec 0x020000 external
sleep 1
rm -rf $F/pci/devices/0000:07:00.0 $F/thunderbolt/devices/0-3
sleep 1
rcheck "usbkill: an allowed dock and its PCIe devices, in and out: nothing" "$(why)" ""
# A card in a hot-swap bay, or PCIe from outside with no allowed dock: set off.
pcicard 0000:05:00.0 0x15ec 0x020000
sleep 1
rcheck "usbkill: a PCI device added: set off" "$(why)" "plugged in: PCI network controller (pci:8086:15ec): only noted (testing)"
quiet
pcicard 0000:08:00.0 0x15ed 0x0c0330 external
sleep 1
rcheck "usbkill: PCIe from outside, no allowed dock: set off" "$(why)" "plugged in: PCI USB controller (pci:8086:15ed): only noted (testing)"
quiet
rm -rf $F/pci/devices/0000:00:14.0
sleep 1
rcheck "usbkill: the computer's own PCI device gone: set off" "$(why)" "taken out: PCI USB controller (pci:8086:a36d): only noted (testing)"
quiet
# Someone allowing their own device while it's on: the change itself sets it off.
printf 'enabled = true\naction = note\ninterval_ms = 100\nallow = dead:beef\n' >/tmp/u.conf
$U apply /tmp/u.conf
sleep 1
rcheck "usbkill: the rules changed while on: set off" "$(why)" "the rules were changed while it was on: only noted (testing)"
quiet
# (So is the file changed by hand, its date put back.)
cp -p /etc/ferro/usbkill.conf /tmp/kept.conf
echo 'allow = beef:dead' >>/etc/ferro/usbkill.conf
touch -r /tmp/kept.conf /etc/ferro/usbkill.conf
sleep 1
rcheck "usbkill: changed by hand, its date put back: set off" "$(why)" "the rules were changed while it was on: only noted (testing)"
quiet
# Only while the screen is locked.
printf 'enabled = true\nwhen = locked\naction = note\ninterval_ms = 100\n' >/tmp/u.conf
$U apply /tmp/u.conf
rm -f /run/ferro/usb-locked
sleep 2
quiet
plug 1-4 dead beef 5
sleep 1
rcheck "usbkill: only while locked, not locked: nothing" "$(why)" ""
mkdir -p /run/ferro && : >/run/ferro/usb-locked
sleep 2
unplug 1-4
sleep 1
rcheck "usbkill: locked: set off" "$(why)" "taken out: Test 1-4 (dead:beef): only noted (testing)"
quiet
# Stopped while it's watching (not shutting down): set off.
kill $UK
sleep 1
rcheck "usbkill: the service stopped while on: set off" "$(why)" "the service was stopped while it was on: only noted (testing)"
rm -f /run/ferro/usb-locked /run/ferro/usbkill-last /etc/ferro/usbkill.conf
cat /out/root.txt

echo "== Add Programs and the progress window: questions as dialogs, the password in the box"
pcheck() {
    if [ "$2" = "$3" ]; then echo "PASS $1"; else echo "FAIL $1: got '$2', wanted '$3'"; fi >> /out/programs.txt
}
: > /out/programs.txt
install -m 755 /in/ferro-programs /usr/local/bin/
install -m 755 /in/heavy/ferro-heavy /in/heavy/ferro-installer /in/heavy/ferro-uninstall /usr/local/bin/
# up TITLE: waits for a window called that (up to 20 s); "up" or "none".
up() {
    for _ in $(seq 100); do
        real xdotool search --name "^$1\$" >/dev/null 2>&1 && { echo up; return; }
        sleep 0.2
    done
    echo none
}
gone() {
    for _ in $(seq 50); do
        real xdotool search --name "^$1\$" >/dev/null 2>&1 || { echo gone; return; }
        sleep 0.2
    done
    echo there
}
# Types the password whenever the box asks, until FILE is there (or
# SECONDS pass); how many times it asked is added up in /tmp/asked.
passwords_until() {
    end=$(($(date +%s) + $2))
    while [ "$(date +%s)" -lt "$end" ] && [ ! -e "$1" ]; do
        if real xdotool search --name '^Run as administrator$' >/dev/null 2>&1; then
            echo x >>/tmp/asked
            sleep 0.5
            real xdotool type --delay 40 'Pass-1234'
            real xdotool key Return
            sleep 1.5
        fi
        sleep 0.3
    done
}
key() { sleep 0.8; real xdotool key "$@"; }

as_user /usr/local/bin/ferro-programs >/out/add-programs.log 2>&1 &
pcheck "Add Programs opens a window" "$(up 'Add Programs')" up
sleep 1
key Down Down Down
sleep 1
shot5 30-add-programs
key Escape
pcheck "Escape closes it" "$(gone 'Add Programs')" gone

# A taskbar button or shortcut from when Add Programs was a list in a
# terminal: the window opens, with no terminal behind it.
install -m 755 /in/heavy/ferro-terminal /usr/local/bin/ferro-terminal
terms_before=$(pids xterm | wc -l)
as_user "/usr/local/bin/ferro-terminal -e ferro-heavy menu" >>/out/add-programs.log 2>&1 &
pcheck "the old Add Programs command opens the window" "$(up 'Add Programs')" up
pcheck "and no terminal" "$(($(pids xterm | wc -l) + $(pids lxterminal | wc -l) - terms_before))" 0
key Escape
pcheck "which Escape closes" "$(gone 'Add Programs')" gone

# Each kind of question, answered from the keyboard.
cat >/tmp/asks.sh <<'ASK'
#!/bin/sh
echo "@ferro step Asking each kind of question"
echo "@ferro yesno Go on?"; read -r a; echo "yesno=$a" >/tmp/asks.out
echo "@ferro choose Which one?|One|Two|Three"; read -r a; echo "choose=$a" >>/tmp/asks.out
echo "@ferro text Name for it?|Suggested"; read -r a; echo "text=$a" >>/tmp/asks.out
echo "@ferro secret A password?"; read -r a; echo "secret=$a" >>/tmp/asks.out
echo "@ferro done Everything was asked."
ASK
chmod 755 /tmp/asks.sh
rm -f /tmp/asks.out
as_user "/usr/local/bin/ferro-programs --run Questions -- /tmp/asks.sh" >/out/run-asks.log 2>&1 &
pcheck "the progress window opens" "$(up Questions)" up
sleep 1
key y
sleep 1
key Down Down
sleep 1
shot5 31-progress-choose
key Return
key ctrl+a
real xdotool type --delay 40 'Typed'
key Return
sleep 1
real xdotool type --delay 40 's3cret'
sleep 1
shot5 32-progress-secret
key Return
sleep 2
shot5 33-progress-done
pcheck "Yes, the second choice down, a name, a secret" "$(tr '\n' ' ' </tmp/asks.out 2>/dev/null)" "yesno=y choose=3 text==Typed secret==s3cret "
key Return
pcheck "Enter closes it once it's finished" "$(gone Questions)" gone

# --root: the password box, then the program as root.
rm -f /tmp/rootrun
as_user "/usr/local/bin/ferro-programs --run 'As root' --root -- /bin/sh -c 'id -u >/tmp/rootrun; echo \"@ferro done Ran as root.\"'" >/out/run-root.log 2>&1 &
passwords_until /tmp/rootrun 20
pcheck "--root asks for the password, then runs as root" "$(cat /tmp/rootrun 2>/dev/null)" 0
sleep 1
shot5 34-progress-root-done
real xdotool search --name '^As root$' windowkill 2>/dev/null

# A real install: ferro-heavy in the window, apt's progress in the bar.
as_user "/usr/local/bin/ferro-programs --run 'Installing hello' --root -- /usr/local/bin/ferro-heavy --gui install hello" >/out/run-heavy.log 2>&1 &
passwords_until /usr/bin/hello 25
for _ in $(seq 150); do [ -x /usr/bin/hello ] && break; sleep 1; done
sleep 3
shot5 35-heavy-install-done
pcheck "Add Programs' install, in the window: the package is in" "$([ -x /usr/bin/hello ] && echo in)" in
real xdotool search --name '^Installing hello$' windowkill 2>/dev/null

# The installer: a program in a tarball, from the window, into C:\Programs.
# (It says which version it is and what its two settings files say, as it sees them.)
as_user "mkdir -p src/mygame-1.0/bin && printf '#!/bin/sh\necho \"1.0 \$(cat config.json) \$(cat settings.ini)\"\n' >src/mygame-1.0/bin/mygame && chmod 755 src/mygame-1.0/bin/mygame && echo old >src/mygame-1.0/config.json && echo old >src/mygame-1.0/settings.ini && tar -czf mygame-1.0.tar.gz -C src mygame-1.0"
# (What it says is kept, and when it's finished, /tmp/installed.)
rm -f /tmp/installed /tmp/asked
as_user "/usr/local/bin/ferro-programs --run 'Install a program' -- /bin/sh -c '/usr/local/bin/ferro-installer /home/gatetest/mygame-1.0.tar.gz 2>&1 | tee /tmp/installer.txt; touch /tmp/installed'" >/out/run-installer.log 2>&1 &
pcheck "the installer's window" "$(up 'Install a program')" up
key Return
sleep 1
shot5 36-installer-name
key Return
key Return
passwords_until /tmp/installed 60
sleep 2
shot5 37-installer-done
cp /tmp/installer.txt /out/installer.txt 2>/dev/null
pcheck "the password is asked for once" "$(wc -l </tmp/asked 2>/dev/null | tr -d ' ')" 1
pcheck "installed into C:\\Programs, with its record and entry" "$([ -d /Programs/mygame-1.0 ] && [ -f /var/lib/ferro/programs/mygame-1-0.conf ] && [ -f /usr/local/share/applications/ferro-prog-mygame-1-0.desktop ] && echo yes)" yes
real xdotool search --name '^Install a program$' windowkill 2>/dev/null

# Installed again, a newer version: updated where it is, keeping what was
# saved. It's run once first, and one of its settings changed.
P=/usr/local/lib/ferro-programs/mygame-1-0
as_user "$P" >/dev/null 2>&1
as_user "echo mine >.local/share/ferro-programs/mygame-1-0/files/settings.ini"
L=/home/gatetest/.local/share/ferro-programs/mygame-1-0/files
pcheck "a program's settings files are copied into this account's layer" "$(cat $L/config.json $L/settings.ini | tr '\n' ' ')" "old mine "
# As if it had built itself where it's installed: its own program, in the layer.
as_user "printf '#!/bin/sh\necho built-1.0\n' >$L/bin/mygame && chmod 755 $L/bin/mygame"
as_user "mkdir -p src/mygame-1.1/bin && printf '#!/bin/sh\necho \"1.1 \$(cat config.json) \$(cat settings.ini)\"\n' >src/mygame-1.1/bin/mygame && chmod 755 src/mygame-1.1/bin/mygame && echo new >src/mygame-1.1/config.json && echo new >src/mygame-1.1/settings.ini && tar -czf mygame-1.1.tar.gz -C src mygame-1.1"
shortcuts=$(ls /home/gatetest/Desktop | wc -l)
rm -f /tmp/installed /tmp/asked
as_user "/usr/local/bin/ferro-programs --run 'Install a program' -- /bin/sh -c '/usr/local/bin/ferro-installer /home/gatetest/mygame-1.1.tar.gz 2>&1 | tee /tmp/installer.txt; touch /tmp/installed'" >/out/run-update.log 2>&1 &
pcheck "the installer's window, for the newer version" "$(up 'Install a program')" up
key Return
sleep 1
shot5 37b-installer-update
key Return
passwords_until /tmp/installed 60
sleep 2
cp /tmp/installer.txt /out/installer-update.txt 2>/dev/null
pcheck "the newer version updates the one installed (no second program)" "$(ls /var/lib/ferro/programs | grep -c '^mygame')" 2
pcheck "updated: the new version runs" "$(as_user "$P" 2>&1 | cut -d' ' -f1)" 1.1
pcheck "updated: the settings file nobody changed is the new one, the one this account changed is kept" "$(cat $L/config.json $L/settings.ini | tr '\n' ' ')" "new mine "
pcheck "updated: the one it built before is moved aside, not deleted" "$(cat ${L%/files}/before-update-*/bin/mygame 2>/dev/null | tail -n 1)" "echo built-1.0"
pcheck "updated: no second desktop shortcut" "$(ls /home/gatetest/Desktop | wc -l)" "$shortcuts"
real xdotool search --name '^Install a program$' windowkill 2>/dev/null

# And Uninstall, from the window.
rm -f /tmp/uninstalled /tmp/asked
as_user "/usr/local/bin/ferro-programs --run Uninstall -- /bin/sh -c '/usr/local/bin/ferro-uninstall /usr/local/share/applications/ferro-prog-mygame-1-0.desktop 2>&1 | tee /tmp/uninstaller.txt; touch /tmp/uninstalled'" >/out/run-uninstall.log 2>&1 &
pcheck "Uninstall's window" "$(up Uninstall)" up
key y
passwords_until /tmp/uninstalled 60
sleep 2
cp /tmp/uninstaller.txt /out/uninstaller.txt 2>/dev/null
shot5 38-uninstall-done
pcheck "uninstalled: its folder and record gone" "$([ ! -e /Programs/mygame-1.0 ] && [ ! -e /var/lib/ferro/programs/mygame-1-0.conf ] && echo yes)" yes
real xdotool search --name '^Uninstall$' windowkill 2>/dev/null

# Settings > USB Kill: its window, with what's plugged in.
install -m 755 /in/ferro-settings /usr/local/bin/
as_user "/usr/local/bin/ferro-settings --usbkill" >/out/usbkill-window.log 2>&1 &
pcheck "USB Kill's window" "$(up 'USB Kill')" up
sleep 1
shot5 38b-usbkill
real xdotool search --name '^USB Kill$' windowkill 2>/dev/null

# The Control Panel, with the version on it, and its Info page.
mkdir -p /usr/local/share/ferro && echo v9.9.9 >/usr/local/share/ferro/release
as_user "/usr/local/bin/ferro-settings" >/out/control-panel.log 2>&1 &
pcheck "the Control Panel" "$(up 'Control Panel')" up
sleep 1
shot5 38d-control-panel
real xdotool search --name '^Control Panel$' windowkill 2>/dev/null
as_user "/usr/local/bin/ferro-settings --info" >/out/info-window.log 2>&1 &
pcheck "the Info page" "$(up Info)" up
sleep 1
shot5 38e-info
real xdotool search --name '^Info$' windowkill 2>/dev/null

# Network > VPN & Tor: the list of configs, the one in use marked.
install -m 755 /in/ferro-network /usr/local/bin/
mkdir -p -m 755 /etc/ferro/vpn.d /var/lib/ferro
for c in 01-home-server 02-mullvad-se 03-mullvad-nl; do printf '[Interface]\n' >/etc/ferro/vpn.d/$c.conf; chmod 600 /etc/ferro/vpn.d/$c.conf; done
echo 02-mullvad-se >/var/lib/ferro/vpn-using && chmod 644 /var/lib/ferro/vpn-using
as_user "/usr/local/bin/ferro-network" >/out/network-window.log 2>&1 &
pcheck "the Network window" "$(up 'Network & Internet Properties')" up
nw=$(real xdotool search --name '^Network & Internet Properties$' | head -1)
real xdotool mousemove --window "$nw" 270 16 click 1 2>/dev/null
sleep 1
real xdotool mousemove --window "$nw" 60 124 click 1 2>/dev/null
sleep 1
shot5 38c-network-vpn
real xdotool search --name '^Network & Internet Properties$' windowkill 2>/dev/null
rm -rf /etc/ferro/vpn.d /var/lib/ferro/vpn-using

# A script: Run as a program ticked in Properties, then double-clicked in
# File Explorer, runs (in a Command Prompt window).
install -m 755 /in/ferro-properties /usr/local/bin/ferro-properties
as_user "rm -rf Scripts script-ran; mkdir -p Scripts && printf 'echo ran >\"\$HOME/script-ran\"\n' >Scripts/hello.sh && chmod 644 Scripts/hello.sh"
as_user "/usr/local/bin/ferro-properties Scripts/hello.sh" >/out/script-properties.log 2>&1 &
pcheck "a script's Properties" "$(up 'hello.sh Properties')" up
pw=$(real xdotool search --name '^hello.sh Properties$' | head -1)
real xdotool mousemove --window "$pw" 101 370 click 1 2>/dev/null
sleep 1
real xdotool mousemove --window "$pw" 170 440 click 1 2>/dev/null
pcheck "Run as a program ticked, OK: it's marked" "$(gone 'hello.sh Properties') $(stat -c %a /home/gatetest/Scripts/hello.sh)" "gone 755"
# As a logon has it: /usr/local/bin on the PATH.
LP="PATH=/usr/local/bin:/usr/bin:/bin"
as_user "$LP /usr/local/bin/ferro-files /home/gatetest/Scripts" >/out/script-files.log 2>&1 &
# Its title is the folder as File Explorer shows it (C:\...\Scripts).
fw=""
for _ in $(seq 100); do fw=$(real xdotool search --name 'Scripts$' 2>/dev/null | head -1); [ -n "$fw" ] && break; sleep 0.2; done
pcheck "File Explorer, in Scripts" "$([ -n "$fw" ] && echo up)" up
sleep 1
# Its first icon, from the corner of what's inside the window's frame (right
# of the folder tree), wherever the window opens.
icon="210 51"
real xdotool windowactivate --sync "$fw" 2>/dev/null
real xdotool mousemove --window "$fw" $icon click --repeat 2 --delay 120 1 2>/dev/null
sleep 0.5
shot5 38c2-script-clicked
ran=none
for _ in $(seq 60); do [ -e /home/gatetest/script-ran ] && { ran=ran; break; }; sleep 0.5; done
pcheck "double-clicked: it runs" "$ran" ran
shot5 38d-script-ran
real xdotool windowkill "$fw" 2>/dev/null
for t in xterm lxterminal alacritty; do killall -9 "$t" 2>/dev/null; done
# Again with the session's folder in memory full, as a laptop's was.
rm -f /home/gatetest/script-ran
mkdir -p /tmp/fullrun && mount -t tmpfs -o size=256k,mode=700,uid=$(id -u gatetest) tmpfs /tmp/fullrun
as_user "dd if=/dev/zero of=/tmp/fullrun/filler bs=4k 2>/dev/null; df -h /tmp/fullrun | tail -1" >>/out/script-files.log 2>&1
as_user "$LP XDG_RUNTIME_DIR=/tmp/fullrun /usr/local/bin/ferro-files /home/gatetest/Scripts" >>/out/script-files.log 2>&1 &
fw=""
for _ in $(seq 100); do fw=$(real xdotool search --name 'Scripts$' 2>/dev/null | head -1); [ -n "$fw" ] && break; sleep 0.2; done
sleep 1
eval "$(real xdotool getwindowgeometry --shell "$fw" 2>/dev/null)"
echo "window at $X,$Y" >>/out/script-files.log
real xdotool windowactivate --sync "$fw" 2>/dev/null
real xdotool mousemove --window "$fw" $icon click --repeat 2 --delay 120 1 2>/dev/null
ran=none
for _ in $(seq 60); do [ -e /home/gatetest/script-ran ] && { ran=ran; break; }; sleep 0.5; done
pcheck "the session's folder full: double-clicked, it still runs" "$ran" ran
shot5 38e-script-full-runtime
real xdotool windowkill "$fw" 2>/dev/null
for t in xterm lxterminal alacritty; do killall -9 "$t" 2>/dev/null; done
umount /tmp/fullrun 2>/dev/null
# Again on another drive mounted under /media, as a USB stick or an opened
# encrypted volume is: one that keeps the mark (here a tmpfs, as this VM
# has no loop devices), so a marked script there runs too.
rm -f /home/gatetest/script-ran
{ mkdir -p /media/gatetest/Vol && mount -t tmpfs -o size=1m,mode=755 tmpfs /media/gatetest/Vol && chown gatetest /media/gatetest/Vol; } >>/out/script-files.log 2>&1
as_user "mkdir -p /media/gatetest/Vol/Scripts && printf 'echo ran >\"\$HOME/script-ran\"\n' >/media/gatetest/Vol/Scripts/hello.sh && chmod 700 /media/gatetest/Vol/Scripts/hello.sh" >>/out/script-files.log 2>&1
ls -la /media/gatetest/Vol/Scripts >>/out/script-files.log 2>&1
as_user "$LP /usr/local/bin/ferro-files /media/gatetest/Vol/Scripts" >>/out/script-files.log 2>&1 &
fw=""
for _ in $(seq 100); do fw=$(real xdotool search --name 'Scripts$' 2>/dev/null | head -1); [ -n "$fw" ] && break; sleep 0.2; done
sleep 1
eval "$(real xdotool getwindowgeometry --shell "$fw" 2>/dev/null)"
real xdotool windowactivate --sync "$fw" 2>/dev/null
real xdotool mousemove --window "$fw" $icon click --repeat 2 --delay 120 1 2>/dev/null
ran=none
for _ in $(seq 60); do [ -e /home/gatetest/script-ran ] && { ran=ran; break; }; sleep 0.5; done
pcheck "on another drive under /media, marked: double-clicked, it runs" "$ran" ran
shot5 38f-script-other-drive
# A drive mounted while File Explorer is open: down the left at once (the
# places it shows are published on its window), and gone when taken away.
# (A tmpfs named as a disk is, as this VM has no disks to spare.)
real xdotool search --name '^bash$' windowkill 2>/dev/null
for t in xterm lxterminal alacritty; do killall -9 "$t" 2>/dev/null; done
# Tall enough that every place down the left shows (only those shown
# are published).
real xdotool windowsize "$fw" 900 700; sleep 1
before=$(real xprop -id "$fw" _FERRO_FOLDERS 2>/dev/null | grep -c /media/gatetest/Late)
mkdir -p /media/gatetest/Late && mount -t tmpfs -o size=1m /dev/ferro-test-late /media/gatetest/Late
sleep 2
pcheck "a drive mounted while it's open: down the left, no refresh" "$before $(real xprop -id "$fw" _FERRO_FOLDERS 2>/dev/null | grep -c /media/gatetest/Late)" "0 1"
shot5 38g-drive-mounted
umount /media/gatetest/Late
sleep 2
pcheck "and taken away: gone" "$(real xprop -id "$fw" _FERRO_FOLDERS 2>/dev/null | grep -c /media/gatetest/Late)" 0
real xdotool windowkill "$fw" 2>/dev/null
for t in xterm lxterminal alacritty; do killall -9 "$t" 2>/dev/null; done
umount /media/gatetest/Vol 2>/dev/null
as_user "rm -rf Scripts script-ran"

# Help, in a window with a scroll bar.
seq 1 200 | sed 's/^/Line of help number /' >/tmp/help.txt
as_user "/usr/local/bin/ferro-programs --view Help /tmp/help.txt" >/out/help.log 2>&1 &
pcheck "Help opens a window" "$(up Help)" up
key Next
sleep 1
shot5 39-help
key Escape
pcheck "and Escape closes it" "$(gone Help)" gone

# Left alone for the minutes chosen in Display Properties, the screen
# saver starts (it used to start only with Win+L).
install -m 755 /in/ferro-screensaver /usr/local/bin/ 2>/dev/null
as_user "mkdir -p .config/ferro && printf 'screensaver = blank\nscreensaver_timeout = 1\nscreensaver_lock = false\n' >.config/ferro/appearance.conf"
# Notifications are held while it's up (dunst's own stand-in here, noting
# what it's asked; nothing paused before).
printf '#!/bin/sh\nif [ "$1" = is-paused ]; then echo false; else echo "$(id -un) $*" >>/tmp/dunstctl.log; fi\n' >/usr/local/bin/dunstctl
chmod 755 /usr/local/bin/dunstctl
: >/tmp/dunstctl.log && chmod 666 /tmp/dunstctl.log
# (The test's first desktop, root's on :1, has its own, after 5 minutes.)
savers_here() { for p in $(pids ferro-screensaver); do tr '\0' '\n' </proc/$p/environ | grep -qx 'DISPLAY=:7' && echo "$p"; done; }
idle_for=0
while [ $idle_for -lt 90 ] && [ -z "$(savers_here)" ]; do sleep 5; idle_for=$((idle_for + 5)); done
pcheck "left alone a minute: the screen saver starts" "$([ -n "$(savers_here)" ] && echo yes)" yes
sleep 25
pcheck "and only once, however long it's left" "$(savers_here | wc -l)" 1
# A program that opens while it's up opens behind it, as one must while
# the screen is locked: with a compositor X never says a window was
# covered, so the saver puts itself back on top whenever one comes.
as_user "xclock -geometry 120x120+100+100" >/dev/null 2>&1 &
sleep 6
# The clock's face is white; the blank saver over it, black.
under=$(real xwd -root -silent 2>/dev/null | xwdtopnm 2>/dev/null | pnmcut 160 160 1 1 | pnmnoraw | tail -1 | tr -s ' ' | sed 's/^ //; s/ $//')
pcheck "a program opened under the screen saver stays behind it" "$under" "0 0 0"
stop xclock
# What the display said, for when it doesn't: the idle time as the window
# manager reads it, the extension, and what the person's settings say.
{
    as_user "timeout 5 /usr/local/bin/ferro-xgate probe idle" 2>&1
    real xdpyinfo -queryExtensions 2>/dev/null | grep -i saver
    as_user "cat .config/ferro/appearance.conf; echo HOME=\$HOME"
    for p in $(pids ferro-wm); do tr '\0' '\n' </proc/$p/environ | grep -E '^(HOME|DISPLAY|PATH)='; done
    for p in $(pids ferro-screensaver); do echo "saver $p: $(tr '\0' ' ' </proc/$p/cmdline) $(tr '\0' '\n' </proc/$p/environ | grep -E '^(HOME|DISPLAY)=' | tr '\n' ' ')"; done
} >/out/idle.txt 2>&1
# (Root's desktop on :1 has its own: only the test user's are counted.)
pcheck "notifications held while the screen saver is up" "$(grep '^gatetest ' /tmp/dunstctl.log)" "gatetest set-paused true"
shot5 33-screensaver
stop ferro-screensaver
as_user "rm -f .config/ferro/appearance.conf"
sleep 2
pcheck "and shown again once it's gone" "$(grep '^gatetest ' /tmp/dunstctl.log | tail -1)" "gatetest set-paused false"
rm -f /usr/local/bin/dunstctl

# Locked, the lock screen runs as an account of its own: none of the
# person's programs can end it, nor end it by ending what asked for it.
stop ferro-logon
as_user "/usr/local/bin/ferro-screensaver --blank --lock" >/out/lock.log 2>&1 &
sleep 6
lock=$(for p in $(savers_here); do [ "$(stat -c %U /proc/$p)" = ferro-lock ] && echo "$p"; done | head -1)
pcheck "locked: the lock screen runs as its own account" "$(stat -c %U /proc/$lock 2>/dev/null)" ferro-lock
pcheck "its note goes in its own folder" "$(stat -c '%a %U' /run/ferro-lock 2>/dev/null) $(cat /run/ferro-lock.person 2>/dev/null)" "700 ferro-lock $(id -u gatetest)"
as_user "kill -9 $lock" >/dev/null 2>&1
sleep 1
pcheck "the person's programs can't end it" "$([ -d /proc/$lock ] && echo up)" up
# (Only the one that asked for the lock: the window manager's own asker
# ending would end it, as it should.)
for p in $(pids ferro-xgate); do
    [ "$(stat -c %U /proc/$p)" = gatetest ] && tr '\0' ' ' </proc/$p/cmdline | grep -q ferro-screensaver && su gatetest -s /bin/sh -c "kill -9 $p"
done
sleep 2
pcheck "nor by ending what asked for it" "$([ -d /proc/$lock ] && echo up)" up
pcheck "the lock's account checks only the person's password" "$(printf 'root\nx\n' | timeout 20 su ferro-lock -s /bin/sh -c 'sudo -n /usr/local/lib/ferro-heavy/check-password' >/dev/null 2>&1; echo $?)" 1
# Woken, the password box (as the lock's account too) takes the person's
# name and password, and the screen unlocks.
real xdotool mousemove 300 300
real xdotool key shift
sleep 5
box=$(for p in $(pids ferro-logon); do [ "$(stat -c %U /proc/$p)" = ferro-lock ] && echo "$p"; done | head -1)
pcheck "the password box runs as the lock's account" "$(stat -c %U /proc/$box 2>/dev/null)" ferro-lock
shot5 33a-locked
real xdotool type --delay 40 gatetest
real xdotool key Return
real xdotool type --delay 40 'Pass-1234'
real xdotool key Return
for _ in $(seq 30); do [ -d /proc/$lock ] || break; sleep 1; done
pcheck "the person's password unlocks it" "$([ -d /proc/$lock ] && echo locked || echo unlocked)" unlocked
{ echo "== lock"; cat /out/lock.log; echo "== gate"; tail -20 /out/xgate.log; } >>/out/idle.txt 2>&1
stop ferro-screensaver
stop ferro-logon

# The archive window's jobs run in a worker locked into the one folder
# they change: a new archive beside a file in Documents is made, and its
# settings saved; one right in the home folder isn't (it's refused).
install -m 755 /in/ferro-archive /usr/local/bin/
as_user "mkdir -p Documents && echo hello >Documents/note.txt && echo hi >top.txt && rm -f Documents/*.7z *.7z .config/ferro/archive.conf"
as_user /usr/local/bin/ferro-archive --add Documents/note.txt >/out/archive.log 2>&1 &
pcheck "Add to archive opens a window" "$(up Archive)" up
key Return
sleep 3
shot5 31-archive-made
pcheck "the archive is made beside the file" "$(as_user 'ls Documents/*.7z 2>/dev/null | wc -l')" 1
pcheck "and its choices saved" "$(as_user 'grep -c ^format .config/ferro/archive.conf 2>/dev/null')" 1
real xdotool search --name '^Archive$|- Archive$' windowclose 2>/dev/null || stop ferro-archive
sleep 1
# A password copied elsewhere pastes into its box (Ctrl+V): the paste is
# xclip's, which the gate lets read the clipboard for the program in use.
as_user "rm -f Documents/*.7z"
as_user "printf 'pasted-pw-123' | xclip -selection clipboard" >/dev/null 2>&1 &
sleep 1
as_user /usr/local/bin/ferro-archive --add Documents/note.txt >>/out/archive.log 2>&1 &
pcheck "a password pastes into the Add box" "$(up Archive)" up
# (The Add box sits in the middle of the window, its password field under
# the compression choices.)
real xdotool mousemove 515 450 click 1
key ctrl+v
sleep 1
shot5 31-archive-pasted
key Return
sleep 3
made=$(as_user 'ls Documents/*.7z 2>/dev/null | head -1')
pcheck "and the archive made has it" "$(as_user "/usr/local/bin/ferro-archive --extract-here '$made'" 2>/dev/null | grep -c password-protected)" 1
real xdotool search --name '^Archive$|- Archive$' windowclose 2>/dev/null || stop ferro-archive
as_user "rm -f Documents/*.7z"
sleep 1
# And with the right-click menu's Paste.
as_user /usr/local/bin/ferro-archive --add Documents/note.txt >>/out/archive.log 2>&1 &
pcheck "right-click Paste in the Add box" "$(up Archive)" up
real xdotool mousemove 515 450 click 3
sleep 1
real xdotool mousemove 535 460 click 1
sleep 1
shot5 31-archive-menu-pasted
key Return
sleep 3
made=$(as_user 'ls Documents/*.7z 2>/dev/null | head -1')
pcheck "makes an archive with that password" "$(as_user "/usr/local/bin/ferro-archive --extract-here '$made'" 2>/dev/null | grep -c password-protected)" 1
real xdotool search --name '^Archive$|- Archive$' windowclose 2>/dev/null || stop ferro-archive
as_user "rm -f Documents/*.7z"
sleep 1
as_user /usr/local/bin/ferro-archive --add top.txt >>/out/archive.log 2>&1 &
pcheck "for a file right in the home folder too" "$(up Archive)" up
key Return
sleep 3
shot5 32-archive-refused
pcheck "but there nothing's made" "$(as_user 'ls *.7z 2>/dev/null | wc -l')" 0
stop ferro-archive
cat /out/programs.txt

echo "== mpv: FerroOS's is the only one"
install -m 755 /in/ferro-jail /usr/local/bin/ferro-jail
install -m 755 /in/heavy/ferro-video /usr/local/bin/ferro-video
install -m 755 /in/heavy/mpv-command /usr/local/bin/mpv
mkdir -p /usr/local/share/ferro/mpv && install -m 644 /in/heavy/mpv/* /usr/local/share/ferro/mpv/
# As an update does it (heavy/ferro-update).
sed -n '/^# `mpv` is FerroOS/,/^fi$/p' /in/heavy/ferro-update >/tmp/divert.sh
sh /tmp/divert.sh >/dev/null
rcheck "Debian's mpv moved out of the way, /usr/bin/mpv FerroOS's" "$(dpkg-divert --truename /usr/bin/mpv) $(readlink /usr/bin/mpv) $(as_user 'readlink -f "$(command -v mpv)"')" "/usr/libexec/ferro/mpv /usr/local/bin/mpv /usr/local/bin/mpv"
sh /tmp/divert.sh >/dev/null
rcheck "and again changes nothing" "$(dpkg-divert --list /usr/bin/mpv | wc -l) $(readlink /usr/bin/mpv)" "1 /usr/local/bin/mpv"
rcheck "mpv by name runs" "$(as_user 'mpv --version </dev/null 2>/dev/null | head -1 | cut -d" " -f1')" "mpv"
as_user 'mkdir -p Documents Videos; rm -f Documents/t.wav'
as_user 'timeout 30 /usr/libexec/ferro/mpv --no-config --really-quiet --o=Documents/t.wav "av://lavfi:sine=duration=0.2" </dev/null >/dev/null 2>&1'
rcheck "(Debian's itself, unjailed, writes a file)" "$(as_user 'ls Documents/t.wav 2>/dev/null')" "Documents/t.wav"
as_user 'rm -f Documents/t.wav; timeout 30 mpv --no-config --really-quiet --o=Documents/t.wav "av://lavfi:sine=duration=0.2" </dev/null >/dev/null 2>&1'
rcheck "mpv by name is in the jail: it can't" "$(as_user 'ls Documents/t.wav 2>/dev/null')" ""
as_user 'timeout 30 /usr/bin/mpv --no-config --really-quiet --o=Documents/t.wav "av://lavfi:sine=duration=0.2" </dev/null >/dev/null 2>&1'
rcheck "nor by /usr/bin/mpv" "$(as_user 'ls Documents/t.wav 2>/dev/null')" ""
as_user 'timeout 60 /usr/libexec/ferro/mpv --no-config --really-quiet --o=Videos/clip.mkv --ovc=mpeg4 "av://lavfi:testsrc=duration=2:size=320x240" </dev/null >/dev/null 2>&1'
as_user '/usr/local/bin/ferro-video Videos/clip.mkv' >/out/ferro-video.log 2>&1 &
rcheck "the Video Player still plays" "$(up 'clip.mkv - Video Player')" up
real xdotool mousemove 512 700
sleep 2
shot5 33-video-player
real xdotool search --name 'Video Player$' windowclose 2>/dev/null
sleep 1
for p in $(pids mpv); do kill "$p" 2>/dev/null; done
as_user 'mpv --really-quiet --force-window=yes --title=byname Videos/clip.mkv' >/out/mpv-byname.log 2>&1 &
rcheck "mpv by name opens a window with FerroOS's look" "$(up byname)" up
sleep 2
shot5 34-mpv-by-name
for p in $(pids mpv); do kill "$p" 2>/dev/null; done
# Its media controls on the session bus, through the proxy; its control
# socket; nothing else of the bus reachable from the jail.
kuid=$(id -u gatetest)
mkdir -p /run/user/$kuid && chown gatetest /run/user/$kuid && chmod 700 /run/user/$kuid
cat >/tmp/mpvbus.sh <<'XEOF'
#!/bin/sh
o=/tmp/mpvbus
J=$XDG_RUNTIME_DIR/ferro-jail
/usr/local/bin/ferro-video Videos/clip.mkv >/tmp/mpvbus.log 2>&1 &
v=$!
for _ in $(seq 60); do dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames 2>/dev/null | grep -q 'org.mpris.MediaPlayer2.mpv' && break; sleep 0.2; done
P='--session --print-reply --dest=org.mpris.MediaPlayer2.mpv /org/mpris/MediaPlayer2'
dbus-send $P org.freedesktop.DBus.Properties.Get string:org.mpris.MediaPlayer2.Player string:PlaybackStatus 2>&1 | grep -o 'Playing\|Paused' | head -1 >$o.status1
dbus-send $P org.mpris.MediaPlayer2.Player.Pause >/dev/null 2>&1
sleep 1
dbus-send $P org.freedesktop.DBus.Properties.Get string:org.mpris.MediaPlayer2.Player string:PlaybackStatus 2>&1 | grep -o 'Playing\|Paused' | head -1 >$o.status2
ls $J | grep -c "^bus-$v\$" >$o.bus
ls $J | grep -c "^mpv-$v.sock\$" >$o.sock
printf '{"command":["get_property","pid"]}\n' | timeout 5 socat - UNIX-CONNECT:$J/mpv-$v.sock 2>/dev/null | grep -o '"data":[0-9]*' | cut -d: -f2 >$o.pid
printf '{"command":["set_property","pause",false]}\n' | timeout 5 socat - UNIX-CONNECT:$J/mpv-$v.sock >/dev/null 2>&1
sleep 1
dbus-send $P org.freedesktop.DBus.Properties.Get string:org.mpris.MediaPlayer2.Player string:PlaybackStatus 2>&1 | grep -o 'Playing\|Paused' | head -1 >$o.status3
# Through the proxy, as the player would: another name on the bus.
# (Through the proxy the bus itself answers, and the player's own name; a
# name it doesn't hold, here the keyring's, is refused at once.)
DBUS_SESSION_BUS_ADDRESS=unix:path=$J/bus-$v timeout 10 dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.GetId >/dev/null 2>&1
echo $? >$o.direct
DBUS_SESSION_BUS_ADDRESS=unix:path=$J/bus-$v timeout 10 dbus-send --session --print-reply --dest=org.freedesktop.secrets /org/freedesktop/secrets org.freedesktop.DBus.Peer.Ping >/dev/null 2>&1
echo $? >$o.other
dbus-send $P org.mpris.MediaPlayer2.Quit >/dev/null 2>&1
for _ in $(seq 50); do kill -0 $v 2>/dev/null || break; sleep 0.2; done
ls $J | grep -c "^bus-$v\$\|^mpv-$v.sock\$" >$o.after
pgrep_proxy=0; for d in /proc/[0-9]*; do [ "$(cat $d/comm 2>/dev/null)" = xdg-dbus-proxy ] && pgrep_proxy=$((pgrep_proxy+1)); done; echo $pgrep_proxy >$o.proxies
XEOF
chmod 755 /tmp/mpvbus.sh
as_user "XDG_RUNTIME_DIR=/run/user/$(id -u gatetest) dbus-run-session -- /tmp/mpvbus.sh" >/dev/null 2>&1
mb() { cat /tmp/mpvbus.$1 2>/dev/null; }
rcheck "the Video Player's media controls answer on the bus" "$(mb status1) $(mb status2)" "Playing Paused"
rcheck "its control socket, the owner's, says its number and takes commands" "$(mb sock) $([ -n "$(mb pid)" ] && echo pid) $(mb status3)" "1 pid Playing"
rcheck "from the jail, nothing else on the bus" "$(mb direct) $(mb other)" "0 1"
rcheck "and all of it gone with the player" "$(mb bus) $(mb after) $(mb proxies)" "1 0 0"
sed 's/^/mpvbus: /' /tmp/mpvbus.log | head -20
rm -f /tmp/mpvbus*
rcheck "neither says anything went wrong" "$(grep -i 'not found\|exited\|refused\|killed\|no such file' /out/ferro-video.log /out/mpv-byname.log | grep -v -c 'VDPAU\|DRM\|drmGetDevices')" 0
as_user 'rm -rf Videos Documents/t.wav'

echo "== the display's cookie, given to the person as them"
# As logon-session does it (its own functions, as root): a link a program
# left where the cookie goes must not lead root into the system's folders.
sed -n '/^as_them() {/,/^}/p; /^give_cookie() {/,/^}/p; /^as_them .*recently-used/p' /in/heavy/logon-session >/tmp/cookie.sh
cookie_as_logon() { (name=gatetest; uid=$(id -u gatetest); gid=$(id -g gatetest); home=$(getent passwd gatetest | cut -d: -f6); . /tmp/cookie.sh; give_cookie /tmp/cookie.src) 2>/out/cookie.log; }
CH=$(getent passwd gatetest | cut -d: -f6)
cp -a $CH/.Xauthority /tmp/cookie.kept 2>/dev/null
(umask 077; echo the-cookie >/tmp/cookie.src)
rm -rf /tmp/rootdir $CH/.Xauthority; mkdir -m 755 /tmp/rootdir; echo kept >/tmp/rootdir/file; echo kept >/tmp/rootdir/recently-used.xbel
cookie_as_logon; st=$?
rcheck "the cookie is theirs, and nobody else's to read" "$st $(stat -c '%U %a' $CH/.Xauthority) $(cat $CH/.Xauthority)" "0 gatetest 600 the-cookie"
rm -f $CH/.Xauthority; as_user 'ln -s /tmp/rootdir .Xauthority'
cookie_as_logon; st=$?
rcheck "a link to a folder of root's: replaced, nothing put in the folder" "$st $(ls /tmp/rootdir | tr '\n' ' ')$(stat -c '%F %U' $CH/.Xauthority)" "0 file recently-used.xbel regular file gatetest"
rm -f $CH/.Xauthority; as_user 'ln -s /tmp/rootdir/file .Xauthority'
cookie_as_logon; st=$?
rcheck "a link to a file of root's: replaced, the file as it was" "$st $(cat /tmp/rootdir/file) $(stat -c '%U' /tmp/rootdir/file) $(cat $CH/.Xauthority)" "0 kept root the-cookie"
mv $CH/.local/share /tmp/share.kept 2>/dev/null
as_user 'mkdir -p .local; ln -s /tmp/rootdir .local/share'
cookie_as_logon
rcheck "the recent files' list isn't removed through a link either" "$(cat /tmp/rootdir/recently-used.xbel)" kept
rm -f $CH/.local/share; mv /tmp/share.kept $CH/.local/share 2>/dev/null
rcheck "and no half-made cookie is left" "$(ls -A $CH | grep -c '^\.Xauthority\.')" 0
rm -rf $CH/.Xauthority /tmp/rootdir /tmp/cookie.src /tmp/cookie.sh; mv /tmp/cookie.kept $CH/.Xauthority 2>/dev/null

echo "== the password keyring, unlocked by the logon password"
# As logon-session does it: a pipe only this script holds, the password
# from the logon screen into it, the desktop reading it.
install -m 755 /in/heavy/desktop-session /usr/local/lib/ferro-heavy/desktop-session
ls /etc/systemd/user/*.wants/ 2>/dev/null | grep -i keyring >/out/keyring-units.txt
sed -n '/^# Only the keyring the logon unlocks/,/^fi$/p' /in/heavy/ferro-update >/tmp/keyring-off.sh
sh /tmp/keyring-off.sh
rcheck "Debian's own keyring service is off" "$(readlink /etc/systemd/user/gnome-keyring-daemon.socket) $(readlink /etc/systemd/user/gnome-keyring-daemon.service) $(ls /etc/systemd/user/*.wants/ 2>/dev/null | grep -c keyring)" "/dev/null /dev/null 0"
rm -f /run/ferro/check-password/*
K=/tmp/klogon
rm -rf $K && mkdir -m 700 $K
mkfifo -m 600 $K/key && exec 4<>$K/key 5>$K/key 6<$K/key 4>&-
rm -f $K/key
FERRO_LOGON_PASSWORD_FD=5 real timeout 40 /usr/local/bin/ferro-logon /usr/local/lib/ferro-heavy/check-password $K/name >/dev/null 2>/out/logon-keyring.log 6<&- &
lp=$!
sleep 4
real xdotool type --delay 40 gatetest
real xdotool key Return
sleep 0.5
real xdotool type --delay 40 'Pass-1234'
real xdotool key Return
wait $lp
exec 5>&-
rcheck "logon: the name, and the password handed on" "$(cat $K/name 2>/dev/null) $(ls $K | tr '\n' ' ')" "gatetest name name.unlock "
uid=$(id -u gatetest)
mkdir -p /run/user/$uid && chown gatetest /run/user/$uid && chmod 700 /run/user/$uid
mkdir -p /etc/X11/xinit
# The "desktop": keeps a secret, reads it back, and looks for the password
# where nothing should have it.
cat >/etc/X11/xinit/xinitrc <<'XEOF'
#!/bin/sh
r=/tmp/kr.$KR_ROUND
[ "$KR_ROUND" = 1 ] && printf 'kept-secret' | timeout 20 secret-tool store --label=Sprig app sprig
timeout 20 secret-tool lookup app sprig >$r.lookup 2>/dev/null
echo $? >$r.status
grep -l -a 'Pass-123[4]' /proc/[0-9]*/cmdline /proc/[0-9]*/environ 2>/dev/null | wc -l >$r.seen
XEOF
chmod 755 /etc/X11/xinit/xinitrc
session() { # round, unlock(0/1); the password comes on standard input
    timeout 90 su -l gatetest -c "export XDG_RUNTIME_DIR=/run/user/$uid DISPLAY=:99 KR_ROUND=$1 $( [ "$2" = 1 ] && echo FERRO_KEYRING_UNLOCK=1); exec /usr/local/lib/ferro-heavy/desktop-session >/dev/null 2>&1"
    sleep 1
    # (logind ends what's left of the session on FerroOS; here, by hand.)
    stop gnome-keyring-d
    sleep 1
}
session 1 1 <&6 6<&-
exec 6<&-
kr=/home/gatetest/.local/share/keyrings/login.keyring
rcheck "the keyring keeps a secret and gives it back" "$(cat /tmp/kr.1.lookup 2>/dev/null) $(cat /tmp/kr.1.status 2>/dev/null)" "kept-secret 0"
rcheck "in an encrypted login keyring, the owner's alone" "$(stat -c '%a %U' $kr 2>/dev/null) $(grep -c -a kept-secret $kr 2>/dev/null)" "600 gatetest 0"
rcheck "the password on no command line or environment" "$(cat /tmp/kr.1.seen 2>/dev/null)" 0
printf 'Pass-1234' | session 2 1
rcheck "the next logon unlocks it again" "$(cat /tmp/kr.2.lookup 2>/dev/null) $(cat /tmp/kr.2.status 2>/dev/null)" "kept-secret 0"
printf 'Wrong-999' | session 3 1
rcheck "a wrong password: it stays locked" "$(cat /tmp/kr.3.lookup 2>/dev/null)" ""
printf 'Pass-1234' | session 4 0
rcheck "a password not said to be the logon's: not used" "$(cat /tmp/kr.4.lookup 2>/dev/null)" ""
rcheck "the keyring itself is unchanged by those" "$(grep -c -a kept-secret $kr 2>/dev/null) $(stat -c %U $kr)" "0 gatetest"
rm -rf $K /tmp/kr.* /etc/X11/xinit/xinitrc

echo "== a whole session of its own: pop-ups, sizes remembered, the battery"
# A desktop with a session bus, as a person has (:8, no gate in between).
install -m 755 /in/ferro-notifications /in/ferro-datetime /in/ferro-files /in/ferro-properties /usr/local/bin/
mkdir -p /etc/xdg/dunst/dunstrc.d /tmp/s8/home /tmp/s8/run /tmp/s8/power/BAT0 "/tmp/s8/a dir"
install -m 644 /in/heavy/dunst/50-ferro.conf /etc/xdg/dunst/dunstrc.d/50-ferro.conf
printf 'Battery\n' >/tmp/s8/power/BAT0/type
printf '37\n' >/tmp/s8/power/BAT0/capacity
printf 'Discharging\n' >/tmp/s8/power/BAT0/status
echo x >"/tmp/s8/a dir/f"
mkdir -p /usr/local/share/dbus-1/services
printf '[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=/usr/local/bin/ferro-files --bus\n' >/usr/local/share/dbus-1/services/org.freedesktop.FileManager1.service
chown -R gatetest /tmp/s8 && chmod 700 /tmp/s8/run
Xvfb :8 -screen 0 1024x768x24 >/dev/null 2>&1 &
xvfb8=$!
sleep 2
cat >/tmp/s8/go.sh <<'XEOF'
#!/bin/sh
say() { echo "$2" >"/tmp/s8/$1"; }
shot8() { xwd -root -silent | xwdtopnm 2>/dev/null | pnmtopng >"/tmp/s8/$1.png"; }
# The window of that title, once it's there.
win() { for _ in $(seq 50); do w=$(xdotool search --onlyvisible --name "$1" 2>/dev/null | head -1); [ -n "$w" ] && { echo "$w"; return; }; sleep 0.2; done; }
popup() { xdotool search --onlyvisible --class '^Dunst$' 2>/dev/null | head -1; }
size() { WIDTH=gone HEIGHT=; eval "$(xdotool getwindowgeometry --shell "$1" 2>/dev/null)"; echo "${WIDTH}x$HEIGHT"; }
ferro-wm >/tmp/s8/wm.log 2>&1 &
wm=$!
sleep 3
shot8 40-battery
notify-send -t 0 -a 'Loud App' 'Loud App' 'one'
notify-send -t 0 -a Quiet Quiet 'two'
sleep 2
p=$(popup)
eval "$(xdotool getwindowgeometry --shell "$p")"
xdotool mousemove $((X + 40)) $((Y + 15)) click 3
sleep 1
shot8 41-popup-menu
say popup_kept "$([ -n "$(popup)" ] && echo kept)"
# The menu is the topmost window: its first choice.
m=$(xwininfo -root -children | grep -m1 -o '^ *0x[0-9a-f]*' | tr -d ' ')
eval "$(xdotool getwindowgeometry --shell "$m")"
xdotool mousemove $((X + 40)) $((Y + 12)) click 1
sleep 3
off=$HOME/.config/dunst/dunstrc.d/60-ferro-off.conf
say off "$(grep -c '^# off: ' "$off" 2>/dev/null)"
name=$(sed -n 's/^# off: //p' "$off" 2>/dev/null)
say left "$(dunstctl count displayed)"
notify-send -t 0 -a "$name" "$name" again
sleep 1
say after "$(dunstctl count displayed)"
ferro-notifications --apps >/dev/null 2>&1 &
w=$(win '^Notifications$')
sleep 1
shot8 42-notifications-apps
xdotool windowkill "$w"
ferro-notifications --on "$name"
sleep 1
notify-send -t 0 -a "$name" "$name" back
sleep 1
say on "$(dunstctl count displayed) $([ -e "$off" ] && echo there || echo gone)"
dunstctl close-all
# A window keeps the size it's dragged to: by its left edge, 200 wider.
for round in 1 2; do
    echo "== Notifications, round $round" >&2
    { ferro-notifications >&2; echo "== round $round: it ended, $?" >&2; } &
    w=$(win '^Notifications$')
    sleep 1
    if [ $round = 1 ]; then
        say size0 "$(size "$w")"
        # (xwininfo's place: xdotool's is the frame's width off.)
        X=$(xwininfo -id "$w" | sed -n 's/.*Absolute upper-left X: *//p')
        Y=$(xwininfo -id "$w" | sed -n 's/.*Absolute upper-left Y: *//p')
        xdotool mousemove $((X - 3)) $((Y + 200)) mousedown 1
        for d in 50 100 150 200; do xdotool mousemove $((X - 3 - d)) $((Y + 200)); sleep 0.1; done
        xdotool mouseup 1
        sleep 1
        shot8 43-notifications-wide
    fi
    say "size$round" "$(size "$w")"
    cat $HOME/.config/ferro/windows.conf >&2
    # (Not to the window by number: it's gone at the key's first half, and
    # the second never comes. The key stays down and closes the next one.)
    xdotool key Escape
    wait $!
    sleep 1
done
# The disk doesn't answer when a window's new place is written (both names
# are pipes nobody reads): windows still move. Once it does, it's kept.
c=$HOME/.config/ferro
rm -f $c/windows.conf $c/.windows.conf.new
mkfifo $c/windows.conf $c/.windows.conf.new
ferro-notifications >&2 &
w=$(win '^Notifications$')
sleep 1
left() { xwininfo -id "$w" | sed -n 's/.*Absolute upper-left X: *//p'; }
X0=$(left)
for d in 1 2; do
    X=$(left)
    Y=$(xwininfo -id "$w" | sed -n 's/.*Absolute upper-left Y: *//p')
    xdotool mousemove $((X + 60)) $((Y - 12)) mousedown 1
    for s in 20 40 60; do xdotool mousemove $((X + 60 + s)) $((Y - 12)); sleep 0.1; done
    xdotool mouseup 1
    sleep 1
done
say stuck "$(($(left) - X0))"
timeout 5 cat $c/.windows.conf.new >/dev/null
sleep 1
say unstuck "$([ -f $c/windows.conf ] && grep -c '^x = ' $c/windows.conf)"
# The disk is full: the old file stays whole, windows still move, and the new
# place is saved by itself once there's room (tried every 30 seconds).
cp $c/* /tmp/s8/small/
rm -rf "${c:?}"
ln -s /tmp/s8/small $c
dd if=/dev/zero of=$c/fill bs=4k 2>/dev/null
before=$(cksum <$c/windows.conf)
X=$(left)
Y=$(xwininfo -id "$w" | sed -n 's/.*Absolute upper-left Y: *//p')
xdotool mousemove $((X + 60)) $((Y - 12)) mousedown 1
for s in 20 40 60; do xdotool mousemove $((X + 60 - s)) $((Y - 12)); sleep 0.1; done
xdotool mouseup 1
sleep 2
say full "$(($(left) - X)) $([ "$(cksum <$c/windows.conf)" = "$before" ] && echo whole) $([ -e $c/.windows.conf.new ] && echo leftover || echo clean)"
rm $c/fill
for s in $(seq 40); do [ "$(cksum <$c/windows.conf)" = "$before" ] || break; sleep 1; done
say room "$([ "$(cksum <$c/windows.conf)" = "$before" ] || grep -c '^x = ' $c/windows.conf)"
# Told to start again (a signal) while a new place still waits for the disk:
# it's saved first. Told twice, it doesn't wait. (Two places each time: the
# first goes into the pipe, which then has the name of the file.)
rm "${c:?}"
mkdir $c
cp /tmp/s8/small/windows.conf $c/
moved() {
    X=$(left)
    Y=$(xwininfo -id "$w" | sed -n 's/.*Absolute upper-left Y: *//p')
    xdotool mousemove $((X + 60)) $((Y - 12)) mousedown 1
    for s in 20 40 60; do xdotool mousemove $((X + 60 + s)) $((Y - 12)); sleep 0.1; done
    xdotool mouseup 1
    sleep 1
}
thread() { grep -lx settings /proc/$wm/task/*/comm 2>/dev/null | head -1; }
before=$(cksum <$c/windows.conf)
mkfifo $c/.windows.conf.new
t=$(thread)
moved
moved
kill -USR1 $wm
sleep 1.5
waits=$([ -n "$t" ] && [ -e "$t" ] && [ "$(cksum <$c/windows.conf)" = "$before" ] && echo waits)
timeout 3 cat $c/.windows.conf.new >/dev/null
sleep 2
say reload "$waits $([ "$(cksum <$c/windows.conf)" = "$before" ] || echo saved) $([ -e "$t" ] || echo again)"
mkfifo $c/.windows.conf.new
t=$(thread)
X0=$(left)
moved
moved
say reloaded "$(($(left) - X0))"
kill -USR1 $wm
sleep 1
waits=$([ -n "$t" ] && [ -e "$t" ] && echo waits)
kill -USR1 $wm
sleep 1
say twice "$waits $([ -e "$t" ] || echo again)"
rm $c/.windows.conf.new
sleep 2
xdotool windowkill "$w"
# A program asks for a folder to be shown.
dbus-send --session --print-reply --reply-timeout=5000 --dest=org.freedesktop.FileManager1 /org/freedesktop/FileManager1 org.freedesktop.FileManager1.ShowItems array:string:"file:///tmp/s8/a%20dir/f" string:x >/tmp/s8/fm.log 2>&1
say folder "$([ -n "$(win 'a dir$')" ] && echo up)"
sleep 1
shot8 44-show-items
XEOF
chmod 755 /tmp/s8/go.sh
mkdir -p /tmp/s8/small
mount -t tmpfs -o size=128k,mode=1777 tmpfs /tmp/s8/small || fail "a small disk"
# The bus has the screen and the rest from the start, as at a logon: what it
# starts itself (dunst, File Explorer) gets them from it.
su gatetest -s /bin/sh -c 'export HOME=/tmp/s8/home XDG_RUNTIME_DIR=/tmp/s8/run DISPLAY=:8 FERRO_POWER_SUPPLY=/tmp/s8/power PATH=/usr/local/bin:/usr/bin:/bin XDG_DATA_DIRS=/usr/local/share:/usr/share
timeout 250 dbus-run-session -- /tmp/s8/go.sh' >/out/session8.log 2>&1
kill $xvfb8 2>/dev/null
cat /tmp/s8/wm.log >>/out/session8.log 2>/dev/null
cp /tmp/s8/*.png /out/ 2>/dev/null
s8() { cat "/tmp/s8/$1" 2>/dev/null; }
pcheck "right-clicking a pop-up leaves it there" "$(s8 popup_kept)" kept
pcheck "its menu turns that program's pop-ups off, and takes them down" "$(s8 off) $(s8 left)" "1 1"
pcheck "a new one from it doesn't pop up" "$(s8 after)" 1
pcheck "turned on again it does, and nothing's left behind" "$(s8 on)" "2 gone"
pcheck "a window given another size has it, and has it next time" "$(s8 size0) $(s8 size1) $(s8 size2)" "440x480 640x480 640x480"
pcheck "windows move while the disk doesn't answer" "$(s8 stuck)" 120
pcheck "their place is kept once it does" "$([ "$(s8 unstuck)" -ge 1 ] 2>/dev/null && echo kept)" kept
pcheck "a full disk: windows move, and the saved places stay whole" "$(s8 full)" "-60 whole clean"
pcheck "with room again the new place is saved" "$([ "$(s8 room)" -ge 1 ] 2>/dev/null && echo saved)" saved
pcheck "told to start again, what waits for the disk is saved first" "$(s8 reload)" "waits saved again"
pcheck "windows move after that" "$(s8 reloaded)" 120
pcheck "told twice, it starts again at once" "$(s8 twice)" "waits again"
pcheck "a program showing a file opens File Explorer" "$(s8 folder)" up
umount /tmp/s8/small
rm -rf /tmp/s8

tar -cf /dev/vda -C /out . || fail "write result"
sync
echo "FERRO-BUILD-OK $(ls /out/*.png | wc -l) screenshots, $(cat /out/workspaces.txt /out/desktop.txt | grep -c '^FAIL') desktop checks failed, $(grep -c '^FAIL' /out/dialogs.txt) dialog checks failed, $(grep -c '^FAIL' /out/xgate.txt) gate checks failed, $(grep -c '^FAIL' /out/root.txt) root script checks failed, $(grep -c '^FAIL' /out/programs.txt) program window checks failed"
