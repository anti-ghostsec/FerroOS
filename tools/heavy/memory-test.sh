#!/bin/sh
# The full-memory test VM's job, run by `cargo xtask memory-test` inside the
# minimal Debian that tools/vm/init.sh installs: the real display server,
# gate, window manager and Task Manager, run from a disk (so the kernel can
# take their code out of memory, as on a PC), while the person's programs
# fill the memory, keep the processor busy and read files. The pointer must
# keep moving, a window's X must close it, and the taskbar's menu and the
# Task Manager must open.
#
# With an earlier release's programs in /in/old (FERRO_OLD=folder), it does
# the same with those first, without the desktop's share, to compare.
#
# Last, the same with compressed memory (ferro-compress), at two moments: as
# the programs start being compressed, and with that full too. And then as on
# a computer whose owner has set up more: compressed memory without a limit
# and a swap file, on an encrypted disk that isn't quick, with programs that
# keep using more than there is memory for.
#
# FERRO_ONLY=disk: only that last one.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

# (init.sh takes a second disk for swap: here it's for the last round.)
swapoff /dev/vdb && dd if=/dev/zero of=/dev/vdb bs=1M count=1 2>/dev/null || fail "the second disk"

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    xserver-xorg-core xserver-xorg-video-dummy xauth x11-apps x11-utils python3 python3-xlib squashfs-tools procps kmod cryptsetup-bin dmsetup e2fsprogs >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
# This kernel's driver for compressed memory, which the installer leaves out.
mkdir /tmp/k && (cd /tmp/k && apt-get download -q "linux-image-$(uname -r)" >>/tmp/apt.log 2>&1 && dpkg-deb --fsys-tarfile *.deb | tar -xf - --wildcards '*/zram.ko*' '*/lz4*.ko*' '*/modules.builtin*' '*/modules.order') || { tail -5 /tmp/apt.log; fail "zram's driver"; }
K=$(find /tmp/k -type d -path '*lib/modules/*' -name "$(uname -r)")
mkdir -p /tmp/k2 && (cd /tmp/k && dpkg-deb --fsys-tarfile *.deb | tar -xf - -C /tmp/k2) && [ -e /tmp/k2/lib ] || ln -s usr/lib /tmp/k2/lib
depmod -b /tmp/k2 "$(uname -r)"
for m in dm-crypt xts aesni_intel ext4 loop; do modprobe -d /tmp/k2 $m 2>/dev/null; done
rm -rf /tmp/k2
mkdir -p /lib/modules && cp -r "$K" /lib/modules/ && depmod && rm -rf /tmp/k || fail "zram's driver: depmod"
apt-get clean
useradd -m -u 1000 -s /bin/sh person || fail "useradd"
for p in ferro-xgate ferro-wm ferro-taskmgr; do install -m 755 /in/$p /usr/local/bin/$p || fail "install $p"; done
printf '#!/bin/sh\ncat /proc/self/cgroup >/tmp/home/share\nexec sleep 300\n' >/usr/local/bin/ferro-files && chmod 755 /usr/local/bin/ferro-files || fail "the noting ferro-files"
if [ -d /in/old ]; then
    mkdir -p /opt/old && install -m 755 /in/old/* /opt/old/ || fail "install the old ones"
fi
install -D -m 755 /in/heavy/ferro-reserve /usr/local/lib/ferro-heavy/ferro-reserve || fail "ferro-reserve"
install -m 755 /in/heavy/ferro-compress /usr/local/lib/ferro-heavy/ferro-compress || fail "ferro-compress"
cat >/etc/X11/dummy.conf <<'X'
Section "Device"
    Identifier "d"
    Driver "dummy"
    VideoRam 16384
EndSection
Section "Screen"
    Identifier "s"
    Device "d"
    DefaultDepth 24
    SubSection "Display"
        Depth 24
        Modes "1024x768"
    EndSubSection
EndSection
Section "ServerFlags"
    Option "AutoAddDevices" "false"
EndSection
X
# What fills the memory, as a program with a leak would: up to the edge,
# then on, slowly, using all it has. A third of each page is noise, so it
# compresses about as well as programs' own memory does.
cat >/tmp/hog.py <<'P'
import os, time
def free():
    for l in open("/proc/meminfo"):
        if l.startswith("MemAvailable"): return int(l.split()[1]) // 1024
held = []
while True:
    n = 16 if free() > 200 else 1
    held.append(bytearray(b"".join(os.urandom(1365) + b"x" * 2731 for _ in range(n << 8))))
    # (Put there whole: it's read while this waits for memory.)
    with open("/tmp/home/held.new", "w") as f: f.write(str(sum(map(len, held)) >> 20))
    os.replace("/tmp/home/held.new", "/tmp/home/held")
    for b in held[-64:]: b[::4096] = b"y" * len(b[::4096])
    if n == 1: time.sleep(0.02)
P
# Programs that together use more than there is, all of it over and over, as
# many compilers at once do. Two thirds is noise: it hardly compresses.
cat >/tmp/thrash.py <<'P'
import os, random, sys
held = []
while True:
    if len(held) < int(sys.argv[1]): held.append(bytearray(b"".join(os.urandom(2731) + b"x" * 1365 for _ in range(256))))
    for _ in range(4):
        b = random.choice(held)
        for i in range(0, len(b), 4096): b[i] = (b[i] + 1) & 255
P
# What the desktop waits for, whenever it does: where in the kernel each of
# its programs is, looked at 50 times a second.
cat >/tmp/where.py <<'P'
import collections, os, sys, time
def rd(p):
    try: return open(p).read()
    except OSError: return ""
pids = {rd(f"/proc/{p}/comm").strip(): p for p in rd("/sys/fs/cgroup/desktop/cgroup.procs").split()}
seen = collections.Counter(); end = time.monotonic() + float(sys.argv[1]); n = 0
def stalls(): return {l.split()[0]: int(l.split()[1]) for l in rd("/proc/vmstat").splitlines() if l.startswith(("allocstall", "pswp", "compact_stall"))}
a = stalls()
while time.monotonic() < end:
    n += 1
    for name, p in pids.items():
        if rd(f"/proc/{p}/stat").rsplit(")", 1)[-1].split()[:1] == ["D"]:
            seen[name + ": " + " < ".join(l.split()[-1].split("+")[0] for l in rd(f"/proc/{p}/stack").splitlines()[:14])] += 1
    time.sleep(0.02)
b = stalls()
print("WAITS", n, "looks;", {k: b[k] - a[k] for k in b})
print("WAITS desktop pressure:", rd("/sys/fs/cgroup/desktop/memory.pressure").replace("\n", " | "))
for k, v in seen.most_common(8): print("WAITS", v, k)
P
mksquashfs / /dev/vda -noappend -comp gzip -quiet -no-progress -one-file-system \
    -p 'proc d 755 0 0' -p 'sys d 755 0 0' -p 'dev d 755 0 0' -p 'tmp d 1777 0 0' -p 'run d 755 0 0' \
    -e proc sys dev tmp in run builder var/lib/apt >/tmp/sq.log 2>&1 || { tail -5 /tmp/sq.log; fail "mksquashfs"; }
use_disk() { # use_disk DEVICE: the programs are run from it
    mkdir -p /m && mount -t squashfs -o ro "$1" /m || fail "mount the disk"
    for d in proc sys dev tmp run; do mkdir -p /$d; done
    # (Folders left out of the disk need a place to mount on.)
    [ -d /m/proc ] || fail "no /proc on the disk"
    for d in proc sys dev tmp run; do mount --bind /$d /m/$d || fail "bind $d"; done
}
use_disk /dev/vda
mount -t cgroup2 -o memory_recursiveprot cgroup2 /sys/fs/cgroup 2>/dev/null
mount --bind /sys/fs/cgroup /m/sys/fs/cgroup || fail "cgroups"
echo 1 >/proc/sys/kernel/yama/ptrace_scope 2>/dev/null
G=/sys/fs/cgroup
echo "+cpu +memory" >$G/cgroup.subtree_control || fail "no memory and processor shares in this kernel"

cat >/tmp/probe.py <<'P'
# Moves the pointer 50 times a second and asks where it is, straight at the
# display server; clicks a window's X; opens the Task Manager with its keys.
import sys, time, threading
from Xlib import X, XK, display
from Xlib.ext import xtest
secs = int(sys.argv[1]); label = sys.argv[2]
moves = display.Display(":5"); d = display.Display(":5"); root = d.screen().root
def windows(w=None, depth=0):
    try: children = (w or root).query_tree().children
    except Exception: return  # closed meanwhile
    for c in children:
        yield c
        if depth < 2: yield from windows(c, depth + 1)
def named(text):
    for w in windows():
        try:
            n = w.get_full_text_property(d.intern_atom("_NET_WM_NAME")) or w.get_wm_name() or ""
            if isinstance(n, bytes): n = n.decode("utf-8", "replace")
            if text in n and w.get_attributes().map_state == X.IsViewable: return w
        except Exception: pass
def at(w):
    g = w.get_geometry(); t = root.translate_coords(w, 0, 0)
    return t.x, t.y, g.width
def press(x, y):
    xtest.fake_input(d, X.MotionNotify, x=x, y=y); xtest.fake_input(d, X.ButtonPress, 1); xtest.fake_input(d, X.ButtonRelease, 1); d.sync()
waits = []; stop = False; pause = False
def move():
    r = moves.screen().root; i = 0
    while not stop:
        if pause: time.sleep(0.005); continue
        i += 1; t = time.monotonic()
        xtest.fake_input(moves, X.MotionNotify, x=300 + i % 200, y=600); r.query_pointer()
        took = time.monotonic() - t; waits.append(took); time.sleep(max(0, 0.02 - took))
clock = named("xclock")
if not clock: print("FAIL no clock window"); sys.exit(1)
x, y, w = at(clock)
th = threading.Thread(target=move, daemon=True); th.start()
end = time.monotonic() + secs
time.sleep(secs / 4)
def until(what, limit=20):
    t = time.monotonic()
    while time.monotonic() - t < limit:
        if what(): return time.monotonic() - t
        time.sleep(0.02)
    return None
pause = True; time.sleep(0.05); press(x + w - 10, y - 11); pause = False
closed = until(lambda: named("xclock") is None)
# The taskbar's own menu, by a right click where it's empty.
def shown():
    n = set()
    for w in windows():
        try:
            if w.get_attributes().map_state == X.IsViewable: n.add(w.id)
        except Exception: pass
    return n
pause = True; time.sleep(0.05); before = shown()
xtest.fake_input(d, X.MotionNotify, x=600, y=root.get_geometry().height - 12); xtest.fake_input(d, X.ButtonPress, 3); xtest.fake_input(d, X.ButtonRelease, 3); d.sync()
menu = until(lambda: shown() - before)
def key(sym, how): xtest.fake_input(d, how, d.keysym_to_keycode(sym))
for how in (X.KeyPress, X.KeyRelease): key(XK.XK_Escape, how)
d.sync(); time.sleep(0.2)
for s in (XK.XK_Control_L, XK.XK_Shift_L, XK.XK_Escape): key(s, X.KeyPress)
for s in (XK.XK_Escape, XK.XK_Shift_L, XK.XK_Control_L): key(s, X.KeyRelease)
d.sync(); pause = False
opened = until(lambda: named("Task Manager") is not None)
if "idle" in label:
    # File Explorer (here, one that notes which share it's in).
    for s, how in ((XK.XK_Super_L, X.KeyPress), (XK.XK_e, X.KeyPress), (XK.XK_e, X.KeyRelease), (XK.XK_Super_L, X.KeyRelease)): key(s, how)
    d.sync()
time.sleep(max(0, end - time.monotonic())); stop = True; th.join(5)
s = sorted(waits); ms = lambda v: "never" if v is None else "%.0f ms" % (v * 1000)
stuck = sum(v for v in s if v > 0.1)
print("RESULT %s: pointer usually %.1f ms, worst %s, stuck %.1f s in %d s; X closed it in %s; the taskbar's menu in %s; Task Manager open in %s"
      % (label, s[len(s) // 2] * 1000, ms(s[-1]), stuck, secs, ms(closed), ms(menu), ms(opened)))
if label.startswith("new"):
    def check(what, ok): print(("PASS " if ok else "FAIL ") + label + ": " + what)
    check("the pointer never waits half a second", s[-1] < 0.5)
    # (The program closes the window itself: with swap on a disk it may have
    # to be read back from there first.)
    limit = 10 if "disk" in label else 3
    check("X closes a window within %d seconds" % limit, closed is not None and closed < limit)
    check("the taskbar's menu opens within a second", menu is not None and menu < 1)
    check("the Task Manager opens within 3 seconds", opened is not None and opened < 3)
P

# in GROUP COMMAND...: started in that share of the computer.
in_group() { g=$1; shift; sh -c 'echo $$ >"$0/cgroup.procs"; exec "$@"' "$G/$g" "$@"; }
person() { in_group user chroot --userspec=1000:1000 --groups=1000 /m /usr/bin/env HOME=/tmp/home DISPLAY=:0 PATH=/usr/local/bin:/usr/bin:/bin "$@"; }
empty() { for g in user desktop; do [ -d $G/$g ] && echo 1 >$G/$g/cgroup.kill; done; sleep 2; rmdir $G/user $G/desktop 2>/dev/null; rm -f /tmp/.X*-lock /tmp/.X11-unix/*; sync; echo 3 >/proc/sys/vm/drop_caches; }
mkdir -p /tmp/home /tmp/.X11-unix && chown 1000:1000 /tmp/home && chmod 1777 /tmp /tmp/.X11-unix

# USB Kill, watching made-up ports and only noting: how long after something
# is plugged in it's set off, ten times over (it looks every 100 ms here,
# with no word from the kernel about made-up ones).
usbkill() { # usbkill LABEL
    mkdir -p $G/guard /etc/ferro /tmp/ports/usb/devices
    sed -n 's/^MemoryMin=//p' /in/heavy/ferroguard.slice >$G/guard/memory.min
    sed -n 's/^CPUWeight=//p' /in/heavy/ferroguard.slice >$G/guard/cpu.weight
    printf 'enabled = true\naction = note\ninterval_ms = 100\n' >/etc/ferro/usbkill.conf
    cp /in/ferro-usbkill /tmp/usbkill && chmod 755 /tmp/usbkill
    in_group guard env FERRO_USBKILL_SYS=/tmp/ports /tmp/usbkill watch &
    sleep 2
    worst=0 seen=0
    for i in 1 2 3 4 5 6 7 8 9 10; do
        rm -f /run/ferro/usbkill-last
        d=/tmp/ports/usb/devices/1-$i
        mkdir /tmp/new && echo dead >/tmp/new/idVendor && echo beef >/tmp/new/idProduct && echo $i >/tmp/new/devnum
        mv /tmp/new $d
        sleep 1
        [ -e /run/ferro/usbkill-last ] || continue
        seen=$((seen + 1))
        # By the times on the files, not this script's (it's held up itself).
        took=$((($(stat -c %.9Y /run/ferro/usbkill-last | tr -d .) - $(stat -c %.9Z $d | tr -d .)) / 1000000))
        [ $took -gt $worst ] && worst=$took
    done
    k=$(pgrep -x usbkill | head -n1)
    echo "RESULT $1: USB Kill set off $seen of 10 times, at the latest after $worst ms; real-time threads: $(ps -L -o cls= -p "$k" | grep -c RR)"
    [ $seen = 10 ] && [ $worst -lt 400 ] && [ "$(ps -L -o cls= -p "$k" | grep -c RR)" -gt 0 ] && echo "PASS $1: USB Kill isn't held up" || echo "FAIL $1: USB Kill is held up"
    kill -9 "$k"; rm -rf /tmp/ports /run/ferro/usbkill-watching /etc/ferro/usbkill.conf
}

round() { # round LABEL old|new idle|full|packed (compressed memory full too)|disk
    mkdir -p $G/user $G/desktop
    if [ "$2" = new ]; then
        # As systemd sets them from these files.
        sed -n 's/^MemoryMin=//p' /in/heavy/ferrodesktop.slice >$G/desktop/memory.min
        sed -n 's/^CPUWeight=//p' /in/heavy/ferrodesktop.slice >$G/desktop/cpu.weight
        sed -n 's/^MemorySwapMax=//p' /in/heavy/ferrodesktop.slice >$G/desktop/memory.swap.max
        limits=$(FERRO_USER_SLICE=$G/user /usr/local/lib/ferro-heavy/ferro-reserve --print)
        echo "${limits% *}" | sed 's/infinity/max/' >$G/user/memory.high
        echo "${limits#* }" | sed 's/infinity/max/' >$G/user/memory.max
        echo "the person's programs may use: $limits (memory.min $(cat $G/desktop/memory.min))"
    else
        mount --bind /m/opt/old /m/usr/local/bin || fail "bind the old ones"
    fi
    rm -f /tmp/auth; : >/tmp/auth; xauth -q -f /tmp/auth add :5 . "$(mcookie)"
    in_group desktop chroot /m /usr/lib/xorg/Xorg :5 -config /etc/X11/dummy.conf -logfile /tmp/xorg.log -auth /tmp/auth -nolisten tcp -noreset -sharevts vt1 >/tmp/x.out 2>&1 &
    for _ in $(seq 40); do [ -S /tmp/.X11-unix/X5 ] && break; sleep 0.25; done
    [ -S /tmp/.X11-unix/X5 ] || { tail -20 /tmp/x.out /tmp/xorg.log; fail "Xorg"; }
    in_group desktop chroot /m /usr/local/bin/ferro-xgate serve --display 0 --upstream 5 --auth /tmp/auth --uid 1000 >/tmp/gate-$2.log 2>&1 &
    for _ in $(seq 40); do [ -S /tmp/.X11-unix/X0 ] && break; sleep 0.25; done
    person ferro-wm >/tmp/wm.log 2>&1 &
    sleep 3
    person xclock -geometry 200x200 >/dev/null 2>&1 &
    sleep 3
    wm=$(pgrep -x ferro-wm | tail -n1)
    [ -n "$wm" ] || { cat /tmp/gate-$2.log /tmp/wm.log; fail "ferro-wm"; }
    if [ "$2" = new ]; then
        grep "held in memory" /tmp/gate-new.log
        [ "$(ps -o ni= -p "$wm" | tr -d ' ')" = -10 ] && echo "PASS the window manager goes ahead" || echo "FAIL the window manager's place: $(ps -o ni= -p "$wm")"
        [ "$(awk '/VmLck/ { print $2 }' /proc/$wm/status)" -gt 1000 ] && echo "PASS the window manager stays in memory" || echo "FAIL the window manager can be pushed out"
        [ "$(cat /proc/$wm/cgroup)" = 0::/desktop ] && echo "PASS the window manager is in the desktop's share" || echo "FAIL the window manager's share: $(cat /proc/$wm/cgroup)"
        clock=$(pgrep -x xclock)
        [ "$(ps -o ni= -p "$clock" | tr -d ' ')" = 0 ] && echo "PASS a program is ordinary" || echo "FAIL a program's place: $(ps -o ni= -p "$clock")"
    fi
    if [ "$3" != idle ]; then
        rm -f /tmp/home/held /tmp/home/held.new
        for _ in 1 2 3 4 5 6 7 8; do person sh -c 'while :; do :; done' & done
        for _ in 1 2; do person sh -c 'while :; do cat /usr/lib/x86_64-linux-gnu/*.so* /usr/bin/* >/dev/null 2>&1; done' & done
        if [ "$3" = disk ]; then
            for _ in 1 2 3 4 5 6 7 8; do person python3 /tmp/thrash.py 480 >/dev/null 2>&1 & done
        else
            person python3 /tmp/hog.py >/dev/null 2>&1 &
        fi
        # Until it's full.
        for _ in $(seq 60); do
            hot=$(awk '/^high/ { print $2 }' $G/user/memory.events)
            [ "$(awk '/MemAvailable/ { print int($2 / 1024) }' /proc/meminfo)" -lt 200 ] || [ "$hot" -gt 0 ] && break
            sleep 0.5
        done
        if [ "$3" = packed ]; then
            for _ in $(seq 240); do
                [ "$(awk '/^SwapFree/ { print int($2 / 1024) }' /proc/meminfo)" -lt 150 ] || [ "$(awk '{ print ($3 > $4 * 0.95) }' /sys/block/zram0/mm_stat)" = 1 ] && break
                [ "$(pgrep -fc "hog.py|thrash.py")" -gt 0 ] || break
                sleep 0.5
            done
        fi
        if [ "$3" = disk ]; then
            # Until the compressed memory is full and the disk is being used.
            for _ in $(seq 120); do
                [ "$(awk '$2 == "file" { print int($4 / 1024) }' /proc/swaps)" -gt 300 ] && break
                sleep 0.5
            done
            cat /proc/swaps
            python3 /tmp/where.py 24 &
        fi
        echo "before the test: $(awk '/MemAvailable/ { print int($2 / 1024) }' /proc/meminfo) MB free, filling: $(pgrep -fc "hog.py|thrash.py")"
        [ "$(pgrep -fc "hog.py|thrash.py")" -gt 0 ] || echo "FAIL nothing is filling the memory"
    fi
    XAUTHORITY=/tmp/auth timeout 120 python3 /tmp/probe.py 24 "$1" || echo "FAIL $1: the probe didn't finish"
    if [ "$2" = new ] && [ "$3" = idle ]; then
        [ "$(cat /tmp/home/share 2>/dev/null)" = 0::/user ] && echo "PASS what the window manager starts is in the person's share" || echo "FAIL the share of what the window manager starts: $(cat /tmp/home/share 2>&1)"
        ls -l /proc/$(pgrep -f "sleep 300" | head -n1)/fd 2>/dev/null | grep -q cgroup && echo "FAIL it was handed the list of the share" || echo "PASS it isn't handed the list of the share"
    fi
    [ "$2" = new ] && usbkill "$1"
    if [ "$2" = new ] && [ "$3" != idle ]; then
        t=$(pgrep -x ferro-taskmgr)
        grep -q /desktop "/proc/$t/cgroup" 2>/dev/null && echo "PASS the Task Manager is in the desktop's share" || echo "FAIL the Task Manager's share: $(cat /proc/$t/cgroup 2>&1)"
        grep -E "ferro-taskmgr .*(connected)" /tmp/gate-new.log | grep -q "looked at" && echo "PASS the Task Manager isn't trusted with the screen" || echo "FAIL the Task Manager is trusted"
    fi
    echo "free $(awk '/MemAvailable/ { print int($2 / 1024) }' /proc/meminfo) MB; hog running: $(pgrep -fc "hog.py|thrash.py"); $(tr '\n' ' ' <$G/user/memory.events)"
    [ "$3" = idle ] || echo "RESULT $1: the filling program held $(cat /tmp/home/held 2>/dev/null) MB"
    if grep -q zram0 /proc/swaps; then
        awk -v l="$1" '{ printf "RESULT %s: %d MB kept in %d MB of at most %d\n", l, $1 / 1048576, $3 / 1048576, $4 / 1048576 }' /sys/block/zram0/mm_stat
        [ "$(cat $G/desktop/memory.swap.current)" = 0 ] && echo "PASS $1: nothing of the desktop's is compressed" || echo "FAIL $1: the desktop has $(cat $G/desktop/memory.swap.current) bytes compressed"
    fi
    dmesg 2>/dev/null | grep -iE "out of memory|killed process" | tail -n4
    dmesg -C 2>/dev/null
    empty
    [ "$2" = old ] && umount /m/usr/local/bin
    return 0
}
only=$(cat /in/only 2>/dev/null)
if [ "$only" != disk ]; then
[ -d /in/old ] && round "old, full" old full
round "new, idle" new idle
round "new, full" new full
plain=$(cat /tmp/home/held)
before=$(FERRO_USER_SLICE=/nowhere /usr/local/lib/ferro-heavy/ferro-reserve --print)
/usr/local/lib/ferro-heavy/ferro-compress || echo "FAIL ferro-compress"
cat /proc/swaps /sys/block/zram0/comp_algorithm
grep -q '^/dev/zram0 ' /proc/swaps && echo "PASS memory is compressed" || echo "FAIL memory isn't compressed"
after=$(FERRO_USER_SLICE=/nowhere /usr/local/lib/ferro-heavy/ferro-reserve --print)
echo "the reserve before: $before; with it: $after"
[ "${after% *}" != infinity ] && [ $((${before% *} - ${after% *})) -gt $((400 << 20)) ] && echo "PASS the reserve allows for it" || echo "FAIL the reserve doesn't allow for it"
/usr/local/lib/ferro-heavy/ferro-compress && [ "$(wc -l </proc/swaps)" = 2 ] && echo "PASS a second time changes nothing" || echo "FAIL a second time"
round "new, compressed, filling" new full
round "new, compressed, full" new packed
[ "$(cat /tmp/home/held)" -gt "$plain" ] && echo "PASS programs hold more: $(cat /tmp/home/held) MB, $plain without" || echo "FAIL programs hold no more: $(cat /tmp/home/held) MB, $plain without"
swapoff /dev/zram0; echo 1 >/sys/block/zram0/reset
fi

# The owner's own: see the top. The kernel's settings are FerroOS's.
sed -n 's/^\(vm\.[a-z_]*\) = \([0-9]*\)$/\1 \2/p' /in/heavy/harden.sh | while read -r k v; do echo "$v" >"/proc/sys/$(echo "$k" | tr . /)"; done
modprobe zram num_devices=1 2>/dev/null
echo zstd >/sys/block/zram0/comp_algorithm
echo $(($(awk '/^MemTotal/ { print $2 }' /proc/meminfo) / 4 / 4 * 4096)) >/sys/block/zram0/disksize
mkswap /dev/zram0 >/dev/null && swapon -p 100 /dev/zram0 || fail "their compressed memory"
head -c 32 /dev/urandom >/tmp/key
cryptsetup open --type plain --cipher aes-xts-plain64 --key-size 256 --key-file /tmp/key /dev/vdb crypt </dev/null || fail "an encrypted disk"
half=$(($(blockdev --getsz /dev/mapper/crypt) / 4))
dmsetup create programs --table "0 $half linear /dev/mapper/crypt 0" && dmsetup create swap --table "0 $((half * 3)) linear /dev/mapper/crypt $half" || fail "its two halves"
# (Nothing here makes their names in /dev by itself.)
dmsetup mknodes; [ -b /dev/mapper/programs ] && [ -b /dev/mapper/swap ] || fail "the names of its two halves"
umount -R /m && dd if=/dev/vda of=/dev/mapper/programs bs=1M count=$((half / 2048)) conv=fsync 2>/dev/null
use_disk /dev/mapper/programs
mount --bind /sys/fs/cgroup /m/sys/fs/cgroup
mkfs.ext4 -q /dev/mapper/swap && mkdir -p /swap && mount /dev/mapper/swap /swap && fallocate -l 1536M /swap/file && chmod 600 /swap/file && mkswap /swap/file >/dev/null && swapon /swap/file || fail "a swap file"
round "new, swap on a disk" new disk
echo "== done"
