//! FerroOS's echo cancelling: what the speakers play, taken back out of
//! what the microphone hears, so a call or a voice command isn't drowned by
//! the video playing at the same time.
//!
//! [`Canceller`] takes the microphone and the sound being played (the
//! reference) in blocks of [`BLOCK`] samples at [`RATE`], mono, and gives
//! back the microphone without the echo. It learns the way the sound gets
//! from the speakers to the microphone (the room, the delay) as it goes:
//! a frequency-domain adaptive filter in partitions (overlap-save), [`TAPS`]
//! long, which keeps learning while only the speakers are heard and holds
//! still while someone is talking. What's left of the echo after it is
//! turned down further, frequency by frequency (a residual echo
//! suppressor). It never makes the microphone louder than it was.
//!
//! [`Decimator`] turns what's played (48 kHz stereo) into the reference.

/// Samples a second.
pub const RATE: usize = 16_000;
/// Samples in a block (8 ms).
pub const BLOCK: usize = 128;
/// The FFT's size.
const N: usize = 2 * BLOCK;
/// Partitions: how long an echo it can learn, in blocks.
const PARTS: usize = 40;
/// The longest echo it can learn, in samples (320 ms).
pub const TAPS: usize = PARTS * BLOCK;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C {
    pub re: f32,
    pub im: f32,
}

impl C {
    const ZERO: C = C { re: 0.0, im: 0.0 };
    fn mul(self, o: C) -> C {
        C { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
    fn conj_mul(self, o: C) -> C {
        // conj(self) * o
        C { re: self.re * o.re + self.im * o.im, im: self.re * o.im - self.im * o.re }
    }
    fn norm(self) -> f32 {
        self.re * self.re + self.im * self.im
    }
    fn scale(self, s: f32) -> C {
        C { re: self.re * s, im: self.im * s }
    }
    fn add(self, o: C) -> C {
        C { re: self.re + o.re, im: self.im + o.im }
    }
}

/// An in-place radix-2 FFT of one size.
pub struct Fft {
    n: usize,
    tw: Vec<C>,
    rev: Vec<usize>,
}

impl Fft {
    pub fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two() && n >= 2);
        let bits = n.trailing_zeros();
        let rev = (0..n).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect();
        let tw = (0..n / 2)
            .map(|k| {
                let a = -2.0 * std::f64::consts::PI * k as f64 / n as f64;
                C { re: a.cos() as f32, im: a.sin() as f32 }
            })
            .collect();
        Fft { n, tw, rev }
    }

    /// Forward (inverse: false) or inverse, unscaled.
    pub fn run(&self, x: &mut [C], inverse: bool) {
        let n = self.n;
        assert_eq!(x.len(), n);
        for (i, &j) in self.rev.iter().enumerate() {
            if i < j {
                x.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for start in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let mut w = self.tw[k * step];
                    if inverse {
                        w.im = -w.im;
                    }
                    let a = x[start + k];
                    let b = x[start + k + len / 2].mul(w);
                    x[start + k] = a.add(b);
                    x[start + k + len / 2] = C { re: a.re - b.re, im: a.im - b.im };
                }
            }
            len *= 2;
        }
    }
}

/// The echo canceller.
pub struct Canceller {
    fft: Fft,
    /// The reference's last block (the first half of the next FFT).
    last: [f32; BLOCK],
    /// The reference's spectra, newest first.
    xs: Vec<Vec<C>>,
    /// Their power summed, per frequency.
    xpow: Vec<f32>,
    /// The filter, a spectrum a partition.
    w: Vec<Vec<C>>,
    /// Smoothed powers: microphone, what's left, the echo as estimated.
    pd: f32,
    pe: f32,
    py: f32,
    /// Blocks of reference heard so far (it learns fastest at first).
    heard: u32,
    /// Blocks in a row that came out louder than the microphone.
    worse: u32,
    /// How much of the echo the filter misses (the suppressor's measure).
    leak: f32,
    post: PostFilter,
}

impl Default for Canceller {
    fn default() -> Self {
        Self::new()
    }
}

impl Canceller {
    pub fn new() -> Canceller {
        Canceller {
            fft: Fft::new(N),
            last: [0.0; BLOCK],
            xs: vec![vec![C::ZERO; N]; PARTS],
            xpow: vec![0.0; N],
            w: vec![vec![C::ZERO; N]; PARTS],
            pd: 0.0,
            pe: 0.0,
            py: 0.0,
            heard: 0,
            worse: 0,
            leak: 1.0,
            post: PostFilter::new(),
        }
    }

    /// Forgets what it learned (the room changed beyond following).
    pub fn reset(&mut self) {
        for w in &mut self.w {
            w.fill(C::ZERO);
        }
        self.heard = 0;
        self.worse = 0;
        self.leak = 1.0;
    }

    /// Where the echo it learned is strongest, in samples after the
    /// sound played, and how much of the echo it misses (for tests).
    pub fn learned(&self) -> (usize, f32) {
        let mut best = (0, 0.0f32);
        for (p, w) in self.w.iter().enumerate() {
            let mut t = w.clone();
            self.fft.run(&mut t, true);
            for (i, v) in t[..BLOCK].iter().enumerate() {
                if v.norm() > best.1 {
                    best = (p * BLOCK + i, v.norm());
                }
            }
        }
        (best.0, self.leak)
    }

    /// One block: the microphone and the reference, both [`BLOCK`] samples
    /// (-1.0 to 1.0), into `out`.
    pub fn process(&mut self, mic: &[f32], reference: &[f32], out: &mut [f32]) {
        assert!(mic.len() == BLOCK && reference.len() == BLOCK && out.len() == BLOCK);
        // The reference's newest spectrum: the last two blocks.
        let mut x = self.xs.pop().expect("partitions");
        for (p, v) in self.xpow.iter_mut().zip(&x) {
            *p -= v.norm();
        }
        for i in 0..BLOCK {
            x[i] = C { re: self.last[i], im: 0.0 };
            x[BLOCK + i] = C { re: reference[i], im: 0.0 };
        }
        self.fft.run(&mut x, false);
        for (p, v) in self.xpow.iter_mut().zip(&x) {
            *p = (*p + v.norm()).max(0.0);
        }
        self.xs.insert(0, x);
        self.last.copy_from_slice(reference);

        // The echo as the filter has it.
        let mut y = vec![C::ZERO; N];
        for (w, x) in self.w.iter().zip(&self.xs) {
            for k in 0..N {
                y[k] = y[k].add(w[k].mul(x[k]));
            }
        }
        self.fft.run(&mut y, true);
        let inv = 1.0 / N as f32;
        let mut echo = [0f32; BLOCK];
        let mut e = [0f32; BLOCK];
        for i in 0..BLOCK {
            echo[i] = y[BLOCK + i].re * inv;
            e[i] = mic[i] - echo[i];
        }

        let energy = |s: &[f32]| s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32;
        let (d, ee, yy, xx) = (energy(mic), energy(&e), energy(&echo), energy(reference));
        let a = 0.9;
        self.pd = a * self.pd + (1.0 - a) * d;
        self.pe = a * self.pe + (1.0 - a) * ee;
        self.py = a * self.py + (1.0 - a) * yy;

        // Learning: only while the speakers play something, fastest at
        // first, and slower the more of what's left isn't the echo it
        // expects (someone talking): that's not to be learned.
        if xx > 1e-7 {
            self.heard = self.heard.saturating_add(1);
            let fit = (self.py / (self.pe + self.py + 1e-9)).clamp(0.0, 1.0);
            let start = if self.heard < 250 { 1.0 - self.heard as f32 / 250.0 } else { 0.0 };
            let mu = 0.5 * fit.max(start).max(0.02);
            let mut ef = vec![C::ZERO; N];
            for i in 0..BLOCK {
                ef[BLOCK + i] = C { re: e[i], im: 0.0 };
            }
            self.fft.run(&mut ef, false);
            let floor = 1e-6 * N as f32 * N as f32 / PARTS as f32;
            for p in 0..PARTS {
                let mut g = vec![C::ZERO; N];
                for k in 0..N {
                    g[k] = self.xs[p][k].conj_mul(ef[k]).scale(1.0 / (self.xpow[k] + floor));
                }
                // Kept to the first half (a linear, not a circular, filter).
                self.fft.run(&mut g, true);
                for v in &mut g[BLOCK..] {
                    *v = C::ZERO;
                }
                for v in &mut g[..BLOCK] {
                    *v = C { re: v.re * inv, im: 0.0 };
                }
                self.fft.run(&mut g, false);
                for (w, v) in self.w[p].iter_mut().zip(&g) {
                    *w = w.add(v.scale(mu));
                }
            }
        }

        // Gone wrong (louder than the microphone for a while): start over.
        if self.pe > 2.0 * self.pd + 1e-9 {
            self.worse += 1;
            if self.worse > 60 {
                self.reset();
            }
        } else {
            self.worse = 0;
        }

        // Never louder than the microphone itself.
        let clean = if ee > d { mic } else { &e[..] };
        self.post.process(clean, &echo, out);
        self.leak = self.post.leak;
    }
}

/// The residual echo suppressor: each frequency of what's left turned
/// down by as much of it as is the echo the filter expected there. Half
/// overlapping windows (square-root Hann), so it delays a block.
struct PostFilter {
    fft: Fft,
    win: Vec<f32>,
    e_in: Vec<f32>,
    y_in: Vec<f32>,
    tail: Vec<f32>,
    gain: Vec<f32>,
    /// How much of the echo the filter misses: what's left rising and
    /// falling over time with the echo expected, each frequency on its own
    /// (someone talking doesn't, so isn't counted), over how much the
    /// echo itself rises and falls. Running averages, per frequency.
    e_avg: Vec<f32>,
    y_avg: Vec<f32>,
    pey: Vec<f32>,
    pyy: Vec<f32>,
    leak: f32,
}

impl PostFilter {
    fn new() -> PostFilter {
        let win = (0..N).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / N as f32).sin()).collect();
        PostFilter {
            fft: Fft::new(N),
            win,
            e_in: vec![0.0; N],
            y_in: vec![0.0; N],
            tail: vec![0.0; BLOCK],
            gain: vec![1.0; N],
            e_avg: vec![0.0; N],
            y_avg: vec![0.0; N],
            pey: vec![0.0; N],
            pyy: vec![0.0; N],
            leak: 1.0,
        }
    }

    fn process(&mut self, e: &[f32], echo: &[f32], out: &mut [f32]) {
        self.e_in.copy_within(BLOCK.., 0);
        self.e_in[BLOCK..].copy_from_slice(e);
        self.y_in.copy_within(BLOCK.., 0);
        self.y_in[BLOCK..].copy_from_slice(echo);
        let mut ef: Vec<C> = (0..N).map(|i| C { re: self.e_in[i] * self.win[i], im: 0.0 }).collect();
        let mut yf: Vec<C> = (0..N).map(|i| C { re: self.y_in[i] * self.win[i], im: 0.0 }).collect();
        self.fft.run(&mut ef, false);
        self.fft.run(&mut yf, false);
        let e2: Vec<f32> = ef.iter().map(|v| v.norm()).collect();
        let y2: Vec<f32> = yf.iter().map(|v| v.norm()).collect();
        let a = 0.97;
        let (mut cross, mut var) = (0f32, 0f32);
        for k in 0..N {
            self.e_avg[k] = a * self.e_avg[k] + (1.0 - a) * e2[k];
            self.y_avg[k] = a * self.y_avg[k] + (1.0 - a) * y2[k];
            let (de, dy) = (e2[k] - self.e_avg[k], y2[k] - self.y_avg[k]);
            self.pey[k] = a * self.pey[k] + (1.0 - a) * de * dy;
            self.pyy[k] = a * self.pyy[k] + (1.0 - a) * dy * dy;
            cross += self.pey[k];
            var += self.pyy[k];
        }
        if var > 1e-12 {
            self.leak = (cross / var).clamp(0.0005, 1.0);
        }
        let leak = self.leak;
        for k in 0..N {
            let want = (1.0 - 2.0 * leak * y2[k] / (e2[k] + 1e-9)).clamp(0.1, 1.0);
            // Down at once, back up gently.
            let g = &mut self.gain[k];
            *g = if want < *g { want } else { 0.7 * *g + 0.3 * want };
            ef[k] = ef[k].scale(*g);
        }
        self.fft.run(&mut ef, true);
        let inv = 1.0 / N as f32;
        for i in 0..BLOCK {
            out[i] = (self.tail[i] + ef[i].re * inv * self.win[i]).clamp(-1.0, 1.0);
            self.tail[i] = ef[BLOCK + i].re * inv * self.win[BLOCK + i];
        }
    }
}

/// How far behind what's played the microphone hears it: the lag, in
/// samples, at which the two are most alike (cross-correlation with each
/// frequency weighted alike, GCC-PHAT, which gives a sharp peak even for
/// sound with a strong bass). `mic` is a stretch of the microphone, and
/// `played` the same stretch of what's played, starting `before` samples
/// earlier and going on `after` samples later: the answer is from
/// -`after` (heard before it's played: the two arrive here unevenly) to
/// `before`. None when there's no clear peak (silence, nothing alike).
pub fn find_delay(mic: &[f32], played: &[f32], before: usize, after: usize) -> Option<i64> {
    let span = before + after;
    if played.len() < mic.len() + span || mic.is_empty() {
        return None;
    }
    let n = (played.len() + mic.len()).next_power_of_two();
    let fft = Fft::new(n);
    let mut a: Vec<C> = mic.iter().map(|&v| C { re: v, im: 0.0 }).chain(std::iter::repeat(C::ZERO)).take(n).collect();
    let mut b: Vec<C> = played.iter().map(|&v| C { re: v, im: 0.0 }).chain(std::iter::repeat(C::ZERO)).take(n).collect();
    fft.run(&mut a, false);
    fft.run(&mut b, false);
    for k in 0..n {
        let x = a[k].conj_mul(b[k]);
        let m = x.norm().sqrt();
        a[k] = if m > 1e-12 { x.scale(1.0 / m) } else { C::ZERO };
    }
    fft.run(&mut a, true);
    // c[k]: mic[i] against played[i + k]; the lag is before - k.
    let c: Vec<f32> = a[..=span].iter().map(|v| v.re).collect();
    let (k, peak) = c.iter().enumerate().fold((0, f32::MIN), |b, (i, &v)| if v > b.1 { (i, v) } else { b });
    let mean = c.iter().map(|v| v.abs()).sum::<f32>() / c.len() as f32;
    (peak > 8.0 * mean && peak > 0.0).then(|| before as i64 - k as i64)
}

/// 48 kHz stereo to 16 kHz mono: both sides together, frequencies above
/// what 16 kHz holds taken out (a windowed-sinc low-pass), every third kept.
pub struct Decimator {
    taps: Vec<f32>,
    hist: Vec<f32>,
    phase: usize,
}

impl Default for Decimator {
    fn default() -> Self {
        Self::new()
    }
}

impl Decimator {
    pub fn new() -> Decimator {
        let n = 63;
        let fc = 7_000.0 / 48_000.0;
        let mid = (n - 1) as f32 / 2.0;
        let mut taps: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 - mid;
                let sinc = if t == 0.0 { 2.0 * fc } else { (2.0 * std::f32::consts::PI * fc * t).sin() / (std::f32::consts::PI * t) };
                let w = 0.42 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos()
                    + 0.08 * (4.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos();
                sinc * w
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        for t in &mut taps {
            *t /= sum;
        }
        Decimator { hist: vec![0.0; n], taps, phase: 0 }
    }

    /// Interleaved stereo frames in, mono samples onto `out`.
    pub fn push(&mut self, stereo: &[f32], out: &mut Vec<f32>) {
        for &[l, r] in stereo.as_chunks::<2>().0 {
            self.hist.rotate_left(1);
            *self.hist.last_mut().expect("taps") = 0.5 * (l + r);
            self.phase += 1;
            if self.phase == 3 {
                self.phase = 0;
                out.push(self.hist.iter().zip(&self.taps).map(|(a, b)| a * b).sum());
            }
        }
    }
}

#[cfg(test)]
mod tests;
