#!/bin/sh
# The Wi-Fi test VM's job, run by `cargo xtask wifi-test` inside the minimal
# Debian that tools/vm/init.sh installs. Simulated Wi-Fi cards
# (mac80211_hwsim): four are access points (hostapd, with dnsmasq handing
# out addresses), one is NetworkManager's, set up with FerroOS's own
# NetworkManager settings from harden.sh. ferro-network --join joins each the
# way the Network window's Connect does:
# - a WPA2 network with its password, a WPA3 one, and an open one with no
#   password asked; the passwords never among a program's words, where any
#   other program could read them
# - a wrong password: not joined, and not kept
# - joined twice: saved once

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }
failed=0
check() { if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; failed=$((failed + 1)); fi; }

kver=$(uname -r)
apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    network-manager hostapd dnsmasq-base iw wpasupplicant dbus udev kmod iproute2 "linux-image-$kver" >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
install -m 755 /in/ferro-network /usr/local/bin/ferro-network || fail "install ferro-network"
export PATH="/usr/local/bin:$PATH"

mkdir -p /etc/NetworkManager/conf.d
sed -n "/^cat >\/etc\/NetworkManager\/conf.d\/60-ferro-heavy.conf <<'EOF'$/,/^EOF$/p" /in/heavy/harden.sh | sed '1d;$d' \
    >/etc/NetworkManager/conf.d/60-ferro-heavy.conf
grep -q 'wifi.cloned-mac-address=random' /etc/NetworkManager/conf.d/60-ferro-heavy.conf || fail "no NetworkManager settings in harden.sh"

for m in ccm gcm cmac aes_generic; do modprobe "$m" 2>/dev/null; done
mkdir -p /run/udev
/usr/lib/systemd/systemd-udevd --daemon >/tmp/udevd.log 2>&1 || fail "systemd-udevd"
modprobe mac80211_hwsim radios=5 || fail "modprobe mac80211_hwsim"
udevadm trigger --action=add >/dev/null 2>&1
n=0
while [ "$(ls /sys/class/ieee80211 | wc -l)" -lt 5 ] && [ $n -lt 30 ]; do sleep 1; n=$((n + 1)); done
set -- $(ls /sys/class/net | grep -E '^wl' | sort)
[ $# -ge 5 ] || fail "five Wi-Fi cards: $*"
ap1=$1 ap2=$2 ap3=$3 ap4=$4 sta=$5
# NetworkManager takes a card once udev has noted it (as at boot).
n=0
until [ -e "/run/udev/data/n$(cat /sys/class/net/$sta/ifindex)" ]; do
    udevadm trigger --action=add --subsystem-match=net >/dev/null 2>&1
    sleep 1
    n=$((n + 1))
    [ $n -lt 30 ] || { ls /run/udev/data | head; fail "udev didn't note $sta"; }
done
echo "access points $ap1 $ap2 $ap3 $ap4, NetworkManager's $sta"

# The access points: not NetworkManager's.
printf '[keyfile]\nunmanaged-devices=interface-name:%s;interface-name:%s;interface-name:%s;interface-name:%s\n' "$ap1" "$ap2" "$ap3" "$ap4" \
    >/etc/NetworkManager/conf.d/90-test.conf
ap() { # interface, ssid, address, then hostapd's security lines
    i=$1 ssid=$2 addr=$3
    shift 3
    { printf 'interface=%s\ndriver=nl80211\nssid=%s\nhw_mode=g\nchannel=1\n' "$i" "$ssid"; for l in "$@"; do echo "$l"; done; } >/tmp/$i.conf
    ip link set "$i" up && ip addr add "$addr.1/24" dev "$i" || fail "$i up"
    hostapd -B -P /tmp/$i.pid /tmp/$i.conf >/tmp/$i.log 2>&1 || { cat /tmp/$i.log; lsmod | grep -E "cmac|ccm|gcm"; fail "hostapd $ssid"; }
    dnsmasq --interface="$i" --bind-interfaces --except-interface=lo --dhcp-range="$addr.10,$addr.50,1h" \
        --port=0 --pid-file=/tmp/dnsmasq-$i.pid --dhcp-leasefile=/tmp/dnsmasq-$i.leases || fail "dnsmasq $ssid"
}
ap "$ap1" "Ferro Home" 10.0.1 wpa=2 wpa_key_mgmt=WPA-PSK rsn_pairwise=CCMP 'wpa_passphrase=correct horse battery'
ap "$ap2" "Ferro:Cafe" 10.0.2
ap "$ap3" "FerroWPA3" 10.0.3 wpa=2 wpa_key_mgmt=SAE rsn_pairwise=CCMP ieee80211w=1 sae_password=staple-it-down
odd=' a:b\\c #d "e" $f=%g '
ap "$ap4" "Ferro Odd" 10.0.4 wpa=2 wpa_key_mgmt=WPA-PSK rsn_pairwise=CCMP \
    "wpa_psk=$(wpa_passphrase "Ferro Odd" "$odd" | sed -n 's/^[[:space:]]*psk=//p')"

mkdir -p /run/dbus
dbus-daemon --system --fork || fail "dbus"
NetworkManager --no-daemon --log-level=INFO >/tmp/nm.log 2>&1 &
# Without systemd's udev database as on a real PC, the card starts out
# unmanaged: given to NetworkManager by hand.
n=0
until nmcli -t -f DEVICE dev 2>/dev/null | grep -qx "$sta"; do
    sleep 1
    n=$((n + 1))
    [ $n -lt 40 ] || fail "NetworkManager doesn't see $sta"
done
nmcli networking on 2>/dev/null
nmcli radio wifi on 2>/dev/null
nmcli dev set "$sta" managed yes || fail "nmcli dev set $sta managed yes"
n=0
until nmcli -t -f DEVICE,STATE dev 2>/dev/null | grep -q "^$sta:disconnected"; do
    sleep 1
    n=$((n + 1))
    [ $n -lt 40 ] || { nmcli general; nmcli -f GENERAL.STATE,GENERAL.REASON dev show "$sta"; grep -v '^$' /tmp/nm.log | tail -30; fail "NetworkManager didn't take $sta"; }
done
nmcli dev wifi list --rescan yes >/dev/null 2>&1
sleep 3
echo "== what's in reach"
nmcli -t -f SSID,SECURITY dev wifi list

saved() { nmcli -t -f TYPE,NAME connection show | grep -c "^802-11-wireless:$1\$"; }
# nmcli's -t and -g put a backslash before a ':' in a name.
active() { [ "$(nmcli -g GENERAL.CONNECTION dev show "$sta" | sed 's/\\:/:/g')" = "$1" ]; }

# Every program's words while networks are joined, read as another person
# would: looked through at the end.
setpriv --reuid=65534 --regid=65534 --clear-groups sh -c 'while :; do cat /proc/[0-9]*/cmdline 2>/dev/null | tr "\0" " "; echo; done' >/tmp/words.log &
watcher=$!

echo "== WPA2, the right password"
echo 'correct horse battery' | ferro-network --join "Ferro Home"
check $? "joined Ferro Home"
active "Ferro Home"; check $? "Ferro Home is in use"
[ "$(nmcli -g 802-11-wireless-security.key-mgmt connection show "Ferro Home")" = wpa-psk ]; check $? "saved as WPA2 (wpa-psk)"
ip -4 addr show "$sta" | grep -q 'inet 10.0.1.'; check $? "an address from Ferro Home"

echo "== joined again: saved once"
echo 'correct horse battery' | ferro-network --join "Ferro Home"
check $? "joined Ferro Home again"
[ "$(saved 'Ferro Home')" = 1 ]; check $? "one Ferro Home saved ($(saved 'Ferro Home'))"

echo "== a wrong password"
echo 'not the password' | timeout 120 ferro-network --join "FerroWPA3"
[ $? != 0 ]; check $? "not joined with a wrong password"
[ "$(saved FerroWPA3)" = 0 ]; check $? "and not kept"

echo "== WPA3"
echo 'staple-it-down' | ferro-network --join "FerroWPA3"
check $? "joined FerroWPA3"
[ "$(nmcli -g 802-11-wireless-security.key-mgmt connection show FerroWPA3)" = sae ]; check $? "saved as WPA3 (sae)"

echo "== a password with everything in it that could go wrong"
n=0
until nmcli dev wifi list --rescan yes >/dev/null 2>&1; nmcli -t -f SSID dev wifi list | grep -qx "Ferro Odd"; do
    sleep 2
    n=$((n + 1))
    [ $n -lt 20 ] || break
done
# (The access point itself takes it, given the old way.)
nmcli dev wifi connect "Ferro Odd" password "$odd" >/dev/null 2>&1; r=$?
check $r "the access point takes that password"
[ $r = 0 ] || { iw dev "$ap4" info; tail -15 /tmp/$ap4.log; grep -v '^$' /tmp/nm.log | tail -25; }
nmcli connection delete "Ferro Odd" >/dev/null 2>&1
nmcli dev wifi list --rescan yes >/dev/null 2>&1
printf '%s\n' "$odd" | ferro-network --join "Ferro Odd"
check $? "joined Ferro Odd"
f=$(grep -l '^id=Ferro Odd$' /etc/NetworkManager/system-connections/* /run/NetworkManager/system-connections/* 2>/dev/null | head -1)
nmcli connection down "Ferro Odd" >/dev/null 2>&1
nmcli connection up "Ferro Odd" >/dev/null 2>&1; check $? "its password was kept: joined again without it (saved in $f)"
echo "== a wrong password for a network already saved: what was saved stays"
echo 'not the password' | timeout 120 ferro-network --join "Ferro Odd"
[ $? != 0 ]; check $? "not joined with a wrong password"
[ "$(saved 'Ferro Odd')" = 1 ]; check $? "the saved copy is still there"
nmcli connection up "Ferro Odd" >/dev/null 2>&1; check $? "and still joins"

kill $watcher
wait $watcher 2>/dev/null
grep -aq 'nmcli connection up uuid' /tmp/words.log; check $? "the watcher saw nmcli at work"
[ "$(grep -acE 'horse battery|not the password|staple-it-down' /tmp/words.log)" = 0 ]; check $? "no password was among a program's words"
[ "$(grep -aF 'a:b' /tmp/words.log | grep -acv 'dev wifi connect')" = 0 ]; check $? "nor the odd one, but for the comparison"

echo "== open, a ':' in its name"
ferro-network --join "Ferro:Cafe" </dev/null
check $? "joined Ferro:Cafe, no password asked"
active "Ferro:Cafe"; check $? "Ferro:Cafe is in use"
[ -z "$(nmcli -g 802-11-wireless-security.key-mgmt connection show Ferro:Cafe 2>/dev/null)" ]; check $? "saved with no security"

echo "== the old way, for the record: a password given for the open network"
nmcli connection delete Ferro:Cafe >/dev/null 2>&1
nmcli dev wifi connect "Ferro:Cafe" password whatever 2>&1 | head -2

echo "FERRO-BUILD-OK wifi test: $failed checks failed"
