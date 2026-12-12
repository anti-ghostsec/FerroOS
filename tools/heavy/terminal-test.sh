#!/bin/sh
# The terminal test VM's job, run by `cargo xtask terminal-test` inside the
# minimal Debian that tools/vm/init.sh installs: the Command Prompt
# (heavy/ferro-terminal) opens in Alacritty with FerroOS's settings, runs
# what it's given once (never twice, even when Alacritty can't start and
# LXTerminal takes over), and fish keeps no history on disk.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    alacritty fish lxterminal xvfb xauth xdotool xclip procps libgl1-mesa-dri fonts-dejavu-core util-linux >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install"
}

install -m 755 /in/heavy/ferro-terminal /usr/local/bin/ferro-terminal || fail "install ferro-terminal"
mkdir -p /usr/local/share/ferro
install -m 644 /in/heavy/alacritty.toml /usr/local/share/ferro/alacritty.toml || fail "install alacritty.toml"
# fish's settings, exactly as harden.sh writes them.
sed -n "/^mkdir -p \/etc\/fish\/conf.d$/,/^chmod 644 \/etc\/fish\/conf.d\/60-ferro.fish$/p" /in/heavy/harden.sh >/tmp/fish-part.sh
grep -q 60-ferro.fish /tmp/fish-part.sh || fail "no fish settings in harden.sh"
sh /tmp/fish-part.sh || fail "fish settings"

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}

Xvfb :9 -screen 0 1024x768x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &
export DISPLAY=:9
sleep 2
export HOME=/tmp/home XDG_RUNTIME_DIR=/run/user/0 PATH=/usr/local/bin:$PATH
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
cd "$HOME" || fail "cd"

if [ -n "${TERMINAL_TEST_DEBUG:-}" ]; then
    echo "== debug: alacritty directly"
    timeout 20 alacritty -vv -e sh -c 'echo ok >/tmp/d1' 2>&1 | tail -15
    echo "d1: $(cat /tmp/d1 2>&1)"
    echo "== debug: ferro-terminal traced"
    sed 's| 2>/dev/null$||' /usr/local/bin/ferro-terminal >/tmp/ft-debug
    timeout 20 sh -x /tmp/ft-debug -e sh -c 'echo ok >/tmp/d2' 2>&1 | tail -25
    echo "d2: $(cat /tmp/d2 2>&1)"
fi
# FerroOS's settings load with no complaint from Alacritty.
alacritty --config-file /usr/local/share/ferro/alacritty.toml -vv -e sh -c 'sleep 1' >/tmp/alacritty-config.log 2>&1
check "Alacritty takes the settings" "$(grep -ciE 'error|unused|unknown|deprecated|invalid' /tmp/alacritty-config.log)" 0
check "Alacritty started with them" "$(grep -c 'Initialisation complete' /tmp/alacritty-config.log)" 1

# A program runs in Alacritty, once, with every argument as it was given
# (dashes and spaces too), told the terminal is xterm-256color.
rm -f /tmp/t
ferro-terminal -e sh -c 'echo run >>/tmp/t; ps -o comm= -p $PPID >/tmp/t-parent; echo "$TERM" >/tmp/t-term; printf "%s|" "$@" >/tmp/t-args; exit 3' sh -l "a b" --hold -e
check "it ran in Alacritty" "$(cat /tmp/t-parent 2>/dev/null)" alacritty
check "it ran once" "$(grep -c run /tmp/t 2>/dev/null)" 1
check "the arguments as given" "$(cat /tmp/t-args 2>/dev/null)" "-l|a b|--hold|-e|"
check "TERM" "$(cat /tmp/t-term 2>/dev/null)" xterm-256color

# Alacritty's log is in the session's own folder in RAM, never /tmp, and
# what runs inside gets the temporary folder it had.
TMPDIR=/tmp/mine ferro-terminal -e sh -c 'echo "${TMPDIR-unset}" >/tmp/t-tmpdir; ls /tmp | grep -c Alacritty >/tmp/t-tmplog; ls "$XDG_RUNTIME_DIR" | grep -c "^Alacritty-.*\.log$" >/tmp/t-runlog'
check "TMPDIR as it was" "$(cat /tmp/t-tmpdir)" /tmp/mine
ferro-terminal -e sh -c 'echo "${TMPDIR-unset}" >/tmp/t-tmpdir'
check "no TMPDIR when there was none" "$(cat /tmp/t-tmpdir)" unset
check "no Alacritty log in /tmp" "$(cat /tmp/t-tmplog)" 0
# Settings of your own that Alacritty can't read: it logs that, and the
# log goes to the session's folder, not /tmp.
mkdir -p "$HOME/.config/alacritty"
echo 'this is = = not toml' >"$HOME/.config/alacritty/alacritty.toml"
ferro-terminal -e sh -c 'ls /tmp | grep -c Alacritty >/tmp/t-tmplog; ls "$XDG_RUNTIME_DIR" | grep -c "^Alacritty-.*\.log$" >/tmp/t-runlog'
check "a broken own config: no log in /tmp" "$(cat /tmp/t-tmplog)" 0
check "a broken own config: its log in the session's folder" "$(cat /tmp/t-runlog)" 1
rm -rf "$HOME/.config/alacritty"
check "no mark file left" "$(find "$XDG_RUNTIME_DIR" -name 'ferro-terminal.*' | wc -l)" 0

# The key settings ferro-terminal makes before anything runs.
ferro-terminal -e sh -c 'stty -a >/tmp/t-stty'
check "Ctrl+Z interrupts" "$(grep -o 'intr = ^Z' /tmp/t-stty)" "intr = ^Z"

# Alacritty can't start (no OpenGL, say): LXTerminal opens instead, and
# what was asked runs once, not twice.
mkdir -p /tmp/broken
printf '#!/bin/sh\necho "no OpenGL" >&2\nexit 1\n' >/tmp/broken/alacritty
chmod 755 /tmp/broken/alacritty
rm -f /tmp/t
PATH=/tmp/broken:$PATH ferro-terminal -e sh -c 'echo run >>/tmp/t; sleep 6' &
for _ in $(seq 1 30); do [ -s /tmp/t ] && break; sleep 0.5; done
sleep 2
check "LXTerminal took over" "$(pgrep -cx lxterminal)" 1
check "it ran once there too" "$(grep -c run /tmp/t 2>/dev/null)" 1
pkill -x lxterminal 2>/dev/null
sleep 1
check "no mark file left after the fallback" "$(find "$XDG_RUNTIME_DIR" -name 'ferro-terminal.*' | wc -l)" 0

# The Command Prompt itself: bash, a login shell, in Alacritty, in the
# folder asked for.
mkdir -p /tmp/here
ferro-terminal /tmp/here &
sleep 3
pid=$(pgrep -x alacritty | head -n1)
shell=$(pgrep -P "${pid:-0}" | head -n1)
check "Command Prompt runs bash" "$(ps -o comm= -p "${shell:-0}" 2>/dev/null)" bash
check "in the folder asked for" "$(readlink "/proc/${shell:-0}/cwd")" /tmp/here
pkill -x alacritty 2>/dev/null
sleep 1

ferro-terminal --fish &
sleep 3
check "Command Prompt (fish) runs fish" "$(pgrep -cx fish)" 1
pkill -x alacritty 2>/dev/null
sleep 1

# A right-click pastes (Alacritty has no menu), as in Windows' Command Prompt.
printf 'pasted-by-right-click' | xclip -selection clipboard -i
ferro-terminal -e sh -c 'stty -icanon min 1; head -c 21 >/tmp/pasted' &
sleep 3
win=$(xdotool search --class Alacritty | head -n1)
echo "(clipboard: '$(xclip -selection clipboard -o 2>&1)', window: '${win}')"
xdotool mousemove --window "${win:-0}" 100 100 click 3
sleep 2
check "a right-click pastes" "$(cat /tmp/pasted 2>/dev/null)" pasted-by-right-click
pkill -x alacritty 2>/dev/null
pkill -x xclip 2>/dev/null
sleep 1

# fish keeps no history on disk.
printf 'echo secret-typed-thing\nexit\n' | script -qec 'fish -l -i' /dev/null >/tmp/fish.log 2>&1
check "fish ran the command" "$([ "$(grep -c secret-typed-thing /tmp/fish.log)" -ge 1 ] && echo yes)" yes
check "no fish history file" "$(grep -rl secret-typed-thing "$HOME" 2>/dev/null | wc -l)" 0

echo "FERRO-BUILD-OK terminal test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || {
    echo "== alacritty config log"
    cat /tmp/alacritty-config.log
    echo "== fish log"
    cat /tmp/fish.log
    echo "== files in HOME"
    find "$HOME" -type f
}
