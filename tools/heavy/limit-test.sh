#!/bin/sh
# The limits test VM's job, run by `cargo xtask limit-test` inside the
# minimal Debian that tools/vm/init.sh installs: a second Debian is started
# in it with its own systemd (systemd-nspawn), where ferro-limit (the Task
# Manager's priority and limits), ferro-tmp-clean and the desktop's share
# work on real programs. Prints PASS/FAIL lines.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    systemd systemd-sysv systemd-container dbus procps python3 sudo libpam-systemd dbus-user-session >>/tmp/apt.log 2>&1 || { tail -20 /tmp/apt.log; fail "apt-get install"; }
useradd -m -u 1000 -s /bin/sh person && useradd -m -u 1001 -s /bin/sh other || fail "useradd"
C=/srv/c
mkdir -p $C
tar -C / --one-file-system --exclude=./srv --exclude=./in --exclude=./builder --exclude=./var/cache/apt -cf - . | tar -C $C -xf - || fail "copy"
install -D -m 755 -t $C/usr/local/sbin /in/heavy/ferro-limit /in/heavy/ferro-tmp-clean
install -D -m 755 -t $C/usr/local/lib/ferro-heavy /in/heavy/ferro-reserve /in/heavy/ferro-compress
install -m 644 -t $C/etc/systemd/system /in/heavy/ferrodesktop.slice /in/heavy/ferroguard.slice /in/heavy/ferro-usbkill.service /in/heavy/ferro-vpn-watch.service /in/heavy/ferro-tmp-clean.service /in/heavy/ferro-tmp-clean.timer
# The guards, standing in for themselves.
for g in ferro-usbkill ferro-vpn; do printf '#!/bin/sh\nexec sleep infinity\n' >$C/usr/local/sbin/$g; chmod 755 $C/usr/local/sbin/$g; done
# The logon's own service, with the drop-in, standing in for the desktop.
printf '[Service]\nExecStart=/bin/sleep infinity\n[Install]\nWantedBy=multi-user.target\n' >$C/etc/systemd/system/ferro-logon.service
install -D -m 644 /in/heavy/ferro-logon-share.conf $C/etc/systemd/system/ferro-logon.service.d/60-ferro-share.conf
chroot $C systemctl enable ferro-logon.service ferro-usbkill.service ferro-vpn-watch.service ferro-tmp-clean.timer >/dev/null 2>&1 || fail "enable"
cat >$C/etc/systemd/system/the-test.service <<'U'
[Unit]
After=ferro-logon.service dbus.service
[Service]
Type=oneshot
ExecStart=/bin/sh /the-test.sh
StandardOutput=file:/the-test.out
StandardError=file:/the-test.out
ExecStopPost=/bin/systemctl --no-block poweroff
[Install]
WantedBy=multi-user.target
U
cat >$C/the-test.sh <<'T'
check() { if [ "$2" = "$3" ]; then echo "PASS $1"; else echo "FAIL $1: got '$2', wanted '$3'"; fi; }
L=/usr/local/sbin/ferro-limit
as() { (umask 077; SUDO_UID=1000 $L "$@" 2>&1); } # (FerroOS's umask, as sudo passes on.)
person() { setpriv --reuid 1000 --regid 1000 --clear-groups "$@"; }
G=/sys/fs/cgroup
nice_of() { ps -o ni= -p "$1" | tr -d ' '; }
n=$(getconf _NPROCESSORS_ONLN)

echo "== the desktop's share"
s=$(systemctl show -p MainPID --value ferro-logon.service)
check "the logon runs in the desktop's share" "$(sed 's/^0:://' /proc/$s/cgroup)" /ferrodesktop.slice/ferro-logon.service
check "its memory is kept" "$(cat $G/ferrodesktop.slice/memory.min) $(cat $G/ferrodesktop.slice/ferro-logon.service/memory.min)" "402653184 402653184"
check "it goes ahead" "$(cat $G/ferrodesktop.slice/cpu.weight)" 1000
check "for the disk too" "$(systemctl show -p IOWeight --value ferrodesktop.slice)" 1000

echo "== the reserve"
/usr/local/lib/ferro-heavy/ferro-reserve || echo "FAIL ferro-reserve"
h=$(cat $G/user.slice/memory.high); m=$(cat $G/user.slice/memory.max)
t=$(awk '$1 == "MemTotal:" { print $2 * 1024 }' /proc/meminfo)
check "programs leave some memory" "$([ "$h" -lt "$m" ] && [ "$m" -lt "$t" ] && echo yes)" yes
# After a day's use, most of what the programs' share holds is files kept in
# case they're read again: the numbers of a 32 GB PC up for a week.
mkdir -p /tmp/day
echo 23049109504 >/tmp/day/memory.current
printf 'anon 2609909760\nfile 17298395136\nshmem 2271768576\ninactive_file 8686559232\nactive_file 6340132864\nslab_reclaimable 2980834456\n' >/tmp/day/memory.stat
printf 'MemTotal: 32034144 kB\nMemFree: 5487544 kB\nMemAvailable: 23140156 kB\n' >/tmp/day/meminfo
check "and still do after a day's use" "$(FERRO_USER_SLICE=/tmp/day FERRO_MEMINFO=/tmp/day/meminfo /usr/local/lib/ferro-heavy/ferro-reserve --print)" "$(((23049109504 - 8686559232 - 6340132864 - 2980834456) / 1024 * 1024 + (23140156 - 786432) * 1024)) $(((23049109504 - 8686559232 - 6340132864 - 2980834456) / 1024 * 1024 + (23140156 - 393216) * 1024))"
# With compressed memory, what that may still take is set aside too.
printf 'Filename Type Size Used Priority\n/dev/zram0 partition 1 0 100\n' >/tmp/day/swaps
mkdir -p /tmp/day/zram0
echo 3221225472 >/tmp/day/zram0/disksize
echo "0 0 104857600 1073741824 0 0 0 0 0" >/tmp/day/zram0/mm_stat
one=$(FERRO_USER_SLICE=/tmp/day FERRO_MEMINFO=/tmp/day/meminfo FERRO_SWAPS=/dev/null /usr/local/lib/ferro-heavy/ferro-reserve --print)
two=$(FERRO_USER_SLICE=/tmp/day FERRO_MEMINFO=/tmp/day/meminfo FERRO_SWAPS=/tmp/day/swaps FERRO_BLOCKS=/tmp/day /usr/local/lib/ferro-heavy/ferro-reserve --print)
check "compressed memory is allowed for" "$((${one% *} - ${two% *})) $((${one#* } - ${two#* }))" "$((924 << 20)) $((924 << 20))"
# (The person's own, with no limit set: half of what it holds. And a swap
# file beside it takes no memory.)
echo "0 0 104857600 0 0 0 0 0 0" >/tmp/day/zram0/mm_stat
echo "/swapfile file 16777212 0 -2" >>/tmp/day/swaps
two=$(FERRO_USER_SLICE=/tmp/day FERRO_MEMINFO=/tmp/day/meminfo FERRO_SWAPS=/tmp/day/swaps FERRO_BLOCKS=/tmp/day /usr/local/lib/ferro-heavy/ferro-reserve --print)
check "and the person's own" "$((${one% *} - ${two% *})) $((${one#* } - ${two#* }))" "$((1436 << 20)) $((1436 << 20))"
printf 'MemTotal: 8000000 kB\n' >/tmp/day/small
check "compressed memory: half, in at most a sixth" "$(FERRO_MEMINFO=/tmp/day/small /usr/local/lib/ferro-heavy/ferro-compress --print)" "$((4000000 << 10)) $((1333332 << 10))"
check "nothing of the desktop's or the guards' is compressed" "$(systemctl show -p MemorySwapMax --value ferrodesktop.slice) $(systemctl show -p MemorySwapMax --value ferroguard.slice)" "0 0"
# An update, with the desktop started before it had a share of its own.
systemctl set-property --runtime user.slice MemoryHigh=infinity MemoryMax=infinity
mv /etc/systemd/system/ferro-logon.service.d /tmp/logon.d; systemctl daemon-reload; systemctl restart ferro-logon.service
check "an older desktop runs among the services" "$(sed 's/^0:://' /proc/$(systemctl show -p MainPID --value ferro-logon.service)/cgroup)" /system.slice/ferro-logon.service
mv /tmp/logon.d /etc/systemd/system/ferro-logon.service.d; systemctl daemon-reload
/usr/local/lib/ferro-heavy/ferro-reserve --running
check "updated: programs are held back at once" "$([ "$(cat $G/user.slice/memory.max)" -lt "$t" ] && echo yes)" yes
check "and its memory is kept where it runs" "$(cat $G/system.slice/memory.min) $(cat $G/system.slice/ferro-logon.service/memory.min)" "402653184 402653184"
systemctl set-property --runtime user.slice MemoryHigh=$((t / 2)) MemoryMax=$((t / 2 + (64 << 20)))
/usr/local/lib/ferro-heavy/ferro-reserve --running
check "a limit already there stays" "$(cat $G/user.slice/memory.high)" "$((t / 2 / 4096 * 4096))"
/usr/local/lib/ferro-heavy/ferro-reserve
systemctl set-property --runtime system.slice MemoryMin=0 CPUWeight=100
systemctl restart ferro-logon.service
s=$(systemctl show -p MainPID --value ferro-logon.service)
check "restarted: in its own share" "$(sed 's/^0:://' /proc/$(systemctl show -p MainPID --value ferro-logon.service)/cgroup)" /ferrodesktop.slice/ferro-logon.service

echo "== priority"
systemd-run -q --slice=user-1000.slice --unit=app --uid=1000 /bin/sh -c 'sleep 600 & while :; do :; done'
systemd-run -q --slice=user-1001.slice --unit=other --uid=1001 /bin/sleep 600
sleep 1
a=$(systemctl show -p MainPID --value app); k=$(pgrep -P $a sleep); o=$(systemctl show -p MainPID --value other)
as priority high $a $k; check "high, it and what it started" "$(nice_of $a) $(nice_of $k)" "-4 -4"
as priority lowest $a; check "lowest" "$(nice_of $a)" 19
as priority normal $a; check "and back to normal" "$(nice_of $a)" 0
check "not another account's" "$(as priority high $o) $(nice_of $o)" "ferro-limit: $o belongs to the system or another account 0"
check "not the system's" "$(as priority high 1) $(nice_of 1)" "ferro-limit: 1 belongs to the system or another account 0"
check "nothing but a number" "$(as priority high '1;id')" "ferro-limit: not a process number: 1;id"
cp /bin/sleep /usr/local/bin/ferro-wm; person /usr/local/bin/ferro-wm 600 & sleep 0.5; w=$(pgrep -x ferro-wm)
check "not the desktop's own" "$(as priority lowest $w) $(nice_of $w)" "ferro-limit: $w is part of the desktop 0"

echo "== CPU load"
load() { b=$(awk '{ print $14 + $15 }' /proc/$1/stat); sleep 4; e=$(awk '{ print $14 + $15 }' /proc/$1/stat); echo $(((e - b) / 4)); }
as cpu 10 $a $k; sleep 1
check "in a scope of its own" "$(sed 's/^0:://; s/ferro-limit-.*/ferro-limit/' /proc/$a/cgroup)" /user.slice/user-1000.slice/ferro-limit
v=$(load $a); want=$((10 * n))
echo "   uses $v% of a core, wanted about $want%"
check "held to it" "$([ $v -ge $((want - 6)) ] && [ $v -le $((want + 6)) ] && echo yes)" yes
as cpu 25 $a $k; sleep 1; check "changed" "$(cut -d' ' -f1 $G$(sed 's/^0:://' /proc/$a/cgroup)/cpu.max)" "$((25 * n * 1000))"
as cpu none $a $k; sleep 1; f=$G$(sed 's/^0:://' /proc/$a/cgroup)/cpu.max
# (With no limit left there, the kernel's file for it goes too.)
check "no limit again" "$([ -f "$f" ] && cut -d' ' -f1 "$f" || echo max)" max
v=$(load $a); check "and it runs free" "$([ $v -gt 80 ] && echo yes)" yes
check "not over 100" "$(as cpu 101 $a | head -n1 | cut -d" " -f1)" ferro-limit

echo "== cores for all"
mask() { awk '$1 == "Cpus_allowed_list:" { print $2 }' "/proc/$1/status"; }
as cores 0 all; check "one core" "$(cat $G/user.slice/cpuset.cpus.effective) $(cat $G/system.slice/cpuset.cpus.effective)" "0 0"
check "the desktop has them all" "$(cat $G/ferrodesktop.slice/cpuset.cpus.effective)" "0-$((n - 1))"
check "a program is held to it" "$(mask $a)" 0
check "kept" "$(cat /var/lib/ferro/cores)" 0
systemctl set-property --runtime user.slice AllowedCPUs=; $L apply; check "set again at startup" "$(cat $G/user.slice/cpuset.cpus.effective)" 0
systemd-run -q --slice=user-1000.slice --unit=wm --uid=1000 /usr/local/bin/ferro-wm 600; sleep 0.5; x=$(systemctl show -p MainPID --value wm)
as cores 0 1; check "the desktop on one of its own" "$(cat $G/ferrodesktop.slice/cpuset.cpus.effective) $(mask $x) $(mask $s)" "1 1 1"
check "and programs and services not" "$(mask $a) $(mask $k) $(cat $G/system.slice/cpuset.cpus.effective)" "0 0 0"
check "no such core" "$(as cores 0 $n)" "ferro-limit: there's no such core"
long=$(seq -s , 0 2 1600); check "a big computer's long list is read, not refused as one" "$(as cores "$long" all)" "ferro-limit: there's no such core"
check "nothing but a list" "$(as cores '0;id' all | head -n1 | cut -c1-20)" "$(as nonsense | head -n1 | cut -c1-20)"
as cores all all; check "all again, and nothing kept" "$(cat $G/user.slice/cpuset.cpus.effective) $(mask $a) $(mask $x) $(ls /var/lib/ferro/cores /var/lib/ferro/desktop-cores 2>/dev/null)" "0-$((n - 1)) 0-$((n - 1)) 0-$((n - 1)) "

echo "== cores for all, logged in, asked as the Task Manager does"
echo "person ALL=(root) NOPASSWD: $L priority *, $L cpu *, $L keep *, $L unfreeze *, $L cores *, $L load *, $L speed *" >/etc/sudoers.d/60-ferro-limit
chmod 440 /etc/sudoers.d/60-ferro-limit; echo "127.0.1.1 $(hostname)" >>/etc/hosts
systemctl start user@1000.service; check "the person's own services run" "$(systemctl is-active user@1000.service)" active
asks() { person sudo -n $L "$@" 2>&1; }
U=$G/user.slice/user-1000.slice/user@1000.service
for want in "0 all" "all 1" "0 1" "1 0" "all all"; do check "cores $want" "$(asks cores $want)" ""; done
asks cores 0 1; check "their own services too" "$(cat $U/cpuset.cpus.effective)" 0
check "load" "$(asks load 90)$(asks load none)" ""
asks cores all all
as cores 0 all; mv /usr/bin/systemctl /usr/bin/systemctl.real; printf '#!/bin/sh\necho "systemctl: refused" >&2; exit 1\n' >/usr/bin/systemctl; chmod 755 /usr/bin/systemctl
check "refused: says why" "$(asks cores 1 all | tr '\n' ' ')" "systemctl: refused ferro-limit: couldn't be set "
check "and the choice before is kept" "$(cat /var/lib/ferro/cores)" 0
mv -f /usr/bin/systemctl.real /usr/bin/systemctl; as cores all all

echo "== load for all"
# What all of a person's programs use together, which is what's limited: one
# of them alone gets less when the others run too.
used() { awk '$1 == "usage_usec" { print $2 }' $G/user.slice/cpu.stat; }
held() { awk '$1 == "nr_throttled" { print $2 }' $G/user.slice/cpu.stat; }
stolen() { awk '$1 == "cpu0" { print $9 }' /proc/stat; }
as cores 0 all; as load 50; sleep 1
b=$(used) t=$(date +%s%N) h=$(held) st=$(stolen); sleep 6; e=$(used) t2=$(date +%s%N)
v=$(((e - b) * 100000 / (t2 - t)))
echo "   they use $v% of the one core, wanted about 50% (stopped $(($(held) - h)) times, $((($(stolen) - st) / 6))% taken by the computer the VM is on)"
check "held to it" "$([ $v -ge 42 ] && [ $v -le 56 ] && echo yes)" yes
for g in ferro-usbkill ferro-vpn-watch; do
    p=$(systemctl show -p MainPID --value $g)
    check "$g: outside the limits, and first" "$(sed 's/^0:://' /proc/$p/cgroup) $(mask $p) $(cat $G/ferroguard.slice/cpu.max | cut -d' ' -f1) $(cat $G/ferroguard.slice/cpu.weight) $(cat $G/ferroguard.slice/memory.min)" "/ferroguard.slice/$g.service 0-$((n - 1)) max 10000 50331648"
done
check "never picked when memory runs out" "$(cat /proc/$(systemctl show -p MainPID --value ferro-usbkill)/oom_score_adj)" -1000
for _ in 1 2 3 4 5 6 7 8; do systemctl kill -s KILL ferro-usbkill; sleep 1.3; done
check "always started again" "$(systemctl is-active ferro-usbkill)" active
as load none; as cores all all; check "no limit again" "$(cut -d' ' -f1 $G/user.slice/cpu.max) $(ls /var/lib/ferro/load 2>/dev/null)" "max "

echo "== top speed"
# The virtual machine's processor has none to set: files stand in for it.
export FERRO_CPU=/tmp/cpu; mkdir -p $FERRO_CPU/cpufreq/policy0 $FERRO_CPU/cpufreq/policy1; echo 1 >$FERRO_CPU/cpufreq/boost
for p in 0 1; do echo 4000000 | tee $FERRO_CPU/cpufreq/policy$p/cpuinfo_max_freq >$FERRO_CPU/cpufreq/policy$p/scaling_max_freq; done
speeds() { cat $FERRO_CPU/cpufreq/boost $FERRO_CPU/cpufreq/policy*/scaling_max_freq | tr '\n' ' '; }
as speed noturbo; check "no turbo" "$(speeds)" "0 4000000 4000000 "
as speed 50; check "half" "$(speeds) $(cat /var/lib/ferro/speed)" "0 2000000 2000000  50"
echo 1 >$FERRO_CPU/cpufreq/boost; $L apply; check "set again at startup" "$(speeds)" "0 2000000 2000000 "
as speed full; check "full again, and nothing kept" "$(speeds)$(ls /var/lib/ferro/speed 2>/dev/null)" "1 4000000 4000000 "
FERRO_CPU=/nowhere; check "one that can't be set says so" "$(as speed 50)" "ferro-limit: this processor's speed can't be set"; unset FERRO_CPU

echo "== kept for one"
cat >/tmp/takes.py <<'P'
import time
held = []
while len(held) < 400:
    held.append(bytearray(b"x" * (4 << 20))); open("/tmp/takes.count", "w").write(str(len(held))); time.sleep(0.01)
time.sleep(600)
P
cat >/tmp/waits.py <<'P'
import os, time
while not os.path.exists("/tmp/go"): time.sleep(0.1)
held = []
while len(held) < 100:
    held.append(bytearray(b"x" * (4 << 20))); open("/tmp/waits.count", "w").write(str(len(held)))
time.sleep(600)
P
systemctl set-property --runtime user.slice MemoryHigh=$((1400 << 20)) MemoryMax=$((1600 << 20))
systemd-run -q --slice=user-1000.slice --unit=mine --uid=1000 python3 /tmp/waits.py; sleep 1
q=$(systemctl show -p MainPID --value mine)
as keep memory 512 $q; as keep cores 1 $q
check "noted, for the Task Manager" "$(person cut -d' ' -f1,3 /run/ferro/kept/$(sed 's/.*\///' /proc/$q/cgroup))" "512 1"
check "the others' memory is less by that" "$(($(cat $G/user.slice/user-1000.slice/memory.high) / 1024))" "$((1400 * 1024 - $(cat /run/ferro/kept/*.scope | cut -d' ' -f2)))"
check "and their cores" "$(cat $G/user.slice/user-1000.slice/cpuset.cpus.effective) $(cat $G/system.slice/cpuset.cpus.effective)" "0 0"
check "it has its own, and may use theirs" "$(awk '$1 == "Cpus_allowed_list:" { print $2 }' /proc/$q/status)" "0-$((n - 1))"
check "too much is refused" "$(as keep memory 1200 $q)" "ferro-limit: not enough memory is free"
check "so are all the cores" "$(as keep cores $n $q)" "ferro-limit: half of the cores at least stay everyone's"
check "not another account's" "$(as keep memory 64 $o)" "ferro-limit: $o belongs to the system or another account"
as cpu 25 $q; sleep 1; check "a load limit works on it too" "$(cut -d' ' -f1 $G$(sed 's/^0:://' /proc/$q/cgroup)/cpu.max)" "$((25 * n * 1000))"; as cpu none $q
systemd-run -q --slice=user-1000.slice --unit=takes --uid=1000 python3 /tmp/takes.py
sleep 12; echo "   another program wanted 1600 MB, took $(($(cat /tmp/takes.count) * 4)) and is held there"
check "others can't take it" "$([ $(($(cat /tmp/takes.count) * 4)) -lt 1000 ] && echo yes)" yes
touch /tmp/go; sleep 6; echo "   it took $(($(cat /tmp/waits.count) * 4)) of 400 MB meanwhile"
check "it still gets its own" "$(cat /tmp/waits.count)" 100
systemctl stop takes; kill $q; sleep 2
check "given back when it ends" "$(cat $G/user.slice/user-1000.slice/memory.high) $(cat $G/user.slice/user-1000.slice/cpuset.cpus.effective) $(ls /run/ferro/kept)" "max 0-$((n - 1)) "
check "and to services" "$(cat $G/system.slice/cpuset.cpus.effective)" "0-$((n - 1))"

echo "== unfreeze"
cat >/tmp/frozen.py <<'P'
import time
held = []
while True:
    held.append(bytearray(b"x" * (4 << 20))); open("/tmp/frozen.count", "w").write(str(len(held))); time.sleep(0.05)
P
systemctl set-property --runtime user.slice MemoryHigh=$(($(cat $G/user.slice/memory.current) + (64 << 20))) MemoryMax=infinity
systemd-run -q --slice=user-1000.slice --unit=frozen --uid=1000 python3 /tmp/frozen.py
sleep 8
z=$(systemctl show -p MainPID --value frozen); c1=$(cat /tmp/frozen.count); sleep 3; c2=$(cat /tmp/frozen.count)
echo "   $((c2 - c1)) steps in 3 seconds, its memory full"
as unfreeze $z; sleep 1; c3=$(cat /tmp/frozen.count); sleep 3; c4=$(cat /tmp/frozen.count)
echo "   $((c4 - c3)) steps in 3 seconds, unfrozen"
check "it runs again" "$([ $((c4 - c3)) -gt $((2 * (c2 - c1) + 4)) ] && echo yes)" yes
check "from the desktop's share" "$(sed 's/^0:://; s/ferro-unfreeze-.*/x/' /proc/$z/cgroup)" /ferrodesktop.slice/x
check "with a limit" "$([ "$(cat $G$(sed 's/^0:://' /proc/$z/cgroup)/memory.high)" -le $((384 << 20)) ] && echo yes)" yes
sleep 10
check "a second one waits its turn" "$(as unfreeze $a)" "ferro-limit: another program has been unfrozen: close it first"
kill $z

echo "== temporary files"
systemctl set-property --runtime user.slice MemoryHigh=infinity
F=/run/t; mkdir -p $F; mount -t tmpfs -o size=100m,mode=1777,strictatime tmpfs $F
export FERRO_TMP=$F
mkf() { person sh -c "mkdir -p '$F/$(dirname "$1")'; head -c ${2}M /dev/zero >'$F/$1'"; }
# An hour's use can't be waited for: the clock is put forward instead.
later() { date -s "@$(($(date +%s) + $1 * 3600))" >/dev/null; }
date -s "+0 seconds" >/dev/null 2>&1 || echo "FAIL the clock can't be moved here"
mkf old/big 40; mkf old/open 1; mkf 'odd [name] "x"/open' 1; mkf 'odd [name] "x"/idle' 1
person sh -c "ln -s /etc/passwd $F/link; mkdir $F/work; cd $F/work; exec sleep 700" & sleep 0.3
person sh -c "exec tail -f $F/old/open" >/dev/null 2>&1 &
person sh -c "exec tail -f '$F/odd [name] \"x\"/open'" >/dev/null 2>&1 &
sleep 0.5
later 30
ferro-tmp-clean; check "not half full: nothing goes, however old" "$(ls $F/old | tr '\n' ' ')" "big open "
mkf new/big 15
ferro-tmp-clean; check "half full: a day old goes, in use and new stay" "$(cd $F; find . -type f | sort | tr '\n' ' ')" './new/big ./odd [name] "x"/open ./old/open '
check "a folder worked in stays" "$(ls -d $F/work)" $F/work
check "what a link led to stays" "$(ls /etc/passwd)" /etc/passwd
mkf mid/a 30; later 7; mkf new/b 40
ferro-tmp-clean; check "three quarters: 6 hours" "$(ls $F/mid $F/new 2>/dev/null | tr '\n' ' ')" "$F/new: b "
rm -rf $F/new; mkf now/a 95
ferro-tmp-clean; check "in use just now: stays, though full" "$(ls $F/now)" a
unset FERRO_TMP
check "its timer runs" "$(systemctl is-active ferro-tmp-clean.timer)" active
systemctl start ferro-tmp-clean.service; check "and its service" "$(systemctl show -p Result --value ferro-tmp-clean.service)" success
T
chroot $C systemctl enable the-test.service >/dev/null 2>&1
mount -t cgroup2 cgroup2 /sys/fs/cgroup 2>/dev/null
mkdir -p /sys/fs/cgroup/init /sys/fs/cgroup/c && for p in $(cat /sys/fs/cgroup/cgroup.procs); do echo "$p" >/sys/fs/cgroup/init/cgroup.procs 2>/dev/null; done
echo "+cpu +cpuset +memory +pids" >/sys/fs/cgroup/cgroup.subtree_control || fail "cgroups"
timeout 240 sh -c "echo \$\$ >/sys/fs/cgroup/c/cgroup.procs; exec systemd-nspawn -q -b -D $C --register=no --keep-unit --capability=all --system-call-filter='@clock' --console=pipe" >/tmp/c.log 2>&1 </dev/null
[ -s $C/the-test.out ] || { tail -30 /tmp/c.log; fail "the second Debian didn't start"; }
cat $C/the-test.out
echo "== done"
