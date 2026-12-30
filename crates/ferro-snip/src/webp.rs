//! A recording as a WebP animation, made a frame at a time.
//!
//! Only what changed since the last frame is kept, exactly as it was on the
//! screen. Where a film or the like plays, exact frames would be far too
//! big: those are kept a little less sharp, and made exact again once the
//! picture has held still. In the file there's the pixels and how long each
//! frame lasts, nothing else: no date, name or program.

use ferro_gfx::Rect;
use ferro_ui::Res;
use image_webp::{ColorType, EncoderParams, WebPEncoder};

/// The longest side a WebP can have.
pub const MAX_SIDE: i32 = 16383;
/// How good the frames of a film are kept, of 100.
const QUALITY: u8 = 80;
/// Frames after a film's last one before what it left is made exact.
const CALM: u32 = 5;
/// The part of the file before its frames.
const HEAD: usize = 12 + 18 + 14;

/// A frame waiting for its end to be known.
struct Pending {
    at: Rect,
    since: u64,
    /// Drawn over the last frame, showing it where this one is see-through.
    over: bool,
    chunk: Vec<u8>,
}

pub struct Animation {
    w: i32,
    h: i32,
    /// The screen as the last frame had it.
    last: Vec<u32>,
    /// Where it was kept less sharp.
    soft: Option<Rect>,
    calm: u32,
    pending: Option<Pending>,
    /// The file so far: room for its start, and the frames done.
    file: Vec<u8>,
}

impl Animation {
    pub fn new(w: i32, h: i32) -> Self {
        Self { w, h, last: Vec::new(), soft: None, calm: 0, pending: None, file: vec![0; HEAD] }
    }

    /// How big it is by now.
    pub fn size(&self) -> usize {
        self.file.len() + self.pending.as_ref().map_or(0, |p| p.chunk.len())
    }

    /// The screen at `at` (milliseconds from the start).
    pub fn frame(&mut self, px: Vec<u32>, at: u64) -> Res<()> {
        let all = Rect::new(0, 0, self.w, self.h);
        if self.last.is_empty() {
            let chunk = exact(&px, self.w, all, None)?;
            self.last = px;
            self.push(Pending { at: all, since: at, over: false, chunk });
            return Ok(());
        }
        // Two frames can't share a moment.
        if self.pending.as_ref().is_some_and(|p| at <= p.since) {
            return Ok(());
        }
        let new = changed(&self.last, &px, self.w);
        let film = new.filter(|r| is_film(&px, self.w, *r));
        self.calm = if film.is_some() { 0 } else { self.calm + 1 };
        let soft = self.soft.filter(|_| self.calm >= CALM);
        let next = if let Some(r) = film {
            self.soft = Some(self.soft.map_or(r, |s| s.union(&r)));
            Pending { at: r, since: at, over: false, chunk: rough(&px, self.w, r)? }
        } else if let Some(s) = soft {
            self.soft = None;
            let r = new.map_or(s, |r| s.union(&r));
            Pending { at: r, since: at, over: false, chunk: exact(&px, self.w, r, None)? }
        } else if let Some(r) = new {
            Pending { at: r, since: at, over: true, chunk: exact(&px, self.w, r, Some(&self.last))? }
        } else {
            return Ok(());
        };
        self.last = px;
        self.push(next);
        Ok(())
    }

    /// The one before `next` ends where `next` starts.
    fn push(&mut self, next: Pending) {
        let end = next.since;
        if let Some(p) = self.pending.replace(next) {
            self.write(&p, end);
        }
    }

    fn write(&mut self, p: &Pending, end: u64) {
        let u24 = |n: u64| -> [u8; 3] {
            let b = n.min(0xff_ffff).to_le_bytes();
            [b[0], b[1], b[2]]
        };
        self.file.extend_from_slice(b"ANMF");
        self.file.extend_from_slice(&(16 + p.chunk.len() as u32).to_le_bytes());
        for n in [p.at.x / 2, p.at.y / 2, p.at.w - 1, p.at.h - 1] {
            self.file.extend_from_slice(&u24(n as u64));
        }
        self.file.extend_from_slice(&u24(end.saturating_sub(p.since).max(1)));
        // Bit 1: put in place of what's there, not over it.
        self.file.push(if p.over { 0 } else { 2 });
        self.file.extend_from_slice(&p.chunk);
    }

    /// The whole file, the last frame lasting until `end`.
    pub fn finish(mut self, end: u64) -> Vec<u8> {
        if let Some(p) = self.pending.take() {
            self.write(&p, end);
        }
        let mut head = Vec::with_capacity(HEAD);
        head.extend_from_slice(b"RIFF");
        head.extend_from_slice(&(self.file.len() as u32 - 8).to_le_bytes());
        head.extend_from_slice(b"WEBPVP8X");
        head.extend_from_slice(&10u32.to_le_bytes());
        // An animation, with see-through frames.
        head.extend_from_slice(&[0x12, 0, 0, 0]);
        head.extend_from_slice(&(self.w as u32 - 1).to_le_bytes()[..3]);
        head.extend_from_slice(&(self.h as u32 - 1).to_le_bytes()[..3]);
        // On no background, for ever.
        head.extend_from_slice(b"ANIM");
        head.extend_from_slice(&6u32.to_le_bytes());
        head.extend_from_slice(&[0; 6]);
        self.file[..HEAD].copy_from_slice(&head);
        self.file
    }
}

/// The box around every pixel that isn't the same in both. A frame can only
/// start at an even place, so it does.
fn changed(old: &[u32], new: &[u32], w: i32) -> Option<Rect> {
    let w = w as usize;
    let rows = || old.chunks_exact(w).zip(new.chunks_exact(w));
    let top = rows().position(|(a, b)| a != b)?;
    let bottom = rows().rposition(|(a, b)| a != b)?;
    let (mut left, mut right) = (w, 0);
    for (a, b) in rows().take(bottom + 1).skip(top).filter(|(a, b)| a != b) {
        left = a.iter().zip(b).take(left).position(|(a, b)| a != b).unwrap_or(left);
        right = right.max(a.iter().zip(b).rposition(|(a, b)| a != b).unwrap_or(0));
    }
    let (x, y) = (left as i32 & !1, top as i32 & !1);
    Some(Rect::new(x, y, right as i32 + 1 - x, bottom as i32 + 1 - y))
}

fn pixels(px: &[u32], w: i32, r: Rect) -> impl Iterator<Item = (usize, u32)> + '_ {
    (r.y..r.bottom()).flat_map(move |y| {
        let row = (y * w) as usize;
        (row + r.x as usize..row + r.right() as usize).map(|i| (i, px[i]))
    })
}

/// Whether it's a film, a photo or the like: programs' own windows are
/// mostly flat, with a pixel like the one beside it or above.
fn is_film(px: &[u32], w: i32, r: Rect) -> bool {
    if r.w < 64 || r.h < 64 {
        return false;
    }
    let inner = Rect::new(r.x + 1, r.y + 1, r.w - 1, r.h - 1);
    let (mut seen, mut noisy) = (0u32, 0u32);
    for (i, p) in pixels(px, w, inner).step_by(7) {
        seen += 1;
        noisy += u32::from(p != px[i - 1] && p != px[i - w as usize]);
    }
    noisy * 5 > seen * 2
}

/// `r` exactly; what's the same in `last` is left see-through.
fn exact(px: &[u32], w: i32, r: Rect, last: Option<&[u32]>) -> Res<Vec<u8>> {
    let data: Vec<u8> = pixels(px, w, r)
        .flat_map(|(i, p)| if last.is_some_and(|l| l[i] == p) { [0; 4] } else { [(p >> 16) as u8, (p >> 8) as u8, p as u8, 255] })
        .collect();
    encode(&data, r, ColorType::Rgba8, EncoderParams::default())
}

/// `r`, a little less sharp.
fn rough(px: &[u32], w: i32, r: Rect) -> Res<Vec<u8>> {
    let data: Vec<u8> = pixels(px, w, r).flat_map(|(_, p)| [(p >> 16) as u8, (p >> 8) as u8, p as u8]).collect();
    let mut params = EncoderParams::default();
    params.use_lossy = true;
    params.lossy_quality = QUALITY;
    encode(&data, r, ColorType::Rgb8, params)
}

/// One picture's part of a WebP: its file without the 12 bytes before it.
fn encode(data: &[u8], r: Rect, color: ColorType, params: EncoderParams) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = WebPEncoder::new(&mut out);
    encoder.set_params(params);
    encoder.encode(data, r.w as u32, r.h as u32, color)?;
    out.drain(..12);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 200;
    const H: i32 = 150;

    fn screen() -> Vec<u32> {
        (0..W * H).map(|i| if (i / W) % 20 < 10 { 0xc0c0c0 } else { 0x000080 }).collect()
    }

    fn film(seed: u32) -> Vec<u32> {
        (0..(W * H) as u32).map(|i| ((i % W as u32 + seed) << 16 | (i / W as u32) << 8 | ((i * 7 + seed) % 50)) & 0xffffff).collect()
    }

    fn rect(px: &mut [u32], r: Rect, c: u32) {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                px[(y * W + x) as usize] = c;
            }
        }
    }

    /// The file played: each frame's pixels as they'd show, and how long.
    fn play(file: &[u8]) -> Vec<(Vec<u32>, u32)> {
        let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(file)).unwrap();
        assert!(d.is_animated());
        assert_eq!(d.dimensions(), (W as u32, H as u32));
        let n = if d.has_alpha() { 4 } else { 3 };
        let mut buf = vec![0; d.output_buffer_size().unwrap()];
        (0..d.num_frames())
            .map(|_| {
                let ms = d.read_frame(&mut buf).unwrap();
                (buf.chunks_exact(n).map(|c| u32::from_be_bytes([0, c[0], c[1], c[2]])).collect(), ms)
            })
            .collect()
    }

    #[test]
    fn plays_back_exactly() {
        let mut a = Animation::new(W, H);
        let one = screen();
        let mut two = one.clone();
        rect(&mut two, Rect::new(31, 41, 17, 9), 0xff0000);
        // One pixel, in the very corner.
        let mut three = two.clone();
        three[(W * H - 1) as usize] = 0x00ff00;
        a.frame(one.clone(), 0).unwrap();
        a.frame(two.clone(), 100).unwrap();
        a.frame(two.clone(), 200).unwrap();
        a.frame(three.clone(), 300).unwrap();
        let played = play(&a.finish(1000));
        assert_eq!(played.iter().map(|p| p.1).collect::<Vec<_>>(), [100, 200, 700]);
        assert!(played[0].0 == one && played[1].0 == two && played[2].0 == three);
    }

    #[test]
    fn a_film_gets_exact_once_still() {
        let mut a = Animation::new(W, H);
        a.frame(screen(), 0).unwrap();
        for i in 1..4 {
            a.frame(film(i as u32), i * 100).unwrap();
        }
        for i in 4..20 {
            a.frame(film(3), i * 100).unwrap();
        }
        let played = play(&a.finish(2000));
        assert_eq!(played.len(), 5);
        assert!(played[3].0 != film(3), "kept less sharp while it plays");
        let far = played[3].0.iter().zip(film(3)).map(|(a, b)| (a >> 8 & 0xff).abs_diff(b >> 8 & 0xff)).max();
        assert!(far.unwrap() < 60, "but the same picture: {far:?}");
        assert!(played[4].0 == film(3));
        assert_eq!(played.iter().map(|p| p.1).sum::<u32>(), 2000);
    }

    #[test]
    fn a_film_gets_exact_with_something_else_going_on() {
        let mut a = Animation::new(W, H);
        a.frame(film(1), 0).unwrap();
        a.frame(film(2), 100).unwrap();
        // A clock ticking in the corner.
        let mut px = film(2);
        for i in 2..12 {
            rect(&mut px, Rect::new(0, 0, 8, 8), i as u32 * 9);
            a.frame(px.clone(), i * 100).unwrap();
        }
        assert!(play(&a.finish(1200)).last().unwrap().0 == px);
    }

    #[test]
    fn only_pixels_in_the_file() {
        let mut a = Animation::new(W, H);
        a.frame(screen(), 0).unwrap();
        a.frame(film(1), 100).unwrap();
        let file = a.finish(200);
        assert_eq!(u32::from_le_bytes(file[4..8].try_into().unwrap()) as usize, file.len() - 8);
        let (mut i, mut names) = (12, Vec::new());
        while i < file.len() {
            let len = u32::from_le_bytes(file[i + 4..i + 8].try_into().unwrap()) as usize;
            names.push(String::from_utf8_lossy(&file[i..i + 4]).into_owned());
            i += 8 + len + len % 2;
        }
        assert_eq!(names, ["VP8X", "ANIM", "ANMF", "ANMF"]);
        assert_eq!(i, file.len());
    }

    #[test]
    fn finds_what_changed() {
        let one = screen();
        assert_eq!(changed(&one, &one, W), None);
        let mut two = one.clone();
        two[(W * 7 + 5) as usize] = 1;
        two[(W * 9 + 3) as usize] = 1;
        assert_eq!(changed(&one, &two, W), Some(Rect::new(2, 6, 4, 4)));
        assert!(!is_film(&one, W, Rect::new(0, 0, W, H)));
        assert!(is_film(&film(0), W, Rect::new(0, 0, W, H)));
    }

    /// `cargo test --release -- --ignored --nocapture speed`
    #[test]
    #[ignore = "a measurement"]
    fn speed() {
        let (w, h) = (1920, 1080);
        let r = Rect::new(0, 0, w, h);
        let photo: Vec<u32> = (0..(w * h) as u32)
            .map(|i| {
                let (x, y) = (i % 1920, i / 1920);
                let n = i.wrapping_mul(2654435761) >> 29;
                ((x / 8 + n) << 16 | (y / 5 + n) << 8 | ((x + y) / 12 + n)) & 0xffffff
            })
            .collect();
        for (name, f) in [("exact", exact as fn(&[u32], i32, Rect, Option<&[u32]>) -> Res<Vec<u8>>), ("rough", |p, w, r, _| rough(p, w, r))] {
            let t = std::time::Instant::now();
            let n = f(&photo, w, r, None).unwrap().len();
            println!("{name}: {n} bytes in {:?}", t.elapsed());
        }
        let t = std::time::Instant::now();
        changed(&photo, &photo, w);
        println!("compared in {:?}", t.elapsed());
    }
}
