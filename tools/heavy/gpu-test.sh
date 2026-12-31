#!/bin/sh
# ferro-gpu's test, run by `cargo xtask gpu-test` inside the minimal Debian
# that tools/vm/init.sh installs, on made-up cards (folders like the
# kernel's, put over /sys/bus/pci/devices): an AMD one and an NVIDIA one
# the firmware starts on. Which gets the desktop as the monitor moves, and
# NVIDIA's driver told to run monitors without touching anyone's own setting.
# Then its Vulkan packages: which are missing, that Debian has them, and
# that an update adds each once.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

GPU=${GPU:-/in/heavy/ferro-gpu}
FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}

P=/tmp/gpu-pci
NV=0000:03:00.0
AMD=0000:0a:00.0
mkdir -p "$P/$NV/drm/card1" "$P/$AMD/drm/card0/card0-HDMI-A-1" /tmp/gpu-drv/nvidia /tmp/gpu-drv/amdgpu
echo 0x030000 | tee "$P/$NV/class" >"$P/$AMD/class"
echo 1 >"$P/$NV/boot_vga"
echo 0 >"$P/$AMD/boot_vga"
ln -s /tmp/gpu-drv/nvidia "$P/$NV/driver"
ln -s /tmp/gpu-drv/amdgpu "$P/$AMD/driver"
mount --bind "$P" /sys/bus/pci/devices || fail "mount"
mkdir -p /etc/ferro

amd() { echo "$1" >"$P/$AMD/drm/card0/card0-HDMI-A-1/status"; }
nv() { mkdir -p "$P/$NV/drm/card1/card1-DP-1"; echo "$1" >"$P/$NV/drm/card1/card1-DP-1/status"; }
desktop() { echo "desktop = $1" >/etc/ferro/gpu.conf; }
drawn() { sh "$GPU" xorg --print | sed -n 's/^ *\(BusID\|Driver\) *"\(.*\)"$/\2/p' | tr '\n' ' '; }
ON_AMD="PCI:10@0:0:0 modesetting "
ON_NV="PCI:3@0:0:0 nvidia "

# The driver without monitor sockets, as it was.
desktop auto
amd connected
check "auto, monitor on the AMD card" "$(drawn)" "$ON_AMD"
# With them.
nv disconnected
check "auto, the NVIDIA card's sockets empty" "$(drawn)" "$ON_AMD"
amd disconnected
nv connected
check "auto, monitor on the NVIDIA card" "$(drawn)" "$ON_NV"
desktop $AMD
check "the AMD card chosen, monitor moved to the NVIDIA one" "$(drawn)" "$ON_NV"
nv disconnected
check "the AMD card chosen, no monitor on either" "$(drawn)" "$ON_AMD"
amd connected
nv connected
check "the AMD card chosen, a monitor on both" "$(drawn)" "$ON_AMD"
desktop $NV
check "the NVIDIA card chosen, a monitor on both" "$(drawn)" "$ON_NV"
nv disconnected
check "the NVIDIA card chosen, monitor moved to the AMD one" "$(drawn)" "$ON_AMD"
desktop 0000:77:00.0
check "a card that's gone" "$(drawn)" "$ON_AMD"

M=/etc/modprobe.d
mkdir -p $M
sh "$GPU" nvidia-screen || fail "nvidia-screen"
check "monitors on" "$(grep -h ^options $M/ferro-nvidia.conf | tr '\n' ' ')" "options nvidia-drm modeset=1 options nvidia-current-drm modeset=1 "
check "readable" "$(stat -c %a $M/ferro-nvidia.conf)" 644
was=$(ls -i $M/ferro-nvidia.conf)
sh "$GPU" nvidia-screen
check "once only" "$(ls -i $M/ferro-nvidia.conf)" "$was"
rm $M/ferro-nvidia.conf
for own in "options nvidia-drm modeset=0" "options nvidia_drm fbdev=1 modeset=1" "options nvidia-current-drm modeset=1"; do
    echo "$own" >$M/mine.conf
    sh "$GPU" nvidia-screen
    check "left alone: $own" "$(ls $M | grep -c ferro-nvidia)" 0
done
echo "#options nvidia-drm modeset=0" >$M/mine.conf
sh "$GPU" nvidia-screen
check "a comment isn't a setting" "$(ls $M | grep -c ferro-nvidia)" 1

umount /sys/bus/pci/devices

# dpkg-query and apt-get stand-ins: what's installed is a line each in $HAVE.
HAVE=/tmp/have
S=/tmp/stand-ins
mkdir -p $S
cat >$S/dpkg-query <<'EOF'
#!/bin/sh
for p; do :; done
grep -qxF -e "$p" -e "$p:amd64" /tmp/have && echo "install ok installed"
EOF
cat >$S/apt-get <<'EOF'
#!/bin/sh
[ -e /tmp/offline ] && exit 100
for p; do :; done
case "$p" in *:i386) ;; *) p=$p:amd64 ;; esac
echo "$p" | tee -a /tmp/have >>/tmp/asked
EOF
chmod 755 $S/*
missing() {
    printf '%s\n' "$@" >$HAVE
    PATH=$S:$PATH sh "$GPU" nvidia-vulkan | tr '\n' ' '
}
check "no NVIDIA driver" "$(missing libvulkan1:amd64 libvulkan1:i386)" ""
check "the driver alone" "$(missing nvidia-driver:amd64 libvulkan1:amd64)" "nvidia-vulkan-icd "
check "with 32-bit Vulkan" "$(missing nvidia-driver:amd64 libvulkan1:i386)" "nvidia-vulkan-icd nvidia-driver-libs:i386 nvidia-vulkan-icd:i386 "
check "only the 32-bit one there" "$(missing nvidia-driver:amd64 libvulkan1:i386 nvidia-driver-libs:i386 nvidia-vulkan-icd:i386)" "nvidia-vulkan-icd "
check "the older driver" "$(missing nvidia-tesla-535-driver:amd64 libvulkan1:i386)" "nvidia-tesla-535-vulkan-icd nvidia-tesla-535-driver-libs:i386 nvidia-tesla-535-vulkan-icd:i386 "
check "nothing missing" "$(missing nvidia-driver:amd64 nvidia-vulkan-icd:amd64)" ""

# ferro-update's own lines.
{
    echo 'STATE=/tmp/state; APT=apt-get'
    sed -n '/^record() {/,/^}/p' /in/heavy/ferro-update
    sed -n '/# And without its Vulkan/,/^    done/p' /in/heavy/ferro-update | sed 's#/usr/local/bin/ferro-gpu#sh $GPU#'
} >/tmp/catchup.sh
grep -q 'nvidia-vulkan' /tmp/catchup.sh || fail "ferro-update's Vulkan lines weren't found"
catchup() { : >/tmp/asked; GPU=$GPU PATH=$S:$PATH sh /tmp/catchup.sh >/dev/null; tr '\n' ' ' </tmp/asked; }
printf '%s\n' nvidia-driver:amd64 >$HAVE
touch /tmp/offline
check "an update offline" "$(catchup)" ""
rm /tmp/offline
check "the next update adds it" "$(catchup)" "nvidia-vulkan-icd:amd64 "
check "then nothing more" "$(catchup)" ""
echo nvidia-driver:amd64 >$HAVE
check "taken out by hand, it stays out" "$(catchup)" ""

# Debian really has them all, and they go together (nothing is installed).
sed -i 's/ main.*/ main contrib non-free non-free-firmware/' /etc/apt/sources.list
dpkg --add-architecture i386
apt-get update -q >/tmp/apt.log 2>&1 || { tail /tmp/apt.log; fail "apt update"; }
for d in "nvidia libcuda1 nvidia-smi" "nvidia-tesla-535 libnvidia-tesla-535-cuda1 nvidia-tesla-535-smi"; do
    set -- $d
    apt-get -s install --no-install-recommends "$1-driver" "$2" "$3" "$1-vulkan-icd" libvulkan1:i386 \
        "$1-driver-libs:i386" "$1-vulkan-icd:i386" >/tmp/apt.log 2>&1
    check "Debian's $1 packages go together" "$? $(grep -cE "^Inst $1-vulkan-icd(:i386)? " /tmp/apt.log)" "0 2"
done
apt-get -s install --no-install-recommends wine wine64 wine32:i386 libvulkan1:i386 >/tmp/apt.log 2>&1
check "Wine with 32-bit Vulkan" "$? $(grep -cE '^Inst (wine32|libvulkan1):i386 ' /tmp/apt.log)" "0 2"
[ "$FAILS" -eq 0 ] || fail "$FAILS checks failed"
echo "FERRO-BUILD-OK gpu test: 0 checks failed"
