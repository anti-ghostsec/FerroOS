//! ferro-echo: FerroOS's echo cancelling, for the person logged on.
//!
//!   ferro-echo watch    waits for a program to record from the microphone
//!                       without echo, and cleans it while one does
//!
//! With echo cancelling on (Volume Control; ferro-audio echo on), what's
//! played also goes to a loopback sound card (snd-aloop, "FerroEcho"), and
//! recording from "default" records the loopback's clean side. While a
//! program records there, this reads the microphone and what's played,
//! takes the one out of the other (ferro_echo::Canceller) and plays the
//! result to the clean side. Only while something records: otherwise the
//! microphone isn't opened. Nothing is written anywhere but there.
//!
//! The sound is read and played through arecord and aplay (alsa-utils), so
//! this program needs no sound library of its own.

use ferro_echo::{Canceller, Decimator, BLOCK, RATE};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The loopback card's clean side, as the kernel reports it.
const STATUS: &str = "/proc/asound/FerroEcho/pcm1c/sub1/status";
/// What's played, as the tee (ferro-audio) leaves it: exactly these, or
/// the tee couldn't open its side.
const REF: [&str; 10] =
    ["-D", "hw:CARD=FerroEcho,DEV=1,SUBDEV=0", "-f", "S16_LE", "-r", "48000", "-c", "2", "--period-size=1024", "--buffer-size=8192"];
/// The clean side, as the recording programs' side (ferro-audio's
/// ferro_echo_clean) has it.
const OUT: [&str; 10] =
    ["-D", "hw:CARD=FerroEcho,DEV=0,SUBDEV=1", "-f", "S16_LE", "-r", "16000", "-c", "1", "--period-size=256", "--buffer-size=2048"];
/// The microphone itself, with its volume (ferro-audio's ferro_echo_mic),
/// at the rate it records: brought down to 16 kHz here, exactly as what's
/// played is (ALSA's own quick converter would fold high sounds into the
/// low ones the microphone's way only, and they'd no longer match).
const MIC: [&str; 8] = ["-D", "ferro_echo_mic", "-f", "S16_LE", "-r", "48000", "-c", "2"];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["watch"] => watch(),
        _ => {
            eprintln!("usage: ferro-echo watch");
            std::process::exit(2);
        }
    }
}

/// Whether a program is recording from the clean side.
fn recording() -> bool {
    std::fs::read_to_string(STATUS).is_ok_and(|s| !s.trim().starts_with("closed"))
}

fn watch() {
    // Never more than one each.
    let lock = format!("{}/ferro-echo.lock", std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into()));
    if let Ok(f) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock) {
        use std::os::fd::AsRawFd as _;
        // SAFETY: flock on an open file.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return;
        }
        std::mem::forget(f);
    }
    loop {
        if recording() {
            let started = Instant::now();
            session();
            // Ended at once (the microphone or the clean side can't be
            // opened): not over and over.
            if started.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        let gone = !std::path::Path::new(STATUS).exists();
        std::thread::sleep(Duration::from_millis(if gone { 5000 } else { 250 }));
    }
}

fn spawn(cmd: &str, args: &[&str], out: bool) -> Option<Child> {
    let mut c = Command::new(cmd);
    c.arg("-q").arg("-t").arg("raw").args(args).stderr(Stdio::null());
    if out {
        c.stdin(Stdio::piped()).stdout(Stdio::null());
    } else {
        c.stdin(Stdio::null()).stdout(Stdio::piped());
    }
    c.spawn().ok()
}

fn samples(bytes: &[u8], out: &mut Vec<f32>) {
    out.extend(bytes.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0));
}

/// Where in the filter the echo is kept (40 ms in): room before it for
/// the delay finder being a little out, and after it for the room's echo.
const AT: i64 = (RATE / 25) as i64;
/// How far either way the delay finder looks: the microphone up to 300 ms
/// behind what's played, or up to 200 ms ahead of it (what's played can
/// reach here later than its echo does).
const BEFORE: usize = RATE * 3 / 10;
const AFTER: usize = RATE / 5;

/// The microphone kept for the delay finder: 1.5 s.
const HEARD: usize = RATE * 3 / 2;

/// What's played, 16 kHz mono, with the number of its first sample.
#[derive(Default)]
struct Played {
    data: VecDeque<f32>,
    base: i64,
}

impl Played {
    fn end(&self) -> i64 {
        self.base + self.data.len() as i64
    }
    /// Samples from `from` on, silence where there are none.
    fn copy(&self, from: i64, out: &mut [f32]) {
        for (k, v) in out.iter_mut().enumerate() {
            let i = from + k as i64 - self.base;
            *v = if i >= 0 { self.data.get(i as usize).copied().unwrap_or(0.0) } else { 0.0 };
        }
    }
}

type Queue = Arc<(Mutex<Played>, Condvar)>;

fn read_reference(mut from: ChildStdout, queue: Queue, stop: Arc<AtomicBool>) {
    let mut dec = Decimator::new();
    let mut buf = vec![0u8; 4096];
    let mut stereo = Vec::new();
    let mut mono = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let n = match from.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n & !3,
        };
        stereo.clear();
        samples(&buf[..n], &mut stereo);
        mono.clear();
        dec.push(&stereo, &mut mono);
        let mut q = queue.0.lock().expect("queue");
        q.data.extend(&mono);
        // Three seconds at most.
        while q.data.len() > 3 * RATE {
            q.data.pop_front();
            q.base += 1;
        }
        queue.1.notify_all();
    }
}

fn session() {
    let Some(mut out) = spawn("aplay", &OUT, true) else { return };
    let mut children = vec![];
    let stop = Arc::new(AtomicBool::new(false));
    let queue: Queue = Arc::new((Mutex::new(Played::default()), Condvar::new()));
    if let Some(mut r) = spawn("arecord", &REF, false) {
        if let Some(stdout) = r.stdout.take() {
            let (q, s) = (queue.clone(), stop.clone());
            std::thread::spawn(move || read_reference(stdout, q, s));
        }
        children.push(r);
    }
    let mut mic = spawn("arecord", &MIC, false);
    let mut mic_out = mic.as_mut().and_then(|m| m.stdout.take());
    let mut to = out.stdin.take().expect("aplay's input");

    let mut c = Canceller::new();
    let mut mic_dec = Decimator::new();
    let mut mic_q: VecDeque<f32> = VecDeque::new();
    let mut bytes = vec![0u8; BLOCK * 3 * 4];
    let mut stereo = Vec::new();
    let mut mono = Vec::new();
    let (mut m, mut r, mut o) = (Vec::with_capacity(BLOCK), vec![0f32; BLOCK], vec![0f32; BLOCK]);
    let mut pcm = vec![0u8; BLOCK * 2];
    // The microphone's samples are numbered from 0 (n: the next), as
    // what's played is, and the last second of it kept, for the delay
    // finder (a second and a half). The microphone's sample n is matched with what's played's
    // n - shift; None until the delay's first found (the microphone goes
    // through as it is till then).
    let mut n: i64 = 0;
    let mut heard: VecDeque<f32> = VecDeque::new();
    let mut shift: Option<i64> = None;
    let mut since_look = 0usize;
    // FERRO_ECHO_DEBUG: a line a second to stderr, for FerroOS's tests.
    let debug = std::env::var_os("FERRO_ECHO_DEBUG").is_some();
    let (mut dm, mut dr, mut dout, mut dn, mut dwaits) = (0f32, 0f32, 0f32, 0usize, 0u32);
    let mut found: Option<i64> = None;
    let mut last_check = Instant::now();
    let mut next = Instant::now();
    loop {
        if last_check.elapsed() > Duration::from_millis(250) {
            last_check = Instant::now();
            if !recording() {
                break;
            }
        }
        // The microphone; silence, at the same pace, if it can't be read
        // (switched off): the program recording gets silence, not a stall.
        m.clear();
        while mic_out.is_some() && mic_q.len() < BLOCK {
            if mic_out.as_mut().is_some_and(|p| p.read_exact(&mut bytes).is_ok()) {
                stereo.clear();
                samples(&bytes, &mut stereo);
                mono.clear();
                mic_dec.push(&stereo, &mut mono);
                mic_q.extend(&mono);
            } else {
                mic_out = None;
            }
        }
        if mic_q.len() >= BLOCK {
            m.extend(mic_q.drain(..BLOCK));
        } else {
            m.resize(BLOCK, 0.0);
            next += Duration::from_micros((BLOCK * 1_000_000 / RATE) as u64);
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now;
            }
        }
        heard.extend(&m);
        while heard.len() > HEARD {
            heard.pop_front();
        }
        {
            let (lock, ready) = &*queue;
            let mut q = lock.lock().expect("queue");
            // How far behind the microphone hears what's played, looked
            // for again every half second: the two reach here unevenly and
            // their clocks drift, and it's kept where the filter has it.
            since_look += BLOCK;
            // (A second of the microphone from half a second ago: what's
            // played may reach here up to that much later.)
            if since_look >= RATE / 2 && heard.len() == HEARD {
                let a = n + BLOCK as i64 - HEARD as i64;
                let from = a - BEFORE as i64;
                if q.base <= from && q.end() >= a + (RATE + AFTER) as i64 {
                    since_look = 0;
                    let mut played = vec![0f32; RATE + BEFORE + AFTER];
                    q.copy(from, &mut played);
                    let mic: Vec<f32> = heard.iter().take(RATE).copied().collect();
                    found = ferro_echo::find_delay(&mic, &played, BEFORE, AFTER);
                    if let Some(d) = found {
                        shift = Some(d - AT);
                    }
                }
            }
            if let Some(sh) = shift {
                // Waited for (it comes in bursts), silence only if it
                // stops coming.
                let want = n - sh + BLOCK as i64;
                if q.end() < want {
                    dwaits += 1;
                }
                let until = Instant::now() + Duration::from_millis(250);
                while q.end() < want && Instant::now() < until {
                    q = ready.wait_timeout(q, Duration::from_millis(10)).expect("queue").0;
                }
                q.copy(n - sh, &mut r);
            } else {
                r.fill(0.0);
            }
        }
        n += BLOCK as i64;
        c.process(&m, &r, &mut o);
        if debug {
            dm += m.iter().map(|v| v * v).sum::<f32>();
            dr += r.iter().map(|v| v * v).sum::<f32>();
            dout += o.iter().map(|v| v * v).sum::<f32>();
            dn += BLOCK;
            if dn >= RATE {
                let db = |e: f32| 10.0 * (e / dn as f32 + 1e-12).log10();
                let (at, leak) = c.learned();
                eprintln!(
                    "ferro-echo: mic {:.1} played {:.1} out {:.1} dB; delay found {found:?}, shift {shift:?}, echo at {} ms, missed {leak:.3}; waited {dwaits}",
                    db(dm),
                    db(dr),
                    db(dout),
                    at * 1000 / RATE,
                );
                (dm, dr, dout, dn, dwaits) = (0.0, 0.0, 0.0, 0, 0);
            }
        }
        for (b, v) in pcm.chunks_exact_mut(2).zip(&o) {
            b.copy_from_slice(&((v * 32767.0).round() as i16).to_le_bytes());
        }
        if to.write_all(&pcm).is_err() {
            break;
        }
    }
    stop.store(true, Ordering::Relaxed);
    drop(to);
    for mut ch in children.into_iter().chain(mic).chain(Some(out)) {
        let _ = ch.kill();
        let _ = ch.wait();
    }
}
