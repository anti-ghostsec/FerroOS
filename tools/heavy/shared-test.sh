#!/bin/sh
# The Shared Drive test VM's job, run by `cargo xtask shared-test` inside the
# minimal Debian that tools/vm/init.sh installs. Three PCs, each a network
# namespace on one virtual home network (with FerroOS's firewall): A and B
# pair and share folders; C is a stranger. Checks the drive (FUSE), pairing,
# same names, read-only folders, links out, the stranger, the VPN's kill
# switch, a PC going away, coming back after a restart, and that nothing is
# written to disk.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    kmod iproute2 nftables fuse3 sudo python3-minimal procps util-linux >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}

# The installer's kernel has only installation drivers: veth, FUSE and
# nftables' are in its full package (as vpn-test.sh does).
KVER=$(uname -r)
mkdir -p /tmp/kernel && cd /tmp/kernel || fail "cd"
apt-get download -q "linux-image-$KVER" >/tmp/apt.log 2>&1 || {
    tail -5 /tmp/apt.log
    fail "download linux-image-$KVER"
}
dpkg-deb -x linux-image-*.deb . || fail "unpack kernel package"
MODULES=$(find . -type d -path "*/lib/modules/$KVER" | head -n1)
[ -n "$MODULES" ] || fail "no modules in the kernel package"
rm -rf "/lib/modules/$KVER" && mkdir -p /lib/modules && mv "$MODULES" /lib/modules/ || fail "install modules"
cd / && rm -rf /tmp/kernel
depmod -a "$KVER" || fail "depmod"
modprobe veth || fail "modprobe veth"
modprobe bridge 2>/dev/null
modprobe fuse 2>/dev/null
[ -e /dev/fuse ] || mknod -m 666 /dev/fuse c 10 229
for m in nfnetlink nf_tables nft_reject nft_reject_inet nf_reject_ipv4 nf_reject_ipv6 nft_ct nft_fib nft_fib_inet; do modprobe "$m" 2>/dev/null; done
nft list tables >/dev/null || fail "nftables"

install -m 755 /in/ferro-shared /usr/local/bin/ || fail "install ferro-shared"
install -m 755 /in/heavy/ferro-shared-gate /usr/local/sbin/ || fail "install the gate"
install -m 755 /in/ferro-jail /usr/local/bin/ || fail "install ferro-jail"
# The firewall, exactly as harden.sh writes it.
sed -n "/^cat >\/etc\/nftables.conf <<'EOF'/,/^EOF/p" /in/heavy/harden.sh | sed '1d;$d' >/tmp/nftables.conf
grep -q shared_if /tmp/nftables.conf || fail "no shared_if in harden.sh's firewall"
# The VPN's kill switch, exactly as ferro-vpn makes it.
sed -n '/^shared_if_elements() {/,/^killswitch_off() {/{/^killswitch_off/!p}' /in/heavy/ferro-vpn >/tmp/killswitch.sh

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}

# The home network: a bridge, and each PC on it with the same router
# (its hardware address is what tells a home network).
ip link add home type bridge && ip link set home up || fail "bridge"
n=1
for pc in A B C; do
    ip netns add "$pc" || fail "netns $pc"
    ip link add "to$pc" type veth peer name eth0 netns "$pc" || fail "veth $pc"
    ip link set "to$pc" master home up
    ip netns exec "$pc" ip addr add "192.168.50.$n/24" brd 192.168.50.255 dev eth0
    ip netns exec "$pc" ip link set eth0 up
    ip netns exec "$pc" ip link set lo up
    ip netns exec "$pc" ip route add default via 192.168.50.254
    ip netns exec "$pc" ip neigh replace 192.168.50.254 lladdr 02:00:00:00:00:fe dev eth0 nud permanent
    [ "$pc" = C ] || ip netns exec "$pc" nft -f /tmp/nftables.conf || fail "firewall in $pc"
    mkdir -p "/tmp/$pc/cfg" "/tmp/$pc/run" "/tmp/$pc/files"
    chmod 700 "/tmp/$pc/run"
    n=$((n + 1))
done

env_of() { echo "HOME=/tmp/$1 FERRO_SHARED_DIR=/tmp/$1/cfg XDG_RUNTIME_DIR=/tmp/$1/run"; }
# A command on PC $1 (its network, its settings).
on() {
    pc=$1
    shift
    # shellcheck disable=SC2046
    ip netns exec "$pc" env $(env_of "$pc") "$@"
}
# The drive's own processes: started with `ip netns exec` (a mount
# namespace of its own); what's mounted is seen from inside it.
start() {
    # shellcheck disable=SC2046
    ip netns exec "$1" env $(env_of "$1") ferro-shared run >/dev/null 2>>"/tmp/$1.err" &
    eval "PID_$1=$!"
}
stop() {
    eval "pid=\$PID_$1"
    kill "$pid"
    i=0
    while kill -0 "$pid" 2>/dev/null && [ $i -lt 50 ]; do sleep 0.2; i=$((i + 1)); done
    wait "$pid" 2>/dev/null || true
}
# The drives running on PC $1 ("ferro-shared run" in its network).
running_pid() { for p in $(ip netns pids "$1"); do case "$(tr '\0' ' ' <"/proc/$p/cmdline" 2>/dev/null)" in *ferro-shared\ run\ ) echo "$p" ;; esac; done; }
running() { running_pid "$1" | wc -l; }
inside() {
    pc=$1
    shift
    eval "pid=\$PID_$pc"
    nsenter -t "$pid" -m -n -r -w "$@"
}
drive() { echo "/tmp/$1/run/Shared Drive"; }
# Waits up to $3 seconds for PC $1's drive to have (or, with "!", not have) $2.
await() {
    i=0
    while [ "$i" -lt "$3" ]; do
        if [ "${4:-}" = "!" ]; then
            inside "$1" timeout 5 ls "$(drive "$1")" 2>/dev/null | grep -qxF "$2" || return 0
        else
            inside "$1" timeout 5 ls "$(drive "$1")" 2>/dev/null | grep -qxF "$2" && return 0
        fi
        sleep 1
        i=$((i + 1))
    done
    return 1
}
# Connects from PC $1 to $2:$3: blocked, refused, answered (bytes came
# back) or silent (connected, nothing said); with $4 = send, sends 64 bytes first.
probe() {
    ip netns exec "$1" python3 -c '
import socket, sys
s = socket.socket()
s.settimeout(4)
try:
    s.connect((sys.argv[1], int(sys.argv[2])))
except socket.timeout:
    print("blocked"); sys.exit()
except OSError:
    print("refused"); sys.exit()
if sys.argv[3] == "send":
    s.sendall(bytes(64))
s.settimeout(8)
try:
    print("answered" if s.recv(16) else "silent")
except OSError:
    print("silent")
' "$2" "$3" "${4:-}"
}

touch /tmp/marker
sleep 1

# ---- Settings, as Settings and File Explorer would make them.
on A ferro-shared name "PC A" || fail "name A"
on B ferro-shared name "PC B" || fail "name B"
check "pairing away from home: refused" "$(on A ferro-shared pair >/dev/null 2>&1; echo $?)" 1
on A ferro-shared home on >/dev/null || fail "home A"
on B ferro-shared home on >/dev/null || fail "home B"
check "marking home starts the drive" "$(running A)$(running B)" 11
mkdir -p /tmp/A/files/Pictures /tmp/A/files/Music /tmp/B/files/Movies/Films /tmp/B/files/Music /tmp/B/files/Inbox /tmp/B/private
echo "a picture" >/tmp/A/files/Pictures/cat.txt
echo "A's music" >/tmp/A/files/Music/a.txt
echo "B's music" >/tmp/B/files/Music/b.txt
echo "secret" >/tmp/B/private/diary.txt
ln -s /tmp/B/private/diary.txt /tmp/B/files/Movies/diary
ln -s ../../private/diary.txt /tmp/B/files/Movies/Films/up
head -c 64000000 /dev/urandom >/tmp/B/files/Movies/Films/film.mkv
# Read only from A, through the drive; last read long ago, as B's disk has it.
echo "a clip" >/tmp/B/files/Movies/Films/clip.mkv
touch -a -d 2000-01-01 /tmp/B/files/Movies/Films/clip.mkv
on A ferro-shared share /tmp/A/files/Pictures || fail "share Pictures"
on A ferro-shared share /tmp/A/files/Music || fail "share A's Music"
on B ferro-shared share /tmp/B/files/Movies || fail "share Movies"
on B ferro-shared share /tmp/B/files/Music || fail "share B's Music"
on B ferro-shared share /tmp/B/files/Inbox --changes || fail "share Inbox"
check "settings are private" "$(stat -c %a /tmp/A/cfg)" 700
check "sharing a folder: still one drive each" "$(running A)$(running B)" 11
# As right after an update, before the next log on: not running.
for p in $(running_pid A) $(running_pid B); do kill "$p"; done
sleep 2
check "(stopped)" "$(running A)$(running B)" 00

# ---- Pairing, with neither drive running yet (as right after an update,
# before the next log on), and no address typed: the PC showing the code is
# found on the network, and each drive is started by pair and join.
rm -f /tmp/pair.out
on A ferro-shared pair >/tmp/pair.out 2>&1 &
PAIR=$!
i=0
while ! grep -q 'type this code' /tmp/pair.out && [ $i -lt 20 ]; do sleep 1; i=$((i + 1)); done
CODE=$(sed -n 's/.*type this code: //p' /tmp/pair.out | tr -dc 0-9)
check "a code of eight digits" "${#CODE}" 8
WRONG=$(printf '%08d' $(((${CODE#0} + 1) % 100000000)))
check "a wrong code: not paired" "$(on B ferro-shared join "$WRONG" >/dev/null 2>&1; echo $?)" 1
wait $PAIR
check "and the code is used up on the other side" "$(grep -c 'Paired with' /tmp/pair.out)" 0
rm -f /tmp/pair.out
on A ferro-shared pair >/tmp/pair.out 2>&1 &
PAIR=$!
i=0
while ! grep -q 'type this code' /tmp/pair.out && [ $i -lt 20 ]; do sleep 1; i=$((i + 1)); done
CODE=$(sed -n 's/.*type this code: //p' /tmp/pair.out | tr -dc 0-9)
[ ${#CODE} = 8 ] || { echo "== pair said:"; cat /tmp/pair.out; }
check "the right code: paired" "$(on B ferro-shared join "$CODE" 2>&1)" "Paired with PC A."
wait $PAIR
check "on both sides" "$(cat /tmp/pair.out | tail -n 1)" "Paired with PC B."
check "pair and join started the drives, one each" "$(running A)$(running B)" 11
eval "PID_A=$(running_pid A) PID_B=$(running_pid B)"
check "at home: the gate opens the firewall for the home network only" "$(ip netns exec A nft list set inet filter shared_if | grep -c '"eth0"')" 1

# ---- The drive.
await A Movies 40 || {
    echo "(A's drive: $(inside A ls "$(drive A)" 2>&1 | tr '\n' ' '))"
    echo "== A's run said:"
    cat /tmp/A.err
    inside A grep fuse /proc/mounts
    ps ax | grep ferro-shared
}
await B Pictures 40
check "A's drive: every folder under its own name" "$(inside A ls "$(drive A)" | tr '\n' ' ')" "Inbox Movies Music (PC A) Music (PC B) Pictures "
check "B's drive: the same" "$(inside B ls "$(drive B)" | tr '\n' ' ')" "Inbox Movies Music (PC A) Music (PC B) Pictures "
check "the same names: both there" "$(inside A cat "$(drive A)/Music (PC A)/a.txt" "$(drive A)/Music (PC B)/b.txt" | tr '\n' ' ')" "A's music B's music "
check "Properties: where it really is" "$(inside A env $(env_of A) ferro-shared where "$(drive A)/Movies/Films/film.mkv" | tr '\n' '|')" "PC B|/tmp/B/files/Movies/Films/film.mkv|"
check "the mount: no programs, no devices" "$(inside A grep -c '^ferro-shared .* fuse[.a-z-]* rw,nosuid,nodev,noexec' /proc/mounts)" 1
OFF=48123456
check "a film read at any point" "$(inside A dd if="$(drive A)/Movies/Films/film.mkv" bs=1 skip=$OFF count=4096 2>/dev/null | sha256sum)" \
    "$(dd if=/tmp/B/files/Movies/Films/film.mkv bs=1 skip=$OFF count=4096 2>/dev/null | sha256sum)"
T0=$(date +%s%N)
inside A dd if="$(drive A)/Movies/Films/film.mkv" bs=1M skip=20 count=1 of=/dev/null 2>/dev/null
T1=$(date +%s%N)
check "and within a second" "$([ $(((T1 - T0) / 1000000)) -lt 1000 ] && echo yes || echo "$(((T1 - T0) / 1000000)) ms")" yes
check "the whole film, the same" "$(inside A sh -c 'sha256sum <"$0"' "$(drive A)/Movies/Films/film.mkv")" "$(sha256sum </tmp/B/files/Movies/Films/film.mkv)"
check "a clip read from A" "$(inside A cat "$(drive A)/Movies/Films/clip.mkv")" "a clip"
# Links kept open are closed by the other PC after 20 quiet seconds: after
# longer than that, what's opened still opens (not "No route to host").
sleep 25
check "after a quiet half minute: a folder listed" "$(inside A ls "$(drive A)/Movies/Films" 2>&1 | grep -c -e '^clip.mkv$' -e '^film.mkv$')" 2
check "and a file read" "$(inside A cat "$(drive A)/Movies/Films/clip.mkv" 2>&1)" "a clip"
# Pictures, films and comics open in a jail (ferro-jail) that hides the
# session's folder, where the drive is: the drive is put back in it.
check "the Video Player's jail: the clip read" "$(inside A env $(env_of A) ferro-jail --exec /usr/bin/cat /usr/bin/cat "$(drive A)/Movies/Films/clip.mkv" 2>&1)" "a clip"
check "the jail: nothing written in a folder others may change" "$(inside A env $(env_of A) ferro-jail --exec /usr/bin/touch /usr/bin/touch "$(drive A)/Inbox/jailed" >/dev/null 2>&1; [ -e /tmp/B/files/Inbox/jailed ] && echo written || echo refused)" refused
check "B's disk has no record of when A read it" "$(stat -c %x /tmp/B/files/Movies/Films/clip.mkv | cut -c1-10)" 2000-01-01
check "read-only: no writing" "$(inside A sh -c "echo x >'$(drive A)/Movies/new'" 2>/dev/null && echo written || echo refused)" refused
check "read-only: no deleting" "$(inside A rm -f "$(drive A)/Movies/Films/film.mkv" 2>/dev/null; [ -f /tmp/B/files/Movies/Films/film.mkv ] && echo kept)" kept
check "others may change it: written on B" "$(inside A sh -c "echo hello >'$(drive A)/Inbox/note.txt'" && cat /tmp/B/files/Inbox/note.txt)" hello
check "a link out of the folder: nothing" "$(inside A cat "$(drive A)/Movies/diary" 2>/dev/null || echo nothing)" nothing
check "a link up and out: nothing" "$(inside A cat "$(drive A)/Movies/Films/up" 2>/dev/null || echo nothing)" nothing
check "nothing above the folder" "$(inside A ls "$(drive A)/Movies/.." | grep -c private)" 0

# ---- The stranger.
check "a stranger at the drive's port: hung up on, nothing said" "$(probe C 192.168.50.1 47310 send)" silent
check "a stranger at any other port: blocked" "$(probe C 192.168.50.1 22)" blocked

# ---- The VPN's kill switch on A (no tunnel here: nothing else gets out).
ip netns exec C python3 -c '
import socket
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("0.0.0.0", 8080)); s.listen(5)
while True: s.accept()[0].close()
' &
WEB=$!
sleep 1
check "before the kill switch: A reaches C's other port" "$(probe A 192.168.50.3 8080)" silent
ip netns exec A sh -c 'WG_IFACE=wg0; . /tmp/killswitch.sh; killswitch_on ""' || fail "kill switch"
check "the kill switch on, with the home network's interface let through" "$(ip netns exec A nft list set inet ferro_vpn shared_if | grep -c '"eth0"')" 1
check "with it on: nothing else gets out" "$(probe A 192.168.50.3 8080)" refused
check "with it on: the drive still works both ways" "$(inside A cat "$(drive A)/Inbox/note.txt") $(inside B cat "$(drive B)/Pictures/cat.txt")" "hello a picture"
kill $WEB

# ---- A PC going away.
ip netns exec B ip link set eth0 down
await A Movies 20 ! && GONE=gone || GONE=there
check "B away: its folders leave A's drive" "$GONE" gone
T0=$(date +%s)
inside A timeout 20 ls "$(drive A)" >/dev/null
check "and nothing hangs" "$([ $(($(date +%s) - T0)) -le 5 ] && echo quick || echo slow)" quick
ip netns exec B ip link set eth0 up
# Back on the network, the route to the router comes back (as
# NetworkManager puts it back).
ip netns exec B ip route add default via 192.168.50.254
ip netns exec B ip neigh replace 192.168.50.254 lladdr 02:00:00:00:00:fe dev eth0 nud permanent
await A Movies 40 && BACK=back || BACK=gone
check "B back: its folders come back" "$BACK" back

# ---- After a restart: everything back as it was, without asking.
stop A
check "stopped: the drive unmounted" "$(grep -c "^ferro-shared " /proc/mounts)" 0
check "stopped: the firewall closed" "$(ip netns exec A nft list set inet filter shared_if | grep -c '"eth0"')" 0
start A
await A Movies 40 && AGAIN=back || AGAIN=gone
check "started again (as at each log on): the same drive, no pairing again" "$AGAIN" back

# ---- Updated while running: each drive starts again as the new version
# (the old one can't start its parts again from a file that's gone), and
# a folder shared after that still reaches the other PC.
cp /usr/local/bin/ferro-shared /tmp/ferro-shared.new && mv -f /tmp/ferro-shared.new /usr/local/bin/ferro-shared
sleep 5
check "updated: both drives run the new version" "$(for p in $PID_A $PID_B; do readlink /proc/$p/exe; done | grep -c deleted)" 0
check "updated: still one drive each" "$(running A)$(running B)" 11
mkdir -p /tmp/B/files/Later && echo "later" >/tmp/B/files/Later/l.txt
on B ferro-shared share /tmp/B/files/Later || fail "share Later"
await A Later 40 && LATER=there || LATER=missing
check "a folder shared after the update: on the other PC" "$LATER" there

# ---- Nothing written to disk: only the settings and shared folders changed.
stop A
stop B
WROTE=$(find / -xdev -newer /tmp/marker -type f 2>/dev/null |
    grep -v -e '^/tmp/[ABC]/' -e '^/tmp/pair.out$' -e '^/tmp/[AB].err$' -e '^/run/ferro/shared-if$' -e '^/run/sudo/' -e '^/etc/mtab.fuselock$' -e '^/usr/local/bin/ferro-shared$' -e '^/proc/' -e '^/sys/' | head -20)
check "nothing else written" "$WROTE" ""
check "fusermount's lock file: empty" "$(stat -c %s /etc/mtab.fuselock 2>/dev/null || echo 0)" 0
check "settings: only these" "$(ls /tmp/A/cfg | tr '\n' ' ')" "homes key name peers shares "
check "nor where the other PCs were" "$(cat /tmp/A/cfg/peers /tmp/B/cfg/peers | grep -c 192.168)" 0
check "no logs in the journal or elsewhere" "$(ls /var/log 2>/dev/null | grep -ci shared)" 0

echo "FERRO-BUILD-OK Shared Drive test: $FAILS checks failed"
