#!/bin/sh
# The key wipe test VM's job, run by `cargo xtask keywipe-test` inside the
# minimal Debian that tools/vm/init.sh installs, on real encrypted volumes
# (dm-crypt, from Debian's own kernel package): every way FerroOS switches
# off takes the disk's key out of memory first, as the panic key does.
# - the last step of a shutdown (heavy/ferro-wipe-keys, run by systemd with
#   poweroff, reboot or halt): the key wiped; with kexec, left alone
# - the duress PIN at the logon or lock screen (heavy/check-password): the
#   volume's header erased and its key wiped
# ferro-usbkill is told (FERRO_USBKILL_TEST_NO_POWER_OFF) not to switch the
# VM off, and the duress PIN's own last resort (sysrq o) writes nowhere.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

kver=$(uname -r)
apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    cryptsetup-bin dmsetup argon2 util-linux login kmod "linux-image-$kver" >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install (is linux-image-$kver still in the archive?)"
}
modprobe dm-crypt || fail "modprobe dm-crypt"
modprobe loop || fail "modprobe loop"
install -m 755 /in/ferro-usbkill /usr/local/sbin/ferro-usbkill || fail "install ferro-usbkill"
mkdir -p /usr/local/lib/ferro-heavy /usr/lib/systemd/system-shutdown
install -m 755 /in/heavy/check-password /usr/local/lib/ferro-heavy/check-password || fail "install check-password"
install -m 755 /in/heavy/ferro-wipe-keys /usr/lib/systemd/system-shutdown/ferro-wipe-keys || fail "install ferro-wipe-keys"
export FERRO_USBKILL_TEST_NO_POWER_OFF=1

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}

# An encrypted volume NAME on a small file: LUKS2, its key in the table
# (not the kernel's keyring), so `dmsetup table --showkeys` shows it.
volume() {
    truncate -s 40M "/tmp/$1.img"
    dev=$(losetup -f --show "/tmp/$1.img") || fail "losetup $1"
    printf 'passphrase' | cryptsetup -q luksFormat --type luks2 --pbkdf pbkdf2 --pbkdf-force-iterations 1000 "$dev" - || fail "luksFormat $1"
    printf 'passphrase' | cryptsetup open --disable-keyring --key-file - "$dev" "$1" || fail "open $1"
    echo "$dev"
}
# Opened, with a key to see: or the test stops here (inside $(...), fail
# would only end the subshell).
opened() { [ -n "$1" ] && [ "$(key_of "$2" | wc -c)" -gt 64 ] || fail "volume $2 didn't open"; }
key_of() { dmsetup table --showkeys "$1" 2>/dev/null | awk '{ print $5 }'; }
# Whether the key the volume was opened with is still in the kernel.
key_kept() { [ -n "$2" ] && [ "$(key_of "$1")" = "$2" ] && echo kept || echo gone; }
suspended() { dmsetup info "$1" 2>/dev/null | grep -q SUSPENDED && echo yes || echo no; }
done_with() { # gone after the test: an error table, then removed
    dmsetup remove --force "$1" >/dev/null 2>&1
    losetup -d "$2" 2>/dev/null
    rm -f "/tmp/$1.img"
}

# kexec: another kernel starting needs the disk. Left alone.
d=$(volume keep)
opened "$d" keep
k=$(key_of keep)
check "a volume's key is there to wipe" "$([ ${#k} -ge 64 ] && echo yes)" yes
/usr/lib/systemd/system-shutdown/ferro-wipe-keys kexec
check "kexec: the key left" "$(key_kept keep "$k")" kept
check "kexec: the volume not paused" "$(suspended keep)" no
/usr/lib/systemd/system-shutdown/ferro-wipe-keys >/dev/null
check "nothing said: the key left" "$(key_kept keep "$k")" kept
done_with keep "$d"

# The last step of a shutdown, for each way off.
for how in poweroff reboot halt; do
    d=$(volume "off-$how")
    opened "$d" "off-$how"
    k=$(key_of "off-$how")
    out=$(/usr/lib/systemd/system-shutdown/ferro-wipe-keys "$how")
    check "$how: one key wiped" "$out" "wiped 1"
    check "$how: the key gone" "$(key_kept "off-$how" "$k")" gone
    check "$how: the volume paused" "$(suspended "off-$how")" yes
    done_with "off-$how" "$d"
done
check "off: anything else refused" "$(/usr/local/sbin/ferro-usbkill off sleep >/dev/null 2>&1; echo $?)" 2

# The duress PIN at the lock screen: the header erased and the key wiped.
useradd -m -u 1000 -s /bin/sh person || fail "useradd"
echo 'person:the-real-password' | chpasswd || fail "chpasswd"
mkdir -p /etc/ferro && chmod 755 /etc/ferro
salt=$(head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')
hash=$(printf '%s' 4711 | argon2 "$salt" -id -t 2 -m 12 -p 1 -l 32 -r) || fail "argon2"
echo "argon2id 2 12 $salt $hash" >/etc/ferro/duress.hash
chmod 600 /etc/ferro/duress.hash
d=$(volume ferro-system)
opened "$d" ferro-system
k=$(key_of ferro-system)
check "the right password: let in" "$(printf 'person\nthe-real-password\n' | /usr/local/lib/ferro-heavy/check-password; echo $?)" 0
check "the right password: the key left" "$(key_kept ferro-system "$k")" kept
# sysrq o, the duress PIN's last resort, written nowhere here.
printf 'person\n4711\n' | unshare -m sh -c 'mount --bind /dev/null /proc/sysrq-trigger && exec /usr/local/lib/ferro-heavy/check-password' >/dev/null
check "duress: refused" "$?" 1
check "duress: the key gone from memory" "$(key_kept ferro-system "$k")" gone
check "duress: the volume paused" "$(suspended ferro-system)" yes
check "duress: the header erased" "$(cryptsetup isLuks "$d" && echo still || echo erased)" erased
done_with ferro-system "$d"

echo "FERRO-BUILD-OK keywipe test: $FAILS checks failed"
