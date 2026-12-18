#!/bin/sh
# The USB lock test VM's job, run by `cargo xtask usblock-test` inside the
# minimal Debian that tools/vm/init.sh installs, with a USB keyboard and
# tablet plugged into the VM's USB controller. heavy/ferro-usb-lock and its
# udev rule, exactly as harden.sh writes it, under Debian's own udev:
# - locked, a device plugged in at the lock that drops off and comes back
#   (here the whole controller resetting) is let back in, and can type
# - one that comes back different stays out, and so does everything while
#   the lock has no note of what was there
# - unlocking forgets what was noted; readmit does nothing then, and
#   nothing for a name that isn't a USB device's place, or not as root

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

kver=$(uname -r)
apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    udev kmod util-linux "linux-image-$kver" >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install (is linux-image-$kver still in the archive?)"
}
install -m 755 /in/heavy/ferro-usb-lock /usr/local/sbin/ferro-usb-lock || fail "install ferro-usb-lock"
mkdir -p /etc/udev/rules.d /run/udev /run/ferro
sed -n "/^cat >\/etc\/udev\/rules.d\/71-ferro-usb-lock.rules <<'EOF'$/,/^EOF$/p" /in/heavy/harden.sh | sed '1d;$d' \
    >/etc/udev/rules.d/71-ferro-usb-lock.rules
grep -q 'ferro-usb-lock readmit' /etc/udev/rules.d/71-ferro-usb-lock.rules || fail "no readmit rule in harden.sh"
/usr/lib/systemd/systemd-udevd --daemon >/tmp/udevd.log 2>&1 || fail "systemd-udevd"
modprobe xhci_pci || fail "modprobe xhci_pci"
modprobe usbhid 2>/dev/null
export PATH="/usr/local/sbin:$PATH"

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}

S=/sys/bus/usb/devices
# place PRODUCT: the place (1-1...) of the device called that.
place() {
    for d in "$S"/[0-9]*-*; do
        case "${d##*/}" in *:*) continue ;; esac
        [ "$(cat "$d/product" 2>/dev/null)" = "$1" ] && echo "${d##*/}" && return
    done
}
auth() { cat "$S/$1/authorized" 2>/dev/null || echo none; }
defaults() { cat "$S"/usb*/authorized_default | sort -u | tr '\n' ' '; }
# A keyboard the system can type with: its input device is there.
types() { ls -d "$S/$1:1.0"/*/input/input* >/dev/null 2>&1 && echo types || echo "no input"; }
# The controller reset: every device on it drops off and comes back.
reset() {
    echo "$pci" >/sys/bus/pci/drivers/xhci_hcd/unbind
    sleep 1
    echo "$pci" >/sys/bus/pci/drivers/xhci_hcd/bind
    # Back, and udev done with them (udevadm settle does nothing in a chroot).
    for _ in $(seq 30); do
        [ -e "$S/$kbd/authorized" ] && [ -e "$S/$tab/authorized" ] && break
        sleep 1
    done
    sleep 3
}

for _ in $(seq 30); do
    kbd=$(place "QEMU USB Keyboard")
    tab=$(place "QEMU USB Tablet")
    [ -n "$kbd" ] && [ -n "$tab" ] && break
    sleep 1
done
[ -n "$kbd" ] && [ -n "$tab" ] || {
    ls -l "$S" /sys/bus/pci/drivers/ 2>&1
    for d in "$S"/*; do echo "${d##*/}: $(cat "$d/product" 2>&1)"; done
    lsmod 2>/dev/null | grep -iE "usb|hci|hid"
    fail "no USB keyboard or tablet in the VM"
}
pci=$(basename "$(readlink -f "$S/usb1/..")")
check "unlocked: the keyboard is in use" "$(auth "$kbd") $(types "$kbd")" "1 types"

ferro-usb-lock lock
check "lock: new devices not let in" "$(defaults)" "0 "
check "and what's plugged in noted, the owner's alone" \
    "$(cut -d' ' -f1 /run/ferro/usb-known | sort | tr '\n' ' ')$(stat -c %a /run/ferro/usb-known)" \
    "$(printf '%s\n' "$kbd" "$tab" | sort | tr '\n' ' ')600"

reset
check "locked, the keyboard drops off and comes back: let back in" "$(auth "$kbd") $(types "$kbd")" "1 types"
check "and the tablet too" "$(auth "$tab")" 1
check "and new devices still not let in" "$(defaults)" "0 "

# The keyboard comes back different (a lookalike in its place).
sed -i "s/^$kbd .*/$kbd 0000000000000000000000000000000000000000000000000000000000000000/" /run/ferro/usb-known
reset
check "one that comes back different: stays out" "$(auth "$kbd") $(types "$kbd")" "0 no input"
check "the other still let back in" "$(auth "$tab")" 1

# Locked by an older FerroOS (nothing noted): nothing let back in.
mv /run/ferro/usb-known /tmp/known
reset
check "nothing noted: stays out" "$(auth "$kbd") $(auth "$tab")" "0 0"
mv /tmp/known /run/ferro/usb-known

check "a name that isn't a place: refused" "$(ferro-usb-lock readmit ../usb1 >/dev/null 2>&1; echo $?)" 2
setpriv --reuid nobody --regid nogroup --clear-groups /usr/local/sbin/ferro-usb-lock readmit "$tab" >/dev/null 2>&1
check "not root: nothing" "$(auth "$tab")" 0
ferro-usb-lock readmit "$tab"
check "as root (udev): let back in" "$(auth "$tab")" 1

ferro-usb-lock unlock
check "unlock: new devices let in, nothing noted kept" "$(defaults)$([ -e /run/ferro/usb-known ] && echo kept)" "1 "
ferro-usb-lock readmit "$kbd"
check "unlocked, readmit does nothing" "$(auth "$kbd")" 0
reset
check "unlocked, everything in use again" "$(auth "$kbd") $(types "$kbd") $(auth "$tab")" "1 types 1"

echo "FERRO-BUILD-OK usb lock test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || {
    echo "== known"
    ls -l "$S"
    tail -20 /tmp/udevd.log
}
