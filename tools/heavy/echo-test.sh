#!/bin/sh
# The echo cancelling test VM's job, run by `cargo xtask echo-test` inside
# the minimal Debian that tools/vm/init.sh installs. Two loopback sound
# cards (snd-aloop): echo cancelling's own (FerroEcho, as harden.sh sets it
# up), and "Room", whose output plays straight into its input: speakers a
# microphone hears perfectly. ferro-audio sets the sound up as at a log on,
# with echo cancelling chosen, and ferro-echo cleans what's recorded.

fail() { echo "FERRO-BUILD-FAILED: $*"; exit 1; }

kver=$(uname -r)
apt-get update -q >/tmp/apt.log 2>&1 && apt-get install -y -q --no-install-recommends \
    kmod alsa-utils procps "linux-image-$kver" >>/tmp/apt.log 2>&1 || {
    tail -20 /tmp/apt.log
    fail "apt-get install (is linux-image-$kver still in the archive?)"
}
# FerroEcho exactly as harden.sh has it, and the room after it.
opts=$(sed -n "s/^echo 'options snd-aloop \(.*\)' >\/etc\/modprobe.d\/ferro-echo.conf$/\1/p" /in/heavy/harden.sh)
[ "$opts" = "index=-2 id=FerroEcho pcm_substreams=2" ] || fail "harden.sh's snd-aloop options: '$opts'"
modprobe snd-aloop enable=1,1 index=-2,-2 id=FerroEcho,Room pcm_substreams=2,1 || fail "modprobe snd-aloop"
[ -e /proc/asound/FerroEcho ] && [ -e /proc/asound/Room ] || fail "no loopback cards"
install -m 755 /in/ferro-echo /usr/local/bin/ferro-echo || fail "install ferro-echo"
install -m 755 /in/heavy/ferro-audio /usr/local/bin/ferro-audio || fail "install ferro-audio"

FAILS=0
check() {
    if [ "$2" = "$3" ]; then
        echo "PASS $1"
    else
        echo "FAIL $1: got '$2', wanted '$3'"
        FAILS=$((FAILS + 1))
    fi
}
# at_least NAME GOT WANT: GOT >= WANT (decibels, one decimal).
at_least() {
    if awk -v g="$2" -v w="$3" 'BEGIN { exit !(g >= w) }'; then
        echo "PASS $1 ($2 dB)"
    else
        echo "FAIL $1: $2 dB, wanted at least $3"
        FAILS=$((FAILS + 1))
    fi
}
# level FILE FROM TO: loudness (dBFS) of 16 kHz mono between FROM and TO s.
level() {
    od -An -v -td2 -w2 "$1" | awk -v a=$(($2 * 16000)) -v b=$(($3 * 16000)) \
        'NR > a && NR <= b { s += $1 * $1; n++ } END { if (n == 0 || s == 0) print -200; else printf "%.1f", 10 * log(s / n / 1073741824) / log(10) }'
}

export HOME=/root XDG_RUNTIME_DIR=/run/user/0
mkdir -p "$XDG_RUNTIME_DIR" "$HOME/.config/ferro"
room=$(sed -n 's/^ *\([0-9]*\) \[Room *\].*/\1/p' /proc/asound/cards)
plat=$(basename "$(readlink -f "/sys/class/sound/card$room/device")")
# Out of the room's device 1, which its device 0 records.
printf 'output = pci-%s:1\necho_cancel = 1\n' "$plat" >"$HOME/.config/ferro/sound.conf"
/usr/local/bin/ferro-audio apply || fail "ferro-audio apply"
sleep 2

check "echo cancelling's card is no output" "$(/usr/local/bin/ferro-audio list | grep -c FerroEcho)$(/usr/local/bin/ferro-audio list | wc -l)" "02"
check "echo cancelling on, and there" "$(/usr/local/bin/ferro-audio echo)" "$(printf '1\t1')"
check "what's played goes both ways, what's recorded is the clean side" \
    "$(grep -c '^pcm.ferro_tee \|^pcm.ferro_echo_clean \|^pcm.ferro_record { type plug slave.pcm "ferro_echo_clean" }' "$HOME/.asoundrc")" 3
check "ferro-echo waits" "$(pgrep -cx ferro-echo)" 1
check "the microphone isn't open while nothing records" "$(pgrep -cx arecord)" 0
amixer -q -c Room sset Master -- -12dB || fail "the room's volume"
# ferro-echo again, saying what it does.
pkill -x ferro-echo
sleep 0.5
FERRO_ECHO_DEBUG=1 setsid /usr/local/bin/ferro-echo watch </dev/null >/dev/null 2>/tmp/echo.log &
sleep 0.5

# Recording first: ferro-echo opens its side of the loopback before
# anything plays, and playing must still open after that.
arecord -q -D default -t raw -f S16_LE -r 16000 -c 1 -d 15 /tmp/clean.raw 2>/tmp/clean.err &
rec=$!
sleep 2
check "a recording: ferro-echo opens the microphone" "$([ "$(pgrep -cx arecord)" -ge 3 ] && echo open)" open
arecord -q -D ferro_echo_mic -t raw -f S16_LE -r 16000 -c 1 -d 12 /tmp/mic.raw 2>/tmp/mic.err &
mic=$!
# 12 s of noise played, and 4 s of "someone talking" (other noise, straight
# to the room, not through what's played) from 8 s on.
# Noise at 16 kHz, so all of it is in what a 16 kHz recording holds (and
# the two recordings compared hold the same).
(head -c $((16000 * 2 * 12)) /dev/urandom | aplay -q -D default -t raw -f S16_LE -r 16000 -c 1 2>/tmp/play.err; echo $? >/tmp/play.rc) &
sleep 8
head -c $((16000 * 2 * 4)) /dev/urandom | aplay -q -D plug:ferro_volume -t raw -f S16_LE -r 16000 -c 1 2>/tmp/voice.err
wait $mic
wait $rec
sleep 1
check "playing worked, all of it" "$(cat /tmp/play.rc 2>/dev/null)$(cat /tmp/play.err)" 0

# The clean recording started 2 s before the rest.
m_echo=$(level /tmp/mic.raw 4 7)
c_echo=$(level /tmp/clean.raw 6 9)
m_talk=$(level /tmp/mic.raw 9 11)
c_talk=$(level /tmp/clean.raw 11 13)
echo "levels: microphone $m_echo dB, clean $c_echo dB; talking over it: microphone $m_talk dB, clean $c_talk dB"
at_least "only the speakers: the echo taken out" "$(awk -v a="$m_echo" -v b="$c_echo" 'BEGIN { printf "%.1f", a - b }')" 20
# Talking: the microphone hears both; the voice alone is what's more than
# the echo. The clean side keeps the voice, within 3 dB.
voice=$(awk -v t="$m_talk" -v e="$m_echo" 'BEGIN { printf "%.1f", 10 * log(10 ^ (t / 10) - 10 ^ (e / 10)) / log(10) }')
echo "the voice alone: $voice dB"
at_least "someone talking over it: kept" "$(awk -v a="$c_talk" -v b="$voice" 'BEGIN { printf "%.1f", a - b }')" -3

sleep 2
check "the recording over: the microphone closed again" "$(pgrep -cx arecord)" 0
check "and ferro-echo still waiting" "$(pgrep -cx ferro-echo)" 1

# Off: as before, nothing goes to the loopback.
/usr/local/bin/ferro-audio echo off
check "off: nothing to the loopback" "$(grep -c FerroEcho "$HOME/.asoundrc")" 0
head -c $((48000 * 4)) /dev/zero | aplay -q -D default -t raw -f S16_LE -r 48000 -c 2 2>/dev/null
check "and playing works" "$?" 0

echo "== ferro-echo"
cat /tmp/echo.log
echo "FERRO-BUILD-OK echo test: $FAILS checks failed"
[ "$FAILS" -eq 0 ] || {
    echo "== .asoundrc"
    cat "$HOME/.asoundrc"
    echo "== errors"
    cat /tmp/clean.err /tmp/mic.err /tmp/play.err /tmp/voice.err 2>/dev/null
}
