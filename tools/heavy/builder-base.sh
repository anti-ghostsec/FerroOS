#!/bin/sh
# The FerroOS Heavy image build VM's job, run by `cargo xtask heavy-iso`
# inside the minimal Debian that tools/vm/init.sh installs. Builds the system
# FerroOS Heavy ships: Debian's smallest base, the packages in
# heavy/packages.txt, our desktop (ferro-wm) and the hardening
# (heavy/harden.sh). Packs it into an image that runs straight from the
# installation medium and that `ferro-install` copies to a disk, with no
# network. The boot loader and kernel are Debian's signed ones, so it starts
# with Secure Boot on. Writes the ISO as a tar stream onto /dev/vda.
# @SUITE@, @PACKAGES@ and @BOOT_OPTIONS@ are filled in by xtask.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

# show_errors <log>: what went wrong, not just how the log ends: apt and
# dpkg give the reason (a missing package, a full disk) well before their
# closing summary.
show_errors() {
    grep -E -i -B2 -A4 '^E:|dpkg: error|error processing|No space left|unable to|Unable to locate|failed' "$1" | tail -60
    echo "-- end of $1:"
    tail -20 "$1"
    df -h / 2>/dev/null
}

R=/build/root
mkdir -p /build /out /iso/live /iso/boot/grub /iso/.disk

echo "== installing build tools"
apt-get -o Acquire::Retries=5 update -q >/tmp/apt.log 2>&1 && apt-get -o Acquire::Retries=5 install -y -q --no-install-recommends \
    debootstrap debian-archive-keyring mount squashfs-tools xorriso mtools grub-common grub-pc-bin >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}

echo "== installing the base system"
debootstrap --variant=minbase --arch=amd64 --force-check-gpg \
    --components=main,contrib,non-free,non-free-firmware @SUITE@ $R \
    http://deb.debian.org/debian >/tmp/debootstrap.log 2>&1 || {
    tail -20 /tmp/debootstrap.log
    fail "debootstrap"
}

echo "== installing FerroOS Heavy's packages"
mount -t proc proc $R/proc && mount -t sysfs sys $R/sys && mount -t devtmpfs dev $R/dev || fail "mount"
mkdir -p $R/dev/pts && mount -t devpts devpts $R/dev/pts
# Nothing may start services inside the image while it's being built.
printf '#!/bin/sh\nexit 101\n' >$R/usr/sbin/policy-rc.d && chmod 755 $R/usr/sbin/policy-rc.d
cp /etc/resolv.conf $R/etc/resolv.conf
# A download the mirror drops half way is tried again, rather than failing
# the build (while it's built only: taken out before it's packed).
echo 'Acquire::Retries "5";' >$R/etc/apt/apt.conf.d/99-ferro-build-retries
chroot $R /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive \
    apt-get install -y -q --no-install-recommends @PACKAGES@ >/tmp/packages.log 2>&1 || {
    show_errors /tmp/packages.log
    fail "install packages"
}

echo "== adding our desktop and the hardening"
# Our own programs: the window manager and taskbar, the file manager, the
# Command Prompt, the Task Manager, the logon screen, the installer window.
# Static binaries; they need nothing from the system.
install -m 755 /in/bin/ferro-wm /in/bin/ferro-files /in/bin/ferro-properties /in/bin/ferro-rename /in/bin/ferro-askpass /in/bin/ferro-cmd /in/bin/ferro-logon /in/bin/ferro-setup \
    /in/bin/ferro-taskmgr /in/bin/ferro-appearance /in/bin/ferro-network \
    /in/bin/ferro-volume /in/bin/ferro-enhancer /in/bin/ferro-datetime /in/bin/ferro-associations /in/bin/ferro-screensaver /in/bin/ferro-viewer /in/bin/ferro-archive \
    /in/bin/ferro-jail /in/bin/ferro-program-props /in/bin/ferro-snip /in/bin/ferro-info /in/bin/ferro-settings /in/bin/ferro-notifications /in/bin/ferro-clipboard /in/bin/ferro-flyout /in/bin/ferro-backup /in/bin/ferro-automount /in/bin/ferro-updates /in/bin/ferro-programs /in/bin/ferro-drives /in/bin/ferro-share /in/bin/ferro-shared /in/bin/ferro-xgate /in/bin/ferro-echo $R/usr/local/bin/ || fail "our programs"
install -m 755 /in/heavy/ferro-install /in/heavy/ferro-heavy /in/heavy/ferro-terminal /in/heavy/ferro-torbrowser /in/heavy/ferro-inhibit /in/heavy/ferro-vm /in/heavy/ferro-uninstall \
    /in/heavy/ferro-installer /in/heavy/ferro-video /in/heavy/ferro-update /in/heavy/ferro-wisp-update /in/heavy/ferro-folio-update /in/heavy/ferro-leaflet-update /in/heavy/ferro-gpu /in/heavy/ferro-audio /in/heavy/ferro-quiet $R/usr/local/bin/ || fail "tools"
# pkexec through sudo and the Run as administrator box (see ferro-pkexec):
# "... as Administrator" shortcuts that packages add work without a polkit agent.
install -m 755 /in/heavy/ferro-pkexec $R/usr/local/bin/pkexec || fail "pkexec"
# The Sound Enhancer: its plugin, which alsa-lib runs in every program that
# plays sound (ferro-audio puts it in ~/.asoundrc), and its Start menu entry.
install -D -m 644 /in/heavy/ferro-enhancer.so $R/usr/local/lib/ferro-heavy/ladspa/ferro-enhancer.so || fail "Sound Enhancer"
mkdir -p $R/usr/local/share/applications
printf '[Desktop Entry]\nType=Application\nName=Sound Enhancer\nComment=Volume boost, bass boost and equalizer for all sound\nExec=ferro-enhancer\nCategories=AudioVideo;Audio;Mixer;\n' \
    >$R/usr/local/share/applications/ferro-enhancer.desktop
# System sounds: ferro-sound plays them unless they're off in Appearance.
install -m 755 /in/heavy/ferro-sound $R/usr/local/bin/ferro-sound || fail "ferro-sound"
mkdir -p $R/usr/local/share/ferro/sounds
install -m 644 /in/heavy/sounds/*.wav $R/usr/local/share/ferro/sounds/ || fail "sounds"
mkdir -p $R/usr/local/sbin
install -m 755 /in/heavy/ferro-tor /in/heavy/ferro-portal /in/heavy/ferro-restore /in/heavy/ferro-switch-hardware /in/heavy/ferro-vpn /in/heavy/ferro-vm-vpn-killswitch \
    /in/heavy/ferro-endtask /in/heavy/ferro-limit /in/heavy/ferro-tmp-clean /in/heavy/ferro-usb-lock /in/heavy/ferro-drive /in/heavy/ferro-update-hold /in/heavy/ferro-trim /in/heavy/ferro-bootcheck /in/heavy/ferro-boot-password /in/heavy/ferro-mem-encrypt /in/heavy/ferro-shared-gate $R/usr/local/sbin/ || fail "ferro-tor"
# Encrypted extra drives that open at startup are mounted under here.
mkdir -p $R/Drives
# Properties > Restricted's root half: run with sudo, the password asked.
install -m 755 /in/bin/ferro-restrict $R/usr/local/sbin/ || fail "ferro-restrict"
# USB Kill: its service always runs; Settings > USB Kill turns it on.
install -m 755 /in/bin/ferro-usbkill $R/usr/local/sbin/ || fail "ferro-usbkill"
# Start > Help.
mkdir -p $R/usr/local/share/ferro
install -m 644 /in/heavy/help.txt $R/usr/local/share/ferro/help.txt || fail "help"
# The Debian packages this release has, and the ones it dropped: the update
# bundle carries them, and ferro-update adds and removes packages from them.
# This system has had every one already (so one someone uninstalls later
# isn't put back) and has nothing left to remove.
install -m 644 /in/heavy/packages.list /in/heavy/packages-removed.list $R/usr/local/share/ferro/ || fail "package lists"
mkdir -p -m 755 $R/var/lib/ferro
sort -u /in/heavy/packages.list >$R/var/lib/ferro/packages-added
sort -u /in/heavy/packages-removed.list >$R/var/lib/ferro/packages-removed
# Which release this is (the release workflow writes it), so ferro-updates
# knows whether a newer one is out. Brought along by each update.
if [ -f /in/heavy/release ]; then
    install -m 644 /in/heavy/release $R/usr/local/share/ferro/release || fail "release"
fi
# Tor's built-in bridges (Network > Pluggable Transports).
install -m 644 /in/heavy/tor-bridges.conf $R/usr/local/share/ferro/tor-bridges.conf || fail "tor bridges"
install -m 644 /in/heavy/dunst/50-ferro.conf $R/usr/local/share/ferro/dunst-ferro.conf || fail "notifications"
# The Command Prompt's window (Alacritty; ferro-terminal points it here).
install -m 644 /in/heavy/alacritty.toml $R/usr/local/share/ferro/alacritty.toml || fail "terminal settings"
mkdir -p $R/etc/xdg/dunst/dunstrc.d
install -m 644 /in/heavy/dunst/50-ferro.conf $R/etc/xdg/dunst/dunstrc.d/50-ferro.conf || fail "notifications"
# The Video Player (ferro-video): mpv's settings, keys and scripts. Debian's
# own mpv entry in the Start menu is replaced by one that starts it.
mkdir -p $R/usr/local/share/ferro/mpv $R/usr/local/share/applications
install -m 644 /in/heavy/mpv/* $R/usr/local/share/ferro/mpv/ || fail "video player"
# `mpv` is FerroOS's (heavy/mpv-command, the Video Player's jail and look),
# /usr/bin/mpv too: Debian's own is moved out of PATH (and stays there
# through its updates), where only ferro-video starts it.
install -m 755 /in/heavy/mpv-command $R/usr/local/bin/mpv || fail "mpv command"
mkdir -p $R/usr/libexec/ferro
# The password keyring is the one the logon unlocks (desktop-session), not
# Debian's own that the service manager would start empty at each log on.
mkdir -p $R/etc/systemd/user
for unit in gnome-keyring-daemon.socket gnome-keyring-daemon.service; do
    rm -f $R/etc/systemd/user/*.wants/$unit
    ln -sfn /dev/null $R/etc/systemd/user/$unit || fail "keyring: Debian's own off"
done
chroot $R dpkg-divert --quiet --local --rename --divert /usr/libexec/ferro/mpv --add /usr/bin/mpv &&
    ln -sfn /usr/local/bin/mpv $R/usr/bin/mpv && [ -x $R/usr/libexec/ferro/mpv ] || fail "moving Debian's mpv aside"
printf '[Desktop Entry]\nType=Application\nName=Video Player\nComment=Plays videos, silent at first, looping\nExec=ferro-video %%F\nCategories=AudioVideo;Video;Player;\n' \
    >$R/usr/local/share/applications/mpv.desktop

mkdir -p $R/usr/share/backgrounds
cp -f /in/heavy/wallpapers/*.bmp $R/usr/share/backgrounds/ 2>/dev/null || true

echo "== adding the phone mounter"
# Phones (MTP) are opened with aft-mtp-mount, from Debian's
# android-file-transfer: it reads from the phone as a file is read, where
# jmtpfs copies each whole file into /tmp (memory, here) before handing over
# a byte. Only that one program: the package's own window would bring Qt.
# It needs libfuse2t64 (heavy/packages.txt); ferro-automount starts it.
chroot $R /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin sh -c 'cd /tmp && apt-get download -q android-file-transfer' >/tmp/aft.log 2>&1 &&
    mkdir -p /tmp/aft && dpkg-deb -x $R/tmp/android-file-transfer_*.deb /tmp/aft &&
    install -m 755 /tmp/aft/usr/bin/aft-mtp-mount $R/usr/local/bin/aft-mtp-mount || {
    tail -5 /tmp/aft.log
    fail "aft-mtp-mount"
}
rm -f $R/tmp/android-file-transfer_*.deb

echo "== adding Wisp, the web browser"
# Built from github.com/anti-ghostsec/wisp by tools/heavy/build-wisp.sh,
# against this Debian's WebKitGTK (heavy/packages.txt has what it runs on).
# The program in ferro-heavy's folder, its plugins with FerroOS's other
# files, and `wisp` on the PATH to start it: all of it in the update bundle.
install -D -m 755 /in/wisp/wisp $R/usr/local/lib/ferro-heavy/wisp/wisp || fail "Wisp"
# Which Wisp this is: ferro-wisp-update installs a newer build when Wisp has one.
install -m 644 /in/wisp/commit $R/usr/local/lib/ferro-heavy/wisp/commit || fail "Wisp's commit"
# The parts updates can leave out (Settings > Updates, ferro-update-hold).
install -D -m 644 /in/heavy/components.list $R/usr/local/share/ferro/components.list || fail "components.list"
# Its plugins next to the program, where Wisp takes them as its own (built
# in: no asking, and none of yours can stand in for them).
cp -r /in/wisp/plugins $R/usr/local/lib/ferro-heavy/wisp/plugins || fail "Wisp's plugins"
chmod -R u=rwX,go=rX $R/usr/local/lib/ferro-heavy/wisp/plugins
cat >$R/usr/local/bin/wisp <<'EOF'
#!/bin/sh
# Wisp, the web browser, with the plugins FerroOS comes with (next to it).
exec /usr/local/lib/ferro-heavy/wisp/wisp "$@"
EOF
chmod 755 $R/usr/local/bin/wisp
mkdir -p $R/usr/local/share/applications
cat >$R/usr/local/share/applications/wisp.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Wisp
GenericName=Web Browser
Comment=Browse the web, privately
Exec=wisp %U
Terminal=false
Categories=Network;WebBrowser;
MimeType=text/html;application/xhtml+xml;x-scheme-handler/http;x-scheme-handler/https;
StartupWMClass=io.github.wisp.Browser
EOF
# Our viewer and video player, for Share (ferro-share) to offer: what they
# open. NoDisplay: not in the Start menu, which has them already.
cat >$R/usr/local/share/applications/ferro-viewer.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Image Viewer
Exec=ferro-viewer %f
NoDisplay=true
MimeType=image/png;image/jpeg;image/webp;image/gif;image/bmp;image/svg+xml;application/vnd.comicbook+zip;
EOF
cat >$R/usr/local/share/applications/ferro-archive.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Archive
Exec=ferro-archive %f
NoDisplay=true
MimeType=application/zip;application/x-7z-compressed;application/vnd.rar;application/x-rar;
EOF
cat >$R/usr/local/share/applications/ferro-video.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Video Player
Exec=ferro-video %f
NoDisplay=true
MimeType=video/mp4;video/webm;video/x-matroska;video/quicktime;video/x-msvideo;audio/mpeg;audio/ogg;audio/opus;audio/flac;audio/x-wav;audio/mp4;
EOF

echo "== adding Folio, the text editor"
# From github.com/anti-ghostsec/folio (tools/heavy/get-folio.sh): Python on
# GTK 4 and WebKitGTK (heavy/packages.txt), in ferro-heavy's folder, and
# `folio` on the PATH to start it. ferro-folio-update installs a newer build
# when Folio has one.
mkdir -p $R/usr/local/lib/ferro-heavy
cp -r /in/folio $R/usr/local/lib/ferro-heavy/folio || fail "Folio"
chmod -R u=rwX,go=rX $R/usr/local/lib/ferro-heavy/folio
cat >$R/usr/local/bin/folio <<'EOF'
#!/bin/sh
# Folio, the text editor.
exec python3 /usr/local/lib/ferro-heavy/folio/folio.py "$@"
EOF
chmod 755 $R/usr/local/bin/folio
install -D -m 644 /in/folio/icons/hicolor/scalable/apps/folio.svg $R/usr/local/share/icons/hicolor/scalable/apps/folio.svg || fail "Folio's icon"
cat >$R/usr/local/share/applications/folio.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Folio
GenericName=Text Editor
Comment=A calm, private editor for writing and code
Exec=folio %F
Icon=folio
Terminal=false
Categories=Utility;TextEditor;
MimeType=text/plain;text/markdown;text/x-python;text/x-csrc;text/x-chdr;text/x-c++src;text/x-rust;text/css;text/csv;text/x-log;application/json;application/javascript;application/x-shellscript;application/xml;application/toml;application/x-yaml;
StartupNotify=true
EOF

echo "== adding Leaflet, the PDF and document app"
# From github.com/anti-ghostsec/leaflet (tools/heavy/get-leaflet.sh: its
# signed release for the commit in heavy/leaflet.commit): Python on GTK 4
# and WebKitGTK like Folio, in ferro-heavy's folder, and `leaflet` on the
# PATH to start it in its Classic look (heavy/leaflet). ferro-leaflet-update
# installs a newer build when Leaflet has one.
cp -r /in/leaflet $R/usr/local/lib/ferro-heavy/leaflet || fail "Leaflet"
chmod -R u=rwX,go=rX $R/usr/local/lib/ferro-heavy/leaflet
install -m 755 /in/heavy/leaflet $R/usr/local/bin/leaflet || fail "Leaflet's starter"
install -D -m 644 /in/leaflet/icons/hicolor/scalable/apps/leaflet.svg $R/usr/local/share/icons/hicolor/scalable/apps/leaflet.svg || fail "Leaflet's icon"
install -m 644 /in/heavy/leaflet.desktop $R/usr/local/share/applications/leaflet.desktop || fail "Leaflet's menu entry"

echo "== adding PawKey, the authenticator"
# From github.com/anti-ghostsec/PawKey (tools/heavy/get-pawkey.sh: the very
# release written in heavy/pawkey.release): one program on GTK 4 and
# libsoup 3, both here for Wisp. Newer ones come with FerroOS's updates.
mkdir -p $R/usr/local/lib/ferro-heavy/pawkey
cp /in/pawkey/* $R/usr/local/lib/ferro-heavy/pawkey/ || fail "PawKey"
chmod -R u=rwX,go=rX $R/usr/local/lib/ferro-heavy/pawkey
chmod 755 $R/usr/local/lib/ferro-heavy/pawkey/pawkey
cat >$R/usr/local/bin/pawkey <<'EOF'
#!/bin/sh
# PawKey, the authenticator.
exec /usr/local/lib/ferro-heavy/pawkey/pawkey "$@"
EOF
chmod 755 $R/usr/local/bin/pawkey
install -D -m 644 /in/pawkey/pawkey.svg $R/usr/local/share/icons/hicolor/scalable/apps/pawkey.svg || fail "PawKey's icon"
install -m 644 /in/heavy/pawkey.desktop $R/usr/local/share/applications/pawkey.desktop || fail "PawKey's menu entry"
chroot $R ldd /usr/local/lib/ferro-heavy/pawkey/pawkey | grep "not found" && fail "PawKey is missing a library"

# Skeleton desktop shortcuts for Wisp and Command Prompt
mkdir -p $R/etc/skel/Desktop
cp $R/usr/local/share/applications/wisp.desktop $R/etc/skel/Desktop/Wisp.desktop
chmod 755 $R/etc/skel/Desktop/Wisp.desktop

cat >$R/etc/skel/Desktop/Terminal.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Command Prompt
Comment=Command Prompt
Exec=ferro-terminal
Icon=utilities-terminal
Terminal=false
Categories=System;TerminalEmulator;
EOF
chmod 755 $R/etc/skel/Desktop/Terminal.desktop

install -m 755 /in/heavy/harden.sh $R/tmp/harden.sh
chroot $R /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin /bin/sh /tmp/harden.sh >/tmp/harden.log 2>&1 || {
    tail -20 /tmp/harden.log
    fail "harden"
}
rm -f $R/tmp/harden.sh

echo "== bringing it up to date"
# harden.sh pointed apt at the security updates too: ship today's kernel
# and fixes, not the last point release's. The packages already installed
# needn't stay downloaded meanwhile: the whole build is in memory.
chroot $R /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive \
    sh -c 'apt-get clean && apt-get update -q && apt-get full-upgrade -y -q && apt-get autoremove --purge -y -q && apt-get clean' >/tmp/upgrade.log 2>&1 || {
    show_errors /tmp/upgrade.log
    fail "upgrade"
}
# One kernel on the medium: the newest. (apt keeps the one before, too.)
NEWEST=$(chroot $R dpkg-query -W -f='${Depends}' linux-image-amd64 | grep -o 'linux-image-[^ ,]*' | head -n1)
for old in $(chroot $R dpkg-query -W -f='${Package}\n' 'linux-image-[0-9]*' 2>/dev/null); do
    [ "$old" = "$NEWEST" ] || chroot $R /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive \
        apt-get purge -y -q "$old" >>/tmp/upgrade.log 2>&1 || fail "remove $old"
done

# The desktop: what the logon screen starts for whoever logs on.
cat >$R/etc/X11/xinit/xinitrc <<'EOF'
#!/bin/sh
# FerroOS Heavy's desktop: our window manager, taskbar and Start menu.
if [ -f "$HOME/.Xresources" ]; then
    xrdb -merge "$HOME/.Xresources" 2>/dev/null || true
fi
xsetroot -solid '#008080' -cursor_name left_ptr
# Thumbnails other programs make of pictures (GTK's file chooser, in the
# browser and elsewhere): in memory, never on the disk, and none kept from
# the last time. (FerroOS's own are only ever in memory.)
if [ -n "$XDG_RUNTIME_DIR" ] && [ -d "$XDG_RUNTIME_DIR" ]; then
    rm -rf "$HOME/.cache/thumbnails" "$XDG_RUNTIME_DIR/thumbnails"
    mkdir -p -m 700 "$HOME/.cache" "$XDG_RUNTIME_DIR/thumbnails"
    ln -s "$XDG_RUNTIME_DIR/thumbnails" "$HOME/.cache/thumbnails"
fi
# USB sticks and SD cards appear when plugged in.
if command -v ferro-automount >/dev/null 2>&1; then
    ferro-automount &
fi
# The Shared Drive: folders shared between your own paired PCs (it waits
# quietly until something is shared or paired).
if command -v ferro-shared >/dev/null 2>&1; then
    ferro-shared run >/dev/null 2>&1 &
fi
# Sound out of the speakers that are plugged in (or those chosen in Volume
# Control), not the first sound card found.
if [ -x /usr/local/bin/ferro-audio ]; then
    /usr/local/bin/ferro-audio apply 2>/dev/null || true
fi
# A graphics card without its firmware can't draw: the processor draws the
# whole desktop instead, slowly, and smooth drawing (picom) on top of that
# can stop the screen updating. Said at each log on until it's there, with
# Install (it asks for the password); smooth drawing waits for it.
gpu_missing=$(/usr/local/bin/ferro-gpu firmware 2>/dev/null)
if [ -n "$gpu_missing" ] && command -v notify-send >/dev/null 2>&1; then
    (sleep 6; [ "$(notify-send -a FerroOS -u critical -t 0 -A install='Install it' 'The graphics card is missing its firmware' "So the processor draws the screen, slowly, and Smooth drawing stays off. Install $gpu_missing, then restart the computer.")" = install ] &&
        /usr/local/bin/ferro-programs --run 'Installing graphics firmware' --root -- /usr/local/bin/ferro-heavy --gui install $gpu_missing) &
fi
# Smooth drawing (picom: VSync, no tearing), if ticked in Appearance &
# Display; off, its memory (about 60 MB) is saved.
if [ -z "$gpu_missing" ] && command -v picom >/dev/null 2>&1 && grep -qs '^compositor *= *true' "$HOME/.config/ferro/appearance.conf"; then
    # Through the gate (ferro-xgate): it lets a compositor see every window
    # only if it started it itself.
    /usr/local/bin/ferro-xgate run --detach /usr/bin/picom --config /etc/xdg/picom.conf 2>/dev/null || true
fi
# The startup files were changed behind FerroOS's back (ferro-bootcheck).
if [ -s /run/ferro/boot-changed ] && command -v notify-send >/dev/null 2>&1; then
    (sleep 5; notify-send -u critical -a "FerroOS" "Startup files were changed" \
        "Files in /boot changed since FerroOS last changed them: $(head -n 3 /run/ferro/boot-changed | tr '\n' ' '). If you didn't update or change the computer's startup yourself, someone may have tampered with it to catch your passphrase. Don't trust it until you've reinstalled /boot.") &
fi
# USB Kill is off: offered once, a little after the first log on.
if [ ! -e "$HOME/.config/ferro/usbkill-asked" ] && [ "$(/usr/local/sbin/ferro-usbkill status 2>/dev/null)" = off ] && command -v notify-send >/dev/null 2>&1; then
    mkdir -p "$HOME/.config/ferro" && : >"$HOME/.config/ferro/usbkill-asked"
    (sleep 8; [ "$(notify-send -a FerroOS -t 0 -A setup='Set up USB Kill' 'USB Kill is off' 'With it on, a device plugged in while the screen is locked switches the computer off before it can read what is open. Your own devices can be allowed.')" = setup ] && ferro-settings --usbkill) &
fi
exec /usr/local/bin/ferro-wm
EOF
chmod 755 $R/etc/X11/xinit/xinitrc

# Temporary files kept from filling the memory.
mkdir -p $R/usr/local/lib/ferro-heavy
install -m 644 /in/heavy/ferro-tmp-clean.service /in/heavy/ferro-tmp-clean.timer $R/usr/local/lib/ferro-heavy/ || fail "ferro-tmp-clean's units"
install -m 644 /in/heavy/ferro-tmp-clean.service /in/heavy/ferro-tmp-clean.timer $R/etc/systemd/system/ || fail "ferro-tmp-clean's units"
chroot $R systemctl enable ferro-tmp-clean.timer >/dev/null 2>&1 || fail "enable ferro-tmp-clean"

# The logon screen, on the first console instead of a text logon. (The
# other consoles, Ctrl+Alt+F2 and on, still have the text one.)
mkdir -p $R/usr/local/lib/ferro-heavy
install -m 755 /in/heavy/logon /in/heavy/logon-session /in/heavy/desktop-session /in/heavy/check-password /in/heavy/unlock-disk /in/heavy/ferro-reserve /in/heavy/ferro-compress $R/usr/local/lib/ferro-heavy/ || fail "logon scripts"
# The desktop's own share of memory and processor (ferro-update keeps them up to date).
install -m 644 /in/heavy/ferrodesktop.slice /in/heavy/ferro-logon-share.conf $R/usr/local/lib/ferro-heavy/ || fail "the desktop's share"
install -m 644 /in/heavy/ferrodesktop.slice $R/etc/systemd/system/ferrodesktop.slice || fail "ferrodesktop.slice"
install -D -m 644 /in/heavy/ferro-logon-share.conf $R/etc/systemd/system/ferro-logon.service.d/60-ferro-share.conf || fail "the logon's share"
# Opens remembered encrypted drives at startup (enabled by ferro-drive).
install -m 644 /in/heavy/ferro-drives.service $R/usr/local/lib/ferro-heavy/ || fail "ferro-drives.service"
install -m 644 /in/heavy/ferro-usbkill.service $R/usr/local/lib/ferro-heavy/ || fail "ferro-usbkill.service"
install -m 644 /in/heavy/ferro-usbkill.service $R/etc/systemd/system/ || fail "ferro-usbkill.service"
# The guards' own share of the computer, and the firewall leaving the VPN's
# and Tor's rules in place when it's reloaded or stopped.
install -m 644 /in/heavy/ferroguard.slice /in/heavy/ferro-vpn-watch.service /in/heavy/ferro-firewall-keep.conf $R/usr/local/lib/ferro-heavy/ || fail "the guards' files"
install -m 644 /in/heavy/ferroguard.slice $R/etc/systemd/system/ || fail "ferroguard.slice"
install -D -m 644 /in/heavy/ferro-firewall-keep.conf $R/etc/systemd/system/nftables.service.d/59-ferro-keep.conf || fail "ferro-firewall-keep.conf"
chroot $R systemctl enable ferro-usbkill.service >/dev/null 2>&1 || fail "enable ferro-usbkill"
# The disks' keys out of memory at the very end of every shutdown (see the
# script): kept with the others, and where systemd runs it.
install -m 755 /in/heavy/ferro-wipe-keys $R/usr/local/lib/ferro-heavy/ || fail "ferro-wipe-keys"
install -D -m 755 /in/heavy/ferro-wipe-keys $R/usr/lib/systemd/system-shutdown/ferro-wipe-keys || fail "ferro-wipe-keys hook"
# Startup files changed behind FerroOS's back: noticed at each start
# (ferro-bootcheck); what they should be is noted again whenever apt
# changes them (a new kernel, a new startup image).
install -m 644 /in/heavy/ferro-bootcheck.service $R/usr/local/lib/ferro-heavy/ || fail "ferro-bootcheck.service"
install -m 644 /in/heavy/ferro-bootcheck.service $R/etc/systemd/system/ || fail "ferro-bootcheck.service"
chroot $R systemctl enable ferro-bootcheck.service >/dev/null 2>&1 || fail "enable ferro-bootcheck"
echo 'DPkg::Post-Invoke { "if [ -x /usr/local/sbin/ferro-bootcheck ] && [ -s /var/lib/ferro/boot.sums ]; then /usr/local/sbin/ferro-bootcheck record; fi"; };' >$R/etc/apt/apt.conf.d/60-ferro-bootcheck
# The boot menu's password (ferro-boot-password, set by the installer): an
# update of GRUB must never make FerroOS ask for it to start. Checked
# before the startup files are noted again (60-ferro-bootcheck).
echo 'DPkg::Post-Invoke { "if [ -x /usr/local/sbin/ferro-boot-password ]; then /usr/local/sbin/ferro-boot-password check || true; fi"; };' >$R/etc/apt/apt.conf.d/59-ferro-boot-password
# The duress PIN at the disk passphrase prompt (see unlock-disk).
mkdir -p $R/etc/initramfs-tools/hooks
install -m 755 /in/heavy/initramfs-duress $R/etc/initramfs-tools/hooks/ferro-duress || fail "duress hook"
cat >$R/etc/systemd/system/ferro-logon.service <<'EOF'
[Unit]
Description=FerroOS Heavy's logon screen
After=systemd-user-sessions.service systemd-logind.service ferro-live.service getty@tty1.service
Conflicts=getty@tty1.service

[Service]
ExecStart=/usr/local/lib/ferro-heavy/logon
Restart=always
RestartSec=1

[Install]
WantedBy=multi-user.target
EOF
chroot $R systemctl enable ferro-logon.service >/dev/null 2>&1 || fail "enable ferro-logon"

# Tor, if it was left switched on: its firewall rules go in before the
# network comes up, so nothing gets out around it at startup either.
cat >$R/etc/systemd/system/ferro-tor.service <<'EOF'
[Unit]
Description=FerroOS Heavy's Tor switch
After=nftables.service
Before=network-pre.target
Wants=network-pre.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/local/sbin/ferro-tor restore

[Install]
WantedBy=multi-user.target
EOF
chroot $R systemctl enable ferro-tor.service >/dev/null 2>&1 || fail "enable ferro-tor"

# The VPN, if it was left switched on: its kill switch before the network
# comes up, then the tunnel (ferro-vpn restore).
cat >$R/etc/systemd/system/ferro-vpn.service <<'EOF'
[Unit]
Description=FerroOS Heavy's VPN switch and kill switch
After=nftables.service ferro-tor.service systemd-resolved.service
Before=network-pre.target
Wants=network-pre.target

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/local/sbin/ferro-vpn restore

[Install]
WantedBy=multi-user.target
EOF
chroot $R systemctl enable ferro-vpn.service >/dev/null 2>&1 || fail "enable ferro-vpn"
# Switching to the next VPN config when the one in use stops answering.
install -m 644 /in/heavy/ferro-vpn-watch.service $R/etc/systemd/system/ || fail "ferro-vpn-watch.service"
chroot $R systemctl enable ferro-vpn-watch.service >/dev/null 2>&1 || fail "enable ferro-vpn-watch"

# Running from the installation medium: an account that needs no password
# (there's nothing to protect yet). The logon screen lets it straight in.
mkdir -p $R/usr/local/lib/ferro-heavy
cat >$R/usr/local/lib/ferro-heavy/live-setup <<'EOF'
#!/bin/sh
# FerroOS Heavy started from its installation medium, not from a disk.
# Not the input group: every program could read the keys pressed.
useradd -m -s /bin/bash -G sudo,video,render,audio live 2>/dev/null
passwd -d live >/dev/null
echo 'live ALL=(ALL) NOPASSWD: ALL' >/etc/sudoers.d/live
chmod 440 /etc/sudoers.d/live
autologin() { # autologin <unit> <agetty arguments>
    mkdir -p "/run/systemd/system/$1.d"
    printf '[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin live %s\n' "$2" >"/run/systemd/system/$1.d/live.conf"
}
# Test images are driven over the serial line.
if grep -qw ferro.test /proc/cmdline; then
    autologin serial-getty@ttyS0.service '--keep-baud 115200,57600,38400,9600 %I vt220'
fi
systemctl daemon-reload
EOF
chmod 755 $R/usr/local/lib/ferro-heavy/live-setup
cat >$R/etc/systemd/system/ferro-live.service <<'EOF'
[Unit]
Description=FerroOS Heavy running from its installation medium
ConditionKernelCommandLine=boot=live
Before=ferro-logon.service serial-getty@ttyS0.service systemd-user-sessions.service

[Service]
Type=oneshot
ExecStart=/usr/local/lib/ferro-heavy/live-setup

[Install]
WantedBy=multi-user.target
EOF
chroot $R systemctl enable ferro-live.service >/dev/null 2>&1 || fail "enable ferro-live"
# Mask unneeded virtual consoles to keep idle RAM minimal (tty1 has the desktop, tty2 has text console).
chroot $R systemctl mask getty@tty3.service getty@tty4.service getty@tty5.service getty@tty6.service >/dev/null 2>&1 || true

# The folders every new account starts with.
mkdir -p $R/etc/skel/Desktop $R/etc/skel/Documents $R/etc/skel/Downloads $R/etc/skel/Pictures
mkdir -p $R/etc/skel/.config/gtk-3.0 $R/etc/gtk-3.0
cat >$R/etc/skel/.config/gtk-3.0/settings.ini <<'EOF'
[Settings]
gtk-decoration-layout = :
gtk-recent-files-enabled = false
gtk-recent-files-max-age = 0
EOF
# No list of recently opened files (the file pickers' "Recent"): what was
# opened isn't written down anywhere. GTK 4 (zenity) reads its own file.
mkdir -p -m 755 $R/etc/skel/.config/gtk-4.0 $R/etc/gtk-4.0
cat >$R/etc/skel/.config/gtk-4.0/settings.ini <<'EOF'
[Settings]
gtk-recent-files-enabled = false
gtk-recent-files-max-age = 0
EOF
cp $R/etc/skel/.config/gtk-4.0/settings.ini $R/etc/gtk-4.0/settings.ini
chmod 644 $R/etc/gtk-4.0/settings.ini $R/etc/skel/.config/gtk-4.0/settings.ini
cp $R/etc/skel/.config/gtk-3.0/settings.ini $R/etc/gtk-3.0/settings.ini
# Every program reads it: never root-only, whatever the umask.
chmod 644 $R/etc/gtk-3.0/settings.ini $R/etc/skel/.config/gtk-3.0/settings.ini

mkdir -p $R/usr/local/share/applications
# The Start menu: our programs, under the names Windows gave them.
cat >$R/usr/local/share/applications/ferro-computer.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=My Computer
Exec=ferro-files "My Computer"
EOF
# Folders other programs open (not in the Start menu: My Computer is).
cat >$R/usr/local/share/applications/ferro-files.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=File Explorer
Exec=ferro-files %u
MimeType=inode/directory;
NoDisplay=true
EOF
# "Show in folder" in other programs: the session bus starts File Explorer
# to answer. (Kept in share/ferro too, which updates bring.)
cat >$R/usr/local/share/ferro/filemanager1.service <<'EOF'
[D-BUS Service]
Name=org.freedesktop.FileManager1
Exec=/usr/local/bin/ferro-files --bus
EOF
install -D -m 644 $R/usr/local/share/ferro/filemanager1.service $R/usr/local/share/dbus-1/services/org.freedesktop.FileManager1.service
cat >$R/usr/local/share/applications/ferro-snip.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Snipping Tool
Comment=Drag a box over the screen and save it (Print Screen)
Exec=ferro-snip
EOF
cat >$R/usr/local/share/applications/ferro-documents.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=My Documents
Exec=ferro-files
EOF
cat >$R/usr/local/share/applications/ferro-cmd.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Command Prompt
Exec=ferro-terminal
EOF
cat >$R/usr/local/share/applications/ferro-cmd-fish.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Command Prompt (fish)
Exec=ferro-terminal --fish
EOF
cat >$R/usr/local/share/applications/ferro-taskmgr.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Task Manager
Exec=ferro-taskmgr
EOF
cat >$R/usr/local/share/applications/ferro-appearance.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Appearance
Exec=ferro-appearance
EOF
cat >$R/usr/local/share/applications/ferro-add.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Add Programs
Exec=ferro-programs
EOF
# mpv's own entry would open it without the Video Player's sandbox and
# settings: the Video Player is the one in the Start menu.
cat >$R/usr/local/share/applications/mpv.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=mpv Media Player
Exec=ferro-video %U
NoDisplay=true
EOF
# Encrypt a Drive, in System Tools.
cat >$R/usr/local/share/applications/ferro-drives.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Encrypt a Drive
Comment=Erase a drive and encrypt it (LUKS2)
Exec=ferro-drives
Categories=System;
EOF
# picom draws the windows smoothly (Appearance's Smooth drawing): not a
# program to open from the Start menu.
cat >$R/usr/local/share/applications/picom.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=picom
Exec=picom
NoDisplay=true
EOF
cat >$R/usr/local/share/applications/ferro-install.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Install FerroOS Heavy
Exec=ferro-setup
EOF

cat >$R/etc/os-release <<'EOF'
PRETTY_NAME="FerroOS Heavy"
NAME="FerroOS Heavy"
ID=ferroos-heavy
ID_LIKE=debian
HOME_URL="https://github.com/anti-ghostsec/FerroOS"
EOF
echo "FerroOS Heavy \n \l" >$R/etc/issue

echo "== packing"
rm -f $R/usr/sbin/policy-rc.d $R/etc/resolv.conf
chroot $R apt-get clean
rm -f $R/etc/apt/apt.conf.d/99-ferro-build-retries
rm -rf $R/var/lib/apt/lists/* $R/var/log/*.log $R/var/cache/debconf/*-old \
    $R/usr/share/doc/* $R/usr/share/man/* $R/usr/share/info/* $R/usr/share/lintian/*
find $R/usr/share/locale -mindepth 1 -maxdepth 1 ! -name 'en*' -exec rm -rf {} + 2>/dev/null
# Every installation makes its own.
: >$R/etc/machine-id
ln -sf /run/systemd/resolve/stub-resolv.conf $R/etc/resolv.conf
umount $R/dev/pts $R/dev $R/sys $R/proc || fail "unmount"

KERNEL=$(ls $R/boot/vmlinuz-* | sort | tail -n1)
INITRD=$(ls $R/boot/initrd.img-* | sort | tail -n1)
[ -f "$KERNEL" ] && [ -f "$INITRD" ] || fail "no kernel in the image"
cp "$KERNEL" /iso/live/vmlinuz && cp "$INITRD" /iso/live/initrd.img || fail "copy kernel"
mksquashfs $R /iso/live/filesystem.squashfs -comp zstd -Xcompression-level 15 -b 256K \
    -noappend -no-progress >/tmp/mksquashfs.log 2>&1 || { tail -20 /tmp/mksquashfs.log; fail "mksquashfs"; }

echo "== making the ISO"
echo "FerroOS Heavy $(cat $R/etc/debian_version)" >/iso/.disk/info
cat >/iso/boot/grub/grub.cfg <<'EOF'
set timeout=5
set default=0
menuentry "FerroOS Heavy (try it, or install from its Start menu)" {
    linux /live/vmlinuz boot=live quiet lockdown=confidentiality intel_iommu=on amd_iommu=force_isolation iommu=force iommu.passthrough=0 iommu.strict=1 efi=disable_early_pci_dma slab_nomerge randomize_kstack_offset=on vsyscall=none init_on_alloc=1 init_on_free=1 page_alloc.shuffle=1 transparent_hugepage=never dhash_entries=32768 ihash_entries=16384 thash_entries=4096 uhash_entries=512 udev.children_max=2 amdgpu.sg_display=0 i915.enable_psr=0 i915.enable_fbc=0 i915.enable_dc=0 @BOOT_OPTIONS@
    initrd /live/initrd.img
}
EOF
# What UEFI firmware starts: Debian's shim (signed by Microsoft) and its
# signed boot loader for installation media, which reads the menu above.
SHIM=$R/usr/lib/shim/shimx64.efi.signed
GRUB=$R/usr/lib/grub/x86_64-efi-signed/gcdx64.efi.signed
MM=$R/usr/lib/shim/mmx64.efi.signed
[ -f "$SHIM" ] && [ -f "$GRUB" ] && [ -f "$MM" ] || fail "signed boot files not found"
dd if=/dev/zero of=/build/efi.img bs=1M count=8 2>/dev/null || fail "efi image"
mformat -i /build/efi.img -v FERROHEAVY :: || fail "format efi image"
mmd -i /build/efi.img ::/EFI ::/EFI/BOOT || fail "efi folders"
mcopy -i /build/efi.img "$SHIM" ::/EFI/BOOT/BOOTX64.EFI &&
    mcopy -i /build/efi.img "$GRUB" ::/EFI/BOOT/grubx64.efi &&
    mcopy -i /build/efi.img "$MM" ::/EFI/BOOT/mmx64.efi || fail "fill efi image"
cp /build/efi.img /iso/boot/efi.img
# FerroOS's own programs, scripts and settings files from this image, for
# ferro-update to bring an installed system up to date: exactly what's in
# /usr/local here, from the folders ferro-update accepts.
tar -czf /out/ferroos-heavy-update.tar.gz --owner=0 --group=0 -C $R \
    usr/local/bin usr/local/sbin usr/local/share/ferro usr/local/share/applications usr/local/lib/ferro-heavy ||
    fail "update bundle"
# The system is on the ISO now; its unpacked copy isn't needed any more.
rm -rf $R
grub-mkrescue -d /usr/lib/grub/i386-pc -o /out/ferroos-heavy.iso /iso -- -volid FERROHEAVY \
    -append_partition 2 0xef /build/efi.img \
    -boot_image any next -boot_image any efi_path=/boot/efi.img \
    >/tmp/mkrescue.log 2>&1 || { tail -20 /tmp/mkrescue.log; fail "grub-mkrescue"; }

tar -cf /dev/vda -C /out . || fail "write result"
sync
echo "FERRO-BUILD-OK $(wc -c < /out/ferroos-heavy.iso) byte ferroos-heavy.iso"
