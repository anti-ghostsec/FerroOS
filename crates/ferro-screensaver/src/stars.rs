//! Flying Stars: a flight through a field of stars. They come up out of the
//! dark, white, blue and amber, and stretch into streaks as they pass; the
//! ship leans slowly into long turns and now and then goes faster.

use crate::rain::Dice;
use ferro_gfx::Surface;

/// How many, on a screen 1920 by 1080 (more on a bigger one, a little).
const STARS: usize = 1700;
/// How far ahead the farthest is, and how near one gets before it's behind.
const FAR: f32 = 10.0;
const NEAR: f32 = 0.12;
/// Frames a second (the main loop's).
const FPS: f32 = 30.0;

/// The colours of stars, hot to cool, and how many in ten are each.
const COLOURS: [(u32, u32); 5] = [(0x9FC0FF, 2), (0xDCE6FF, 4), (0xFFFFFF, 2), (0xFFE7C2, 1), (0xFFB57A, 1)];

struct Star {
    x: f32,
    y: f32,
    z: f32,
    /// How big and bright it is beside the others.
    size: f32,
    colour: [f32; 3],
}

pub struct Starfield {
    stars: Vec<Star>,
    dice: Dice,
    /// Seconds flown.
    time: f32,
    speed: f32,
    /// How far the ship has rolled since the last frame, and in all.
    turned: f32,
    w: i32,
    h: i32,
}

fn new_star(dice: &mut Dice, z: f32, aspect: f32) -> Star {
    // Few are big: most are far, faint ones.
    let size = 0.55 + 1.6 * dice.between(0.0, 1.0).powi(6);
    let mut pick = dice.next() % COLOURS.iter().map(|c| c.1).sum::<u32>();
    let colour = COLOURS
        .iter()
        .find(|c| {
            let here = pick < c.1;
            pick = pick.wrapping_sub(c.1);
            here
        })
        .map_or(0xFFFFFF, |c| c.0);
    let part = |shift: u32| (colour >> shift & 255) as f32;
    // Over all there is to see at that distance, and some round it.
    let reach = z * 0.75;
    Star { x: dice.between(-reach * aspect, reach * aspect), y: dice.between(-reach, reach), z, size, colour: [part(16), part(8), part(0)] }
}

impl Starfield {
    pub fn new(w: i32, h: i32, seed: u32) -> Self {
        let mut dice = Dice::new(seed);
        let many = ((w as f32 * h as f32 / (1920.0 * 1080.0)).sqrt().clamp(0.35, 1.8) * STARS as f32) as usize;
        let aspect = w as f32 / h.max(1) as f32;
        // As many near as far, for each bit of the sky.
        let stars = (0..many)
            .map(|_| {
                let z = NEAR + (FAR - NEAR) * dice.between(0.0, 1.0).sqrt();
                new_star(&mut dice, z, aspect)
            })
            .collect();
        Self { stars, dice, time: 0.0, speed: 1.6, turned: 0.0, w, h }
    }

    pub fn tick(&mut self) {
        self.time += 1.0 / FPS;
        let t = self.time;
        // Cruising, with a burst about every forty seconds.
        let burst = ((t * std::f32::consts::TAU / 41.0).sin() - 0.8).max(0.0) * 5.0;
        self.speed = 1.5 + 0.4 * (t * 0.13).sin() + 4.5 * burst * burst;
        self.turned = 0.0022 * (t * 0.09).sin();
        let (sin, cos) = self.turned.sin_cos();
        // A long curve: the far ones slide across more than they grow.
        let (dx, dy) = (0.0016 * (t * 0.11).cos(), 0.0010 * (t * 0.07 + 1.0).sin());
        let aspect = self.w as f32 / self.h.max(1) as f32;
        for s in &mut self.stars {
            s.z -= self.speed / FPS;
            let (x, y) = (s.x + dx * s.z, s.y + dy * s.z);
            (s.x, s.y) = (x * cos - y * sin, x * sin + y * cos);
            let out = s.z * 0.95;
            if s.z <= NEAR || s.x.abs() > out * aspect || s.y.abs() > out {
                let z = if s.z <= NEAR || s.z < FAR * 0.6 { FAR * self.dice.between(0.8, 1.0) } else { FAR };
                *s = new_star(&mut self.dice, z, aspect);
            }
        }
    }

    pub fn draw(&self, s: &mut Surface) {
        let (w, h) = (s.width as i32, s.height as i32);
        let page = s.pixels_mut();
        page.fill(0);
        let unit = h as f32 / 1080.0;
        let (cx, cy, lens) = (w as f32 / 2.0, h as f32 / 2.0, h as f32 * 0.8);
        for star in &self.stars {
            let at = |z: f32| (cx + star.x / z * lens, cy + star.y / z * lens);
            let now = at(star.z);
            // Where it was half a frame before: how long its streak is.
            let was = at(star.z + self.speed / FPS * 0.6);
            let near = 1.0 - (star.z / FAR).min(1.0);
            // Up out of the dark, never popping in.
            let light = (near * 2.2).min(1.0) * (0.45 + 0.55 * star.size.min(1.0));
            let radius = (1.25 + 1.1 * star.size / star.z.max(0.25)).min(6.0) * unit.max(0.6);
            streak(page, (w, h), was, now, radius, light, star.colour);
            if star.size > 1.1 && light > 0.3 {
                glow(page, (w, h), now, radius * 5.0, light * 0.22, star.colour);
            }
        }
    }
}

/// Adds light to a point.
fn add(page: &mut [u32], at: usize, light: f32, colour: [f32; 3]) {
    let old = page[at];
    let mix = |shift: u32, c: f32| ((old >> shift & 255) + (c * light) as u32).min(255) << shift;
    page[at] = mix(16, colour[0]) | mix(8, colour[1]) | mix(0, colour[2]);
}

/// A line with round ends and soft edges, brightest where the star is now.
fn streak(page: &mut [u32], (w, h): (i32, i32), a: (f32, f32), b: (f32, f32), r: f32, light: f32, colour: [f32; 3]) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx * dx + dy * dy;
    // One gone far past the edge needn't be drawn all the way.
    if long > (w * w) as f32 {
        return;
    }
    let edge = r + 1.0;
    let (x0, x1) = ((a.0.min(b.0) - edge).max(0.0) as i32, ((a.0.max(b.0) + edge) as i32).min(w - 1));
    let (y0, y1) = ((a.1.min(b.1) - edge).max(0.0) as i32, ((a.1.max(b.1) + edge) as i32).min(h - 1));
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
            let along = if long > 0.01 { ((px * dx + py * dy) / long).clamp(0.0, 1.0) } else { 1.0 };
            let (ox, oy) = (px - dx * along, py - dy * along);
            let off = (ox * ox + oy * oy).sqrt();
            let soft = (r + 0.5 - off).clamp(0.0, 1.0);
            if soft > 0.0 {
                add(page, (y * w + x) as usize, light * soft * (0.15 + 0.85 * along * along), colour);
            }
        }
    }
}

/// The light round a bright one.
fn glow(page: &mut [u32], (w, h): (i32, i32), at: (f32, f32), r: f32, light: f32, colour: [f32; 3]) {
    let (x0, x1) = ((at.0 - r).max(0.0) as i32, ((at.0 + r) as i32).min(w - 1));
    let (y0, y1) = ((at.1 - r).max(0.0) as i32, ((at.1 + r) as i32).min(h - 1));
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (dx, dy) = (x as f32 + 0.5 - at.0, y as f32 + 0.5 - at.1);
            let fall = 1.0 - (dx * dx + dy * dy).sqrt() / r;
            if fall > 0.0 {
                add(page, (y * w + x) as usize, light * fall * fall, colour);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_fly_past_and_come_again() {
        let mut sky = Starfield::new(640, 480, 7);
        let many = sky.stars.len();
        for _ in 0..1500 {
            sky.tick();
        }
        assert_eq!(sky.stars.len(), many);
        assert!(sky.stars.iter().all(|s| s.z > NEAR && s.z <= FAR && s.x.is_finite() && s.y.is_finite()));
        let mut s = Surface::new(640, 480);
        sky.draw(&mut s);
        let lit = s.pixels().iter().filter(|&&p| p != 0).count();
        assert!(lit > 300 && lit < 640 * 480 / 4, "a dark sky with stars in it: {lit}");
        // Any size, a sliver too.
        let sliver = Starfield::new(3, 1, 1);
        sliver.draw(&mut Surface::new(3, 1));
    }
}
