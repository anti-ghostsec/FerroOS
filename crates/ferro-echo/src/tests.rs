use super::*;

/// A small, fixed random source.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    }
}

/// Speech-like: noise, its loudness rising and falling a few times a second.
fn talk(rng: &mut Rng, n: usize, level: f32, seed_phase: f32) -> Vec<f32> {
    let mut lp = 0.0;
    (0..n)
        .map(|i| {
            lp = 0.7 * lp + 0.3 * rng.next();
            let env = 0.5 + 0.5 * (2.0 * std::f32::consts::PI * 3.0 * i as f32 / RATE as f32 + seed_phase).sin();
            lp * env * level
        })
        .collect()
}

/// A room: the sound arrives after `delay` samples, then dies away.
fn room(rng: &mut Rng, delay: usize, len: usize) -> Vec<f32> {
    let mut h = vec![0.0; delay + len];
    for i in 0..len {
        h[delay + i] = rng.next() * 0.5 * (-(i as f32) / (len as f32 / 5.0)).exp();
    }
    h[delay] = 0.6;
    h
}

fn convolve(x: &[f32], h: &[f32]) -> Vec<f32> {
    (0..x.len()).map(|n| h.iter().enumerate().take(n + 1).map(|(k, hk)| hk * x[n - k]).sum()).collect()
}

fn power(s: &[f32]) -> f32 {
    s.iter().map(|v| v * v).sum::<f32>() / s.len().max(1) as f32
}

fn db(a: f32, b: f32) -> f32 {
    10.0 * (a / b.max(1e-20)).log10()
}

fn run(c: &mut Canceller, mic: &[f32], reference: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; mic.len()];
    for ((m, r), o) in mic.as_chunks::<BLOCK>().0.iter().zip(reference.as_chunks::<BLOCK>().0).zip(out.as_chunks_mut::<BLOCK>().0) {
        c.process(m, r, o);
    }
    out
}

#[test]
fn fft_round_trip() {
    let f = Fft::new(256);
    let mut rng = Rng(1);
    let orig: Vec<C> = (0..256).map(|_| C { re: rng.next(), im: rng.next() }).collect();
    let mut x = orig.clone();
    f.run(&mut x, false);
    f.run(&mut x, true);
    for (a, b) in x.iter().zip(&orig) {
        assert!((a.re / 256.0 - b.re).abs() < 1e-4 && (a.im / 256.0 - b.im).abs() < 1e-4);
    }
    // A single tone lands in its own bin.
    let mut t: Vec<C> = (0..256).map(|i| C { re: (2.0 * std::f32::consts::PI * 5.0 * i as f32 / 256.0).cos(), im: 0.0 }).collect();
    f.run(&mut t, false);
    assert!((t[5].re - 128.0).abs() < 1e-2 && t[6].norm() < 1e-3);
}

#[test]
fn takes_the_echo_out() {
    let mut rng = Rng(7);
    let secs = 8;
    let x = talk(&mut rng, secs * RATE, 0.3, 0.0);
    // 60 ms to the microphone, then 40 ms of the room.
    let h = room(&mut rng, 960, 640);
    let mic = convolve(&x, &h);
    let out = run(&mut Canceller::new(), &mic, &x);
    let last = 2 * RATE;
    let erle = db(power(&mic[mic.len() - last..]), power(&out[out.len() - last..]));
    assert!(erle > 25.0, "echo only {erle:.1} dB quieter");
}

#[test]
fn keeps_who_is_talking() {
    let mut rng = Rng(11);
    let n = 10 * RATE;
    let x = talk(&mut rng, n, 0.3, 0.0);
    let h = room(&mut rng, 800, 640);
    let echo = convolve(&x, &h);
    // Someone talks over it in the last 4 seconds, about as loud as the echo.
    let mut near = vec![0.0; n];
    // Louder than the echo, with the same kind of sound (both speech-like).
    let voice = talk(&mut Rng(99), 4 * RATE, 0.5, 1.3);
    near[n - voice.len()..].copy_from_slice(&voice);
    let mic: Vec<f32> = echo.iter().zip(&near).map(|(a, b)| a + b).collect();
    let mut c = Canceller::new();
    let out = run(&mut c, &mic, &x);
    // What's left in the last 4 seconds is mostly the voice: the echo's
    // part much quieter, the voice itself not lost.
    let tail = n - voice.len()..n;
    let residual_vs_voice = db(power(&out[tail.clone()]), power(&near[tail.clone()]));
    assert!(residual_vs_voice > -3.0, "the voice was turned down {residual_vs_voice:.1} dB");
    // Compare with echo alone through a canceller that learned the same.
    let echo_left = {
        let mut c2 = Canceller::new();
        let o = run(&mut c2, &echo, &x);
        power(&o[tail.clone()])
    };
    assert!(db(power(&near[tail]), echo_left) > 15.0, "too much echo left");
}

#[test]
fn never_louder_and_silent_reference_passes_the_microphone() {
    let mut rng = Rng(3);
    let n = 2 * RATE;
    let mic = talk(&mut rng, n, 0.3, 0.0);
    let silent = vec![0.0; n];
    let out = run(&mut Canceller::new(), &mic, &silent);
    // Through, a block later, as loud.
    let d = db(power(&out[BLOCK..]), power(&mic[..n - BLOCK]));
    assert!(d.abs() < 1.0, "{d:.2} dB");
    // A reference that has nothing to do with the microphone: no louder.
    let x = talk(&mut Rng(5), n, 0.5, 0.4);
    let out = run(&mut Canceller::new(), &mic, &x);
    assert!(power(&out) <= power(&mic) * 1.05);
}

#[test]
fn decimator_keeps_speech_and_drops_what_16k_cannot_hold() {
    let tone = |f: f32| -> Vec<f32> {
        (0..48_000)
            .flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * f * i as f32 / 48_000.0).sin() * 0.5;
                [v, v]
            })
            .collect()
    };
    let mut out = Vec::new();
    Decimator::new().push(&tone(1_000.0), &mut out);
    assert_eq!(out.len(), 16_000);
    assert!((db(power(&out[1000..]), 0.125)).abs() < 0.5);
    let mut out = Vec::new();
    Decimator::new().push(&tone(12_000.0), &mut out);
    assert!(db(power(&out[1000..]), 0.125) < -40.0);
}

#[test]
fn finds_how_far_behind_the_microphone_hears() {
    let mut rng = Rng(21);
    let x = talk(&mut rng, 3 * RATE, 0.3, 0.0);
    let h = room(&mut rng, 0, 400);
    let echo = convolve(&x, &h);
    // The microphone's stretch: 1 s from 1 s in.
    let (a, len, before, after) = (RATE, RATE, 4800, 3200);
    for d in [0i64, 700, 4000, -1500] {
        // mic[i] hears played[i - d].
        let mic: Vec<f32> = (a..a + len).map(|i| echo.get((i as i64 - d) as usize).copied().unwrap_or(0.0)).collect();
        let played = &x[a - before..a + len + after];
        let got = find_delay(&mic, played, before, after);
        assert!(got.is_some_and(|g| (g - d).abs() <= 2), "{d}: {got:?}");
    }
    // Nothing alike: no answer.
    let other = talk(&mut Rng(77), 3 * RATE, 0.3, 0.0);
    assert_eq!(find_delay(&other[a..a + len], &x[a - before..a + len + after], before, after), None);
}
