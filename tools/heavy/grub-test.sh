#!/bin/sh
# The boot menu test VM's job, run by `cargo xtask grub-test` inside the
# minimal Debian that tools/vm/init.sh installs: Debian's own menu script
# (/etc/grub.d/10_linux), with FerroOS's settings (harden.sh) and the boot
# password's --unrestricted (ferro-boot-password), lists no recovery-mode
# entry; and ferro-update's catch-up adds the setting to an older install
# once, puts the file back if the menu can't be remade, and leaves a newer
# one as it is.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends grub-common grub2-common >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}
[ -x /etc/grub.d/10_linux ] || fail "no 10_linux"

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}

# A kernel to list (10_linux only looks at the names).
mkdir -p /boot
: >/boot/vmlinuz-6.12.99-amd64
: >/boot/initrd.img-6.12.99-amd64
printf 'GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX=""\n' >/etc/default/grub
mkdir -p /etc/default/grub.d
# FerroOS's settings, exactly as harden.sh writes them.
sed -n "/^cat >\/etc\/default\/grub.d\/60-ferro-heavy.cfg <<'EOF'$/,/^EOF$/p" /in/heavy/harden.sh | sed '1d;$d' >/etc/default/grub.d/60-ferro-heavy.cfg
grep -q GRUB_CMDLINE_LINUX_DEFAULT /etc/default/grub.d/60-ferro-heavy.cfg || fail "no settings in harden.sh"
# The boot password's change to Debian's entries.
sed -i 's/^CLASS="\(.*\)"$/CLASS="\1 --unrestricted"/' /etc/grub.d/10_linux
grep -q '^CLASS=.*--unrestricted' /etc/grub.d/10_linux || fail "CLASS"

# What grub-mkconfig does with them: read the settings, then run the
# script. (grub-mkconfig itself needs a real disk under / to ask GRUB about.)
menu() {
    (
        set -a
        . /etc/default/grub
        for f in /etc/default/grub.d/*.cfg; do . "$f"; done
        GRUB_DEVICE=/dev/vda2 GRUB_DEVICE_UUID=00000000-0000-0000-0000-000000000001 GRUB_DEVICE_BOOT=/dev/vda2 GRUB_FS=ext4
        pkgdatadir=/usr/share/grub
        # grub-mkconfig's own default.
        GRUB_RECOVERY_TITLE="recovery mode"
        set +a
        sh /etc/grub.d/10_linux 2>/dev/null
    )
}
entries() { grep -c '^[[:space:]]*menuentry ' ; }
# A recovery entry: its title, and the kernel started with single (rescue).
recovery() { grep -Eci 'recovery mode|^[[:space:]]*linux[[:space:]].* single( |$)' ; }
unrestricted() { grep '^[[:space:]]*menuentry ' | grep -vc -- '--unrestricted' ; }

menu >/tmp/menu-new.cfg
check "Debian's entries are listed" "$([ "$(entries </tmp/menu-new.cfg)" -ge 1 ] && echo yes)" yes
check "no recovery-mode entry" "$(recovery </tmp/menu-new.cfg)" 0
check "every entry starts without the password" "$(unrestricted </tmp/menu-new.cfg)" 0
grep -o -- 'lockdown=confidentiality' /tmp/menu-new.cfg | head -n1 >/tmp/lockdown
check "FerroOS's kernel options are in it" "$(cat /tmp/lockdown)" lockdown=confidentiality

# An install from before: the setting not there yet; recovery entries.
G=/etc/default/grub.d/60-ferro-heavy.cfg
grep -v -e '^GRUB_DISABLE_RECOVERY=' -e 'recovery mode' -e 'menu.s password (ferro-boot-password)' -e 'Recovery is the USB stick' "$G" >/tmp/old.cfg
cp /tmp/old.cfg "$G"
menu >/tmp/menu-old.cfg
check "before: recovery entries (as the audit found)" "$([ "$(recovery </tmp/menu-old.cfg)" -ge 1 ] && echo yes)" yes
check "before: and they start without the password" "$(unrestricted </tmp/menu-old.cfg)" 0

# ferro-update's catch-up, on its own, with update-grub as asked.
awk '/^# No "recovery mode" entries in the boot menu \(see harden.sh\)/,/^fi$/' /in/heavy/ferro-update >/tmp/catch-up.sh
grep -q GRUB_DISABLE_RECOVERY /tmp/catch-up.sh || fail "no catch-up in ferro-update"
mkdir -p /tmp/stub
run_catch_up() { # run_catch_up <update-grub's exit code>
    printf '#!/bin/sh\necho run >>/tmp/update-grub.runs\nexit %s\n' "$1" >/tmp/stub/update-grub
    chmod 755 /tmp/stub/update-grub
    PATH=/tmp/stub:$PATH G=$G sh -c '. /tmp/catch-up.sh' >/tmp/catch-up.log 2>&1
}
rm -f /tmp/update-grub.runs
run_catch_up 0
menu >/tmp/menu-caught-up.cfg
check "catch-up: no recovery entry after" "$(recovery </tmp/menu-caught-up.cfg)" 0
check "catch-up: the menu remade" "$(wc -l </tmp/update-grub.runs)" 1
check "catch-up: says so" "$(grep -c 'no recovery-mode entries now' /tmp/catch-up.log)" 1
cp "$G" /tmp/after-once.cfg
run_catch_up 0
check "catch-up: once only" "$(cmp -s "$G" /tmp/after-once.cfg && wc -l </tmp/update-grub.runs)" 1
check "catch-up: the file still reads" "$(sh -n "$G" && echo ok)" ok

# The menu can't be remade: the file as it was, the menu remade from it.
cp /tmp/old.cfg "$G"
rm -f /tmp/update-grub.runs
run_catch_up 1
check "failed: the file as it was" "$(cmp -s "$G" /tmp/old.cfg && echo same)" same
check "failed: said" "$(grep -c "couldn't take the recovery-mode entries out" /tmp/catch-up.log)" 1

# Memory encryption (ferro-mem-encrypt), on a made-up processor and start
# line (in a mount namespace of its own), with update-grub as asked.
cp /tmp/after-once.cfg "$G"
install -m 755 /in/heavy/ferro-mem-encrypt /usr/local/sbin/ferro-mem-encrypt
mkdir -p /usr/local/sbin
printf '#!/bin/sh\necho run >>/tmp/update-grub.runs\nexit 0\n' >/tmp/stub/update-grub
chmod 755 /tmp/stub/update-grub
me() { # me CPU CMDLINE ARGS...: CPU amd, amd-sme, amd-tsme or intel; CMDLINE on or off
    cpu=$1 line=$2
    shift 2
    case "$cpu" in
    intel) printf 'vendor_id\t: GenuineIntel\nflags\t\t: fpu tme\n' ;;
    amd | amd-tsme) printf 'vendor_id\t: AuthenticAMD\nflags\t\t: fpu sev\n' ;;
    amd-sme) printf 'vendor_id\t: AuthenticAMD\nflags\t\t: fpu sme sev\n' ;;
    esac >/tmp/cpuinfo
    # What the security processor's driver says of the firmware.
    mkdir -p /tmp/pci/0000:0a:00.2
    if [ "$cpu" = amd-tsme ]; then echo 1; else echo 0; fi >/tmp/pci/0000:0a:00.2/tsme_status
    if [ "$line" = on ]; then echo "BOOT_IMAGE=/vmlinuz quiet mem_encrypt=on" >/tmp/cmdline; else echo "BOOT_IMAGE=/vmlinuz quiet" >/tmp/cmdline; fi
    PATH=/tmp/stub:$PATH unshare -m sh -c 'mount --bind /tmp/cpuinfo /proc/cpuinfo && mount --bind /tmp/cmdline /proc/cmdline && mount --bind /tmp/pci /sys/bus/pci/devices && exec /usr/local/sbin/ferro-mem-encrypt "$@"' sh "$@"
}
M=/etc/default/grub.d/61-ferro-mem-encrypt.cfg
check "memory: Intel can't" "$(me intel off status)" unsupported
check "memory: Intel: on refused" "$(me intel off on >/dev/null 2>&1; echo $?)" 1
check "memory: AMD, not asked" "$(me amd-sme off status)" off
rm -f /tmp/update-grub.runs
check "memory: on says the firmware's needed" "$(me amd off on | grep -c SMEE)" 1
check "memory: the menu remade" "$(wc -l </tmp/update-grub.runs)" 1
check "memory: asked, not started yet" "$(me amd-sme off status)" restart
check "memory: started, firmware not allowing" "$(me amd on status)" firmware
check "memory: started, encrypting" "$(me amd-sme on status)" active
check "memory: started, the firmware encrypting" "$(me amd-tsme on status)" tsme
check "memory: not asked, the firmware encrypting" "$(me amd-tsme off status)" tsme
menu >/tmp/menu-mem.cfg
check "memory: in the menu's kernel line" "$(grep -c 'linux.*lockdown=confidentiality.* mem_encrypt=on' /tmp/menu-mem.cfg)" "$(entries </tmp/menu-mem.cfg)"
check "memory: FerroOS's options kept" "$(grep -c 'mem_encrypt=on' /tmp/menu-mem.cfg)" "$(grep -c 'lockdown=confidentiality' /tmp/menu-mem.cfg)"
check "memory: off" "$(me amd-sme on off >/dev/null; [ -f "$M" ] && echo still || echo gone)" gone
menu >/tmp/menu-mem.cfg
check "memory: off, not in the menu" "$(grep -c mem_encrypt /tmp/menu-mem.cfg)" 0
printf '#!/bin/sh\nexit 1\n' >/tmp/stub/update-grub
check "memory: the menu can't be remade: refused" "$(me amd-sme off on >/dev/null 2>&1; echo $?)" 1
check "memory: and nothing left asked" "$([ -f "$M" ] && echo still || echo gone)" gone

echo "FERRO-BUILD-OK grub test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || {
    echo "== new menu"
    cat /tmp/menu-new.cfg
    echo "== catch-up log"
    cat /tmp/catch-up.log
}
