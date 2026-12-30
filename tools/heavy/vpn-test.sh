#!/bin/sh
# The VPN test VM's job, run by `cargo xtask vpn-test` inside the minimal
# Debian that tools/vm/init.sh installs. Two WireGuard servers, each in a
# network namespace of its own behind a virtual cable, and ferro-vpn with a
# config for each: one server stops answering, and its watcher must switch
# to the other (and back), with the kill switch on throughout.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    kmod wireguard-tools iproute2 nftables iputils-ping procps python3-minimal >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}

# The installer's kernel has only installation drivers: WireGuard, veth and
# nftables' are in its full package (as tools/wg-test/server.sh does).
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
modprobe wireguard || fail "modprobe wireguard"
modprobe veth || fail "modprobe veth"
for m in nfnetlink nf_tables nft_reject nft_reject_inet nf_reject_ipv4 nf_reject_ipv6 nft_ct nft_fib nft_fib_inet; do modprobe "$m" 2>/dev/null; done
nft list tables >/dev/null || fail "nftables"
# wg-quick hands wg its settings through /dev/fd, which this system lacks.
[ -e /dev/fd ] || ln -s /proc/self/fd /dev/fd

install -m 755 /in/heavy/ferro-vpn /usr/local/sbin/ || fail "install ferro-vpn"
V=/usr/local/sbin/ferro-vpn
FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}
using() { cat /var/lib/ferro/vpn-using 2>/dev/null; }
state() { sed -n 's/^state=//p' /run/ferro/vpn-status; }
endpoint() { wg show wg0 endpoints 2>/dev/null | awk '{ print $2 }'; }
# Waits up to $2 seconds for the config in use to be $1.
await() {
    n=0
    while [ "$(using)" != "$1" ] && [ "$n" -lt "$2" ]; do
        sleep 1
        n=$((n + 1))
    done
}

# Server N: 192.168.7N.2 (namespace sN), its tunnel 10.7N.0.1; the client's
# config for it in /tmp/cN.conf.
server() {
    ns=s$1
    ip netns add "$ns" || fail "netns $ns"
    ip link add "v$1" type veth peer name "v$1p" || fail "veth $1"
    ip link set "v$1p" netns "$ns"
    ip addr add "192.168.7$1.1/24" dev "v$1"
    ip link set "v$1" up
    ip netns exec "$ns" ip addr add "192.168.7$1.2/24" dev "v$1p"
    ip netns exec "$ns" ip link set "v$1p" up
    ip netns exec "$ns" ip link set lo up
    umask 077
    wg genkey >"/tmp/s$1.key" && wg pubkey <"/tmp/s$1.key" >"/tmp/s$1.pub"
    wg genkey >"/tmp/c$1.key" && wg pubkey <"/tmp/c$1.key" >"/tmp/c$1.pub"
    umask 022
    ip netns exec "$ns" ip link add wg0 type wireguard || fail "server $1 wg0"
    ip netns exec "$ns" wg set wg0 listen-port 51820 private-key "/tmp/s$1.key" peer "$(cat "/tmp/c$1.pub")" allowed-ips "10.7$1.0.2/32"
    ip netns exec "$ns" ip addr add "10.7$1.0.1/24" dev wg0
    ip netns exec "$ns" ip link set wg0 up
    # The probe's address (no DNS in these configs, all traffic through
    # them: Quad9's), answering as the internet would.
    ip netns exec "$ns" ip addr add 9.9.9.9/32 dev lo
    printf '[Interface]\nPrivateKey = %s\nAddress = 10.7%s.0.2/32\n\n[Peer]\nPublicKey = %s\nEndpoint = 192.168.7%s.2:51820\nAllowedIPs = 0.0.0.0/0\n' \
        "$(cat "/tmp/c$1.key")" "$1" "$(cat "/tmp/s$1.pub")" "$1" >"/tmp/c$1.conf"
}
server 1
server 2

$V import first.conf </tmp/c1.conf >/dev/null || fail "import first"
check "a second config: added to the list" "$($V import second.conf </tmp/c2.conf)" "ferro-vpn: added second to the list (2 configs)"
check "the list: the first in use" "$($V list | tr '\n' ' ')" "01-first in-use 02-second "
check "the same config again: not added twice" "$($V import again </tmp/c1.conf)" "ferro-vpn: that config is already on the list (first)"
check "the list's names can be read by anyone (the Network window)" "$(stat -c %a /etc/ferro/vpn.d /var/lib/ferro/vpn-using | tr '\n' ' ')" "755 644 "
$V on >/tmp/on.log 2>&1
[ "$(state)" = connected ] || { echo "== on said:"; cat /tmp/on.log; cat /run/ferro/vpn-status; }
check "on: connected to the first server" "$(state) $(endpoint)" "connected 192.168.71.2:51820"
check "the kill switch lets both servers through" "$(nft list set inet ferro_vpn servers4 | grep -o '192\.168\.7[12]\.2' | sort -u | tr '\n' ' ')" "192.168.71.2 192.168.72.2 "

FERRO_VPN_EVERY=3 $V watch 2>/tmp/watch.log &
W=$!
sleep 25
check "the server answering: kept" "$(using) $(endpoint)" "01-first 192.168.71.2:51820"

# The first server stops answering.
ip netns exec s1 ip link set wg0 down
await 02-second 90
sleep 3
check "the first server gone: switched to the second" "$(using) $(state) $(endpoint)" "02-second connected 192.168.72.2:51820"
check "and the status says why" "$(grep -c 'first stopped answering: switched to second' /run/ferro/vpn-status)" 1
check "the kill switch still on" "$(nft list table inet ferro_vpn >/dev/null 2>&1 && echo on)" on
check "nothing goes out around the tunnel meanwhile" "$(ping -c 1 -W 2 -I v1 192.168.71.9 >/dev/null 2>&1 && echo out || echo blocked)" blocked

# And the second, while the first is back, still makes handshakes but
# carries nothing (as a VPN server whose way out is gone): round to the
# first all the same.
ip netns exec s1 ip link set wg0 up
ip netns exec s2 ip addr del 9.9.9.9/32 dev lo
ip netns exec s2 ip route add blackhole 9.9.9.9/32
await 01-first 90
sleep 3
check "the second gone, the first back: switched to the first" "$(using) $(state) $(endpoint)" "01-first connected 192.168.71.2:51820"
cp /etc/ferro/vpn.conf /tmp/inuse.conf
check "vpn.conf is the config in use" "$(grep -c 'Endpoint = 192.168.71.2' /tmp/inuse.conf)" 1

# Chosen by hand.
ip netns exec s2 ip route del blackhole 9.9.9.9/32
ip netns exec s2 ip addr add 9.9.9.9/32 dev lo
$V use 02-second >/dev/null 2>&1
check "use: that config, at once" "$(using) $(state) $(endpoint)" "02-second connected 192.168.72.2:51820"
check "use: only the list's" "$($V use 03-../../etc >/dev/null 2>&1; echo $?) $($V use 07-none >/dev/null 2>&1; echo $?)" "2 1"

# A config that sends only some networks: the kill switch can't guard it.
there() { nft list table inet ferro_vpn >/dev/null 2>&1 && echo on || echo off; }
handle() { nft -a list tables | sed -n 's/^table inet ferro_vpn.* handle //p'; }
sed 's#^AllowedIPs.*#AllowedIPs = 10.71.0.0/24#' /tmp/c1.conf >/tmp/c3.conf
$V import third.conf </tmp/c3.conf >/dev/null
check "a config that would end the kill switch: refused" "$($V use 03-third >/dev/null 2>&1; echo $?) $(using) $(state) $(there)" "1 02-second connected on"

# The firewall made anew, as a reload does, and stopped: the kill switch
# isn't gone for a moment (it's the same table, not one put back).
H=$(handle)
sed -n "/^cat >\/etc\/nftables.conf <<'EOF'/,/^EOF/p" /in/heavy/harden.sh | sed '1d;$d' >/tmp/nftables.conf
nft -f /tmp/nftables.conf && nft -f /tmp/nftables.conf || fail "the firewall"
check "the firewall reloaded: the kill switch never gone" "$(handle) $(nft list tables | grep -c 'inet filter')" "$H 1"
nft delete table inet filter
# One from before, as ferro-update changes it.
{ printf '#!/usr/sbin/nft -f\nflush ruleset\n\n'; sed '1,/^delete table inet filter/d' /tmp/nftables.conf; } >/etc/nftables.conf
{ echo 'N=/etc/nftables.conf'; sed -n "/^if grep -qx 'flush ruleset'/,/^fi/p" /in/heavy/ferro-update; } >/tmp/convert.sh
sh /tmp/convert.sh >/dev/null; nft -f /etc/nftables.conf
check "an older firewall, updated: the same" "$(handle) $(grep -c flush /etc/nftables.conf)" "$H 0"

# Every rule cleared by something else.
nft flush ruleset
sleep 8
check "every rule cleared: the watcher puts the kill switch back" "$(there)" on
# While another change is being made (which may take a while), too.
flock /run/ferro/vpn.lock sleep 20 &
nft flush ruleset
timeout 5 $V reapply
check "put back without waiting for another change" "$? $(there)" "0 on"
wait $!

# The one in use stops: the first is next, not the one that would end it.
ip netns exec s2 ip link set wg0 down
await 01-first 90
sleep 3
check "the watcher passes over such a config" "$(using) $(state) $(there)" "01-first connected on"
ip netns exec s2 ip link set wg0 up
$V use 02-second >/dev/null 2>&1
$V remove 03-third >/dev/null

# Startup, with the configs gone: nothing gets out all the same.
restart() { nft flush ruleset; ip link del wg0 2>/dev/null; "$@"; }
kill "$W"; wait "$W" 2>/dev/null
mkdir /tmp/kept && cp -a /etc/ferro /etc/wireguard /tmp/kept/
rm -rf /etc/ferro/vpn.d/* /etc/ferro/vpn.conf /etc/wireguard/wg0.conf
restart $V restore
check "startup with no config left: still blocked" "$(there) $(state) $(ping -c 1 -W 2 192.168.71.2 >/dev/null 2>&1 && echo out || echo blocked)" "on blocked blocked"
rm -rf /etc/ferro /etc/wireguard; cp -a /tmp/kept/ferro /tmp/kept/wireguard /etc/
# And with rules that can't be put in: no network.
mkdir /tmp/broken && printf '#!/bin/sh\nexit 1\n' >/tmp/broken/nft && printf '#!/bin/sh\necho "$*" >>/tmp/systemctl.log\n' >/tmp/broken/systemctl && chmod +x /tmp/broken/*
restart env PATH=/tmp/broken:$PATH $V restore 2>/dev/null
check "startup, the rules can't be put in: the network kept off" "$(state) $(grep -c 'mask --runtime --now NetworkManager' /tmp/systemctl.log)" "blocked 1"
PATH=/tmp/broken:$PATH $V off >/dev/null
check "until the VPN is switched off" "$(grep -c '^unmask --runtime NetworkManager' /tmp/systemctl.log)" 1
rm -f /tmp/systemctl.log
$V on >/dev/null 2>&1
restart $V restore; sleep 2
check "an ordinary startup: the kill switch and the tunnel" "$(there) $(using) $(ip link show wg0 >/dev/null 2>&1 && echo up)" "on 02-second up"
FERRO_VPN_EVERY=3 $V watch 2>>/tmp/watch.log &
W=$!

# Off: left alone, however long nothing answers.
$V off >/dev/null
ip netns exec s2 ip link set wg0 down
sleep 40
check "off: the watcher leaves it" "$(using) $(ip link show wg0 >/dev/null 2>&1 && echo up || echo down)" "02-second down"

# Removed while in use: the next is in use.
$V remove 02-second >/dev/null
check "removing the one in use: the next is" "$($V list | tr '\n' ' ')" "01-first in-use "
$V remove 01-first >/dev/null
check "removing the last: no config" "$($V list | wc -l) $([ -e /etc/ferro/vpn.conf ] && echo there || echo none) $(state)" "0 none no_config"

# A config from before the list: its first.
cp /tmp/c1.conf /etc/ferro/vpn.conf
check "a config from before the list: becomes its first" "$($V list | tr '\n' ' ')" "01-main in-use "

kill "$W" 2>/dev/null
echo "== watcher's log"
cat /tmp/watch.log
echo "FERRO-BUILD-OK VPN test: $FAILS checks failed"
