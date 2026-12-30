//! Digital Rain: green signs falling at three distances, the near ones
//! big, bright and quick, the far ones small, dim and slow. The signs stay
//! where they fell and fade there, now and then changing into another; the
//! last one down is nearly white, with a glow round it.
//!
//! All of it is drawn by the processor, so it's kept cheap: every sign is
//! drawn once, at the start, and a frame is only a page of brightnesses
//! (the brightest sign at each point wins) turned into colours at the end.

use ferro_gfx::Surface;

/// The signs, as the strokes of a pen on a 10 by 12 grid: katakana, a few
/// digits and marks. They're shown mirrored.
const SIGNS: [&str; 44] = [
    "1,1 9,1 6,5;5,4 5,8 2,12",
    "9,0 1,6;6,4 6,12",
    "5,0 5,2;1,6 1,3 9,3 8,8 4,12",
    "2,2 8,2;5,2 5,10;1,10 9,10",
    "1,4 9,4;6,0 6,12 4,11;6,4 1,10",
    "1,3 9,3 8,11 6,11;5,0 4,6 1,12",
    "1,4 9,3;1,8 9,7;4,0 6,12",
    "4,0 1,5;4,2 9,2 7,8 2,12",
    "3,0 1,5;3,3 9,3;7,3 6,8 3,12",
    "1,2 9,2 9,11 1,11",
    "1,4 9,4;3,1 3,8;7,1 7,8 4,12",
    "1,1 3,3;1,5 3,7;1,12 6,10 9,4",
    "1,2 8,2 6,7 1,12;6,7 9,12",
    "1,5 9,3 7,7;4,0 4,10 9,10",
    "1,1 3,5;9,1 7,8 3,12",
    "4,0 1,5;4,2 9,2 7,8 2,12;3,5 7,8",
    "8,0 2,2;1,5 9,5;5,1 5,8 2,12",
    "1,2 2,5;4,1 5,4;9,2 7,8 3,12",
    "2,1 8,1;1,5 9,5;5,5 5,8 2,12",
    "4,0 4,12;4,5 9,8",
    "1,4 9,4;5,0 5,7 2,12",
    "2,3 8,3;1,10 9,10",
    "5,0 5,2;1,3 8,3 1,9;5,6 5,12;6,6 9,9",
    "4,3 1,11;6,3 9,11",
    "2,1 2,11 9,11;8,3 2,6",
    "1,4 9,4;5,0 5,12;3,7 1,10;7,7 9,10",
    "1,2 9,2 5,8;3,6 7,11",
    "2,1 8,3;2,5 8,7;1,9 9,12",
    "5,0 1,10 8,10;6,6 9,12",
    "8,0 5,8 1,12;2,4 8,10",
    "2,1 8,1;1,6 9,6;4,1 4,11 9,11",
    "1,4 9,3 7,6;3,1 5,12",
    "1,1 9,1 9,11 1,11;2,6 9,6",
    "2,1 8,1;1,5 9,5 7,9 3,12",
    "2,1 2,7;8,0 8,7 4,12",
    "3,2 3,8 1,12;6,1 6,11 9,8",
    "1,6 1,2 9,2 8,8 4,12",
    "1,2 4,4;1,12 6,10 9,4",
    "2,1 8,1 8,11 2,11 2,1",
    "3,3 5,1 5,12",
    "1,1 9,1 4,12",
    "7,12 7,1 1,8 9,8",
    "5,2 5,4;5,8 5,10",
    "1,6 9,6;5,2 5,10",
];

/// How bright the trail is just behind the last sign down (which is 255).
const TRAIL: f32 = 172.0;

/// The distances: a sign's height on a screen 1080 high, how bright, how
/// many signs it falls a second (least, most), and how long a gap there is
/// between two falls in a column, in signs.
const LAYERS: [(f32, f32, (f32, f32), f32); 3] = [(13.0, 0.36, (5.0, 11.0), 34.0), (21.0, 0.68, (8.0, 17.0), 42.0), (34.0, 1.0, (11.0, 22.0), 64.0)];

/// Frames a second (the main loop's).
const FPS: f32 = 30.0;

/// A small random number generator (xorshift): looks are all it's for.
pub(crate) struct Dice(u32);

impl Dice {
    pub(crate) fn new(seed: u32) -> Self {
        Self(seed.wrapping_mul(2_654_435_769) | 1)
    }
    pub(crate) fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    /// Between `a` and `b`.
    pub(crate) fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * (self.next() >> 8) as f32 / (1 << 24) as f32
    }
    fn sign(&mut self) -> u8 {
        (self.next() % SIGNS.len() as u32) as u8
    }
}

/// One fall down a column.
struct Fall {
    /// Where the last sign down is, in signs from the top.
    head: f32,
    speed: f32,
    length: f32,
}

struct Layer {
    /// A sign's place on the screen.
    cell: (i32, i32),
    /// How far its glow reaches beyond that.
    glow: i32,
    bright: f32,
    speeds: (f32, f32),
    gap: f32,
    rows: i32,
    falls: Vec<Fall>,
    /// The sign at each place, a column after the other.
    signs: Vec<u8>,
    /// Every sign drawn, glow and all: how bright each point is.
    drawn: Vec<Vec<u8>>,
}

pub struct Rain {
    size: (i32, i32),
    layers: Vec<Layer>,
    dice: Dice,
    /// The frame: how bright each point is.
    light: Vec<u8>,
    colors: [u32; 256],
}

/// How far `p` is from the stroke from `a` to `b`.
fn distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Draws a sign for a place of `cell`, with `glow` more on every side.
fn draw_sign(sign: &str, (cw, ch): (i32, i32), glow: i32) -> Vec<u8> {
    let (cw, ch) = (cw as f32, ch as f32);
    let at = |point: &str| {
        let (x, y) = point.split_once(',').unwrap_or(("0", "0"));
        let (x, y) = (x.parse().unwrap_or(0.0f32), y.parse().unwrap_or(0.0f32));
        // Mirrored, with a little room between it and the next.
        (cw * (0.88 - 0.076 * x), ch * (0.09 + 0.068 * y))
    };
    let mut strokes = Vec::new();
    for line in sign.split(';') {
        let points: Vec<(f32, f32)> = line.split(' ').map(at).collect();
        strokes.extend(points.windows(2).map(|p| (p[0], p[1])));
    }
    let (w, h) = (cw as i32 + 2 * glow, ch as i32 + 2 * glow);
    let (pen, reach) = (0.35 + ch * 0.032, (glow as f32 * 0.5).max(0.6));
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let p = ((x - glow) as f32 + 0.5, (y - glow) as f32 + 0.5);
            let d = strokes.iter().map(|&(a, b)| distance(p, a, b)).fold(f32::MAX, f32::min);
            let line = (pen + 0.5 - d).clamp(0.0, 1.0);
            let halo = 0.34 * (-(d / reach).powi(2) * 0.5).exp();
            out.push((255.0 * line.max(halo)) as u8);
        }
    }
    out
}

/// From dark green, by green, to nearly white.
fn colors() -> [u32; 256] {
    let steps = [(0.0, [0.0, 0.0, 0.0]), (60.0, [0.0, 62.0, 22.0]), (TRAIL, [22.0, 226.0, 84.0]), (255.0, [232.0, 255.0, 238.0])];
    std::array::from_fn(|i| {
        let i = i as f32;
        let k = steps.iter().rposition(|s| s.0 <= i).unwrap_or(0).min(steps.len() - 2);
        let ((from, a), (to, b)) = (steps[k], steps[k + 1]);
        let t = (i - from) / (to - from);
        (0..3).fold(0, |c, n| c << 8 | (a[n] + (b[n] - a[n]) * t) as u32)
    })
}

/// How bright a sign is, `behind` signs behind the last one down.
fn brightness(behind: f32, length: f32) -> f32 {
    if behind < 0.0 || behind >= length {
        0.0
    } else if behind < 1.0 {
        255.0
    } else if behind < 2.0 {
        // From nearly white into the trail's green, not at a stroke.
        255.0 + (TRAIL - 255.0) * (behind - 1.0)
    } else {
        TRAIL * (1.0 - (behind - 2.0) / (length - 2.0).max(1.0)).powf(1.2)
    }
}

impl Rain {
    pub fn new(w: i32, h: i32, seed: u32) -> Self {
        let mut dice = Dice(seed | 1);
        let scale = (h as f32 / 1080.0).max(0.45);
        let layers = LAYERS
            .iter()
            .map(|&(height, bright, speeds, gap)| {
                let ch = (height * scale).round().max(6.0) as i32;
                let cw = (ch as f32 * 0.84).round() as i32;
                let glow = (ch as f32 * 0.24).round() as i32;
                let (cols, rows) = (w / cw + 1, h / ch + 1);
                let falls = (0..cols)
                    .map(|_| {
                        let length = dice.between(0.3, 0.9) * rows as f32;
                        // Already raining as it comes up.
                        Fall { head: dice.between(-gap, rows as f32 + length), speed: dice.between(speeds.0, speeds.1), length }
                    })
                    .collect();
                let signs = (0..cols * rows).map(|_| dice.sign()).collect();
                let drawn = SIGNS.iter().map(|s| draw_sign(s, (cw, ch), glow)).collect();
                Layer { cell: (cw, ch), glow, bright, speeds, gap, rows, falls, signs, drawn }
            })
            .collect();
        Self { size: (w, h), layers, dice, light: vec![0; (w * h) as usize], colors: colors() }
    }

    pub fn tick(&mut self) {
        for l in &mut self.layers {
            for (col, f) in l.falls.iter_mut().enumerate() {
                let was = f.head.floor() as i32;
                f.head += f.speed / FPS;
                let now = f.head.floor() as i32;
                // Each new one down is another sign than the last time.
                if now != was && (0..l.rows).contains(&now) {
                    l.signs[col * l.rows as usize + now as usize] = self.dice.sign();
                }
                if f.head - f.length > l.rows as f32 {
                    f.head = -self.dice.between(0.0, l.gap);
                    f.speed = self.dice.between(l.speeds.0, l.speeds.1);
                    f.length = self.dice.between(0.3, 0.9) * l.rows as f32;
                }
            }
            // Some of those there change where they are.
            for _ in 0..l.signs.len() / 160 + 1 {
                let i = self.dice.next() as usize % l.signs.len();
                l.signs[i] = self.dice.sign();
            }
        }
    }

    pub fn draw(&mut self, s: &mut Surface) {
        self.light.fill(0);
        let (w, h) = self.size;
        for l in &self.layers {
            let (cw, ch) = l.cell;
            for (col, f) in l.falls.iter().enumerate() {
                let first = ((f.head - f.length).floor() as i32).max(0);
                let last = (f.head.floor() as i32).min(l.rows - 1);
                for row in first..=last {
                    let level = (brightness(f.head - row as f32, f.length) * l.bright) as u32;
                    if level < 6 {
                        continue;
                    }
                    let sign = &l.drawn[l.signs[col * l.rows as usize + row as usize] as usize];
                    // The glow of those that are nearly out can't be seen.
                    let edge = if level > 70 { 0 } else { l.glow };
                    let wide = cw + 2 * l.glow;
                    let (left, top) = (col as i32 * cw - l.glow, row * ch - l.glow);
                    let (x0, x1) = ((left + edge).max(0), (left + wide - edge).min(w));
                    if x0 >= x1 {
                        continue;
                    }
                    for y in (top + edge).max(0)..(top + ch + 2 * l.glow - edge).min(h) {
                        let from = ((y - top) * wide + x0 - left) as usize;
                        let to = (y * w + x0) as usize;
                        let n = (x1 - x0) as usize;
                        for (at, &m) in self.light[to..to + n].iter_mut().zip(&sign[from..from + n]) {
                            *at = (*at).max((u32::from(m) * level / 255) as u8);
                        }
                    }
                }
            }
        }
        for (px, &light) in s.pixels_mut().iter_mut().zip(&self.light) {
            *px = self.colors[usize::from(light)];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_are_drawn_whole() {
        for sign in SIGNS {
            for point in sign.split([';', ' ']) {
                let (x, y) = point.split_once(',').expect(sign);
                assert!(x.parse::<u32>().unwrap() <= 10 && y.parse::<u32>().unwrap() <= 12, "{sign}");
            }
            assert!(draw_sign(sign, (28, 34), 8).contains(&255), "{sign}");
        }
    }

    #[test]
    fn it_rains_on_and_on() {
        // Odd sizes too: the preview's, and a screen narrower than a sign.
        for (w, h) in [(640, 480), (152, 112), (5, 5)] {
            let mut rain = Rain::new(w, h, 7);
            let mut s = Surface::new(w as usize, h as usize);
            let mut before = Vec::new();
            for frame in 0..900 {
                rain.tick();
                if frame % 150 == 0 {
                    rain.draw(&mut s);
                    assert!(w < 100 || s.pixels().iter().any(|&p| p != 0), "{w}x{h}: dry at frame {frame}");
                    assert!(w < 100 || s.pixels() != before, "{w}x{h}: stood still at frame {frame}");
                    before = s.pixels().to_vec();
                }
            }
        }
    }

    #[test]
    fn the_last_one_down_is_the_brightest() {
        assert_eq!(brightness(-0.1, 20.0), 0.0);
        assert_eq!(brightness(0.5, 20.0), 255.0);
        let trail: Vec<f32> = (1..20).map(|b| brightness(b as f32, 20.0)).collect();
        assert!(trail.windows(2).all(|t| t[0] >= t[1]), "{trail:?}");
        assert_eq!(brightness(20.0, 20.0), 0.0);
        assert_eq!((colors()[0], colors()[255]), (0, 0xE8FFEE));
    }
}
