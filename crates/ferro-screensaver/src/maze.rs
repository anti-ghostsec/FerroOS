//! Creepy Maze: a walk by torchlight through a crypt that's another each
//! time, on Halloween night. Carved pumpkins light the walls, something
//! blinks in the holes between the stones, bats and ghosts go by, and the
//! biggest pumpkin of all waits at the far end.
//!
//! Every picture in it is made here from nothing, as it starts: no files,
//! nobody else's art. The processor draws it all, on a page a few times
//! smaller than the screen, so it's cheap and has the look of its time.

use crate::rain::Dice;
use ferro_gfx::Surface;
use std::f32::consts::{FRAC_PI_2, PI};

/// Rooms across and down; with the walls between them, `N` blocks.
const ROOMS: usize = 9;
const N: usize = ROOMS * 2 + 1;
/// A texture's side.
const T: usize = 64;
/// Points in a block the lamps' light is worked out for, across and down.
const L: usize = 4;
/// Frames a second (the main loop's).
const FPS: f32 = 30.0;

/// What a block of the maze is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Block {
    Open,
    Stone,
    Mossy,
    Web,
    /// A carved pumpkin alight in a niche.
    Lamp,
    /// A hole with something in it.
    Eyes,
    Coffin,
}

type Rgb = [f32; 3];

/// A picture for a wall or something standing in the way: its colours, and
/// how much each point shines by itself. No colour: seen through.
struct Picture(Vec<Option<(Rgb, f32)>>);

impl Picture {
    fn make(f: impl Fn(f32, f32) -> Option<(Rgb, f32)>) -> Self {
        Self((0..T * T).map(|i| f((i % T) as f32 + 0.5, (i / T) as f32 + 0.5)).collect())
    }

    fn at(&self, u: f32, v: f32) -> Option<(Rgb, f32)> {
        let on = |v: f32| ((v * T as f32) as usize).min(T - 1);
        self.0[on(v) * T + on(u)]
    }
}

/// Always the same number, 0 to 1, for the same place.
fn grain(x: i32, y: i32, which: i32) -> f32 {
    let mut n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263) ^ which.wrapping_mul(1_274_126_177)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xffff) as f32 / 65535.0
}

/// Soft blotches, `size` points wide, that meet at a texture's edges.
fn cloud(x: f32, y: f32, size: f32, which: i32) -> f32 {
    let round = (T as f32 / size) as i32;
    let (fx, fy) = (x / size, y / size);
    let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
    let smooth = |v: f32| v * v * (3.0 - 2.0 * v);
    let (tx, ty) = (smooth(fx - ix as f32), smooth(fy - iy as f32));
    let g = |a: i32, b: i32| grain((ix + a).rem_euclid(round), (iy + b).rem_euclid(round), which);
    let (top, low) = (g(0, 0) + (g(1, 0) - g(0, 0)) * tx, g(0, 1) + (g(1, 1) - g(0, 1)) * tx);
    top + (low - top) * ty
}

fn times(c: Rgb, by: f32) -> Rgb {
    c.map(|v| v * by)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// Old stones, uneven, with dark between them.
fn stone(x: f32, y: f32, moss: f32) -> Rgb {
    let row = (y / 16.0).floor();
    // Every other row half a stone along, and no two rows quite alike.
    let along = x + if row as i32 % 2 == 0 { 0.0 } else { 16.0 } + (cloud(y, x, 16.0, 3) - 0.5) * 2.0;
    let column = (along / 32.0).floor() as i32 % 2;
    let (sx, sy) = (along.rem_euclid(32.0), (y + (cloud(x, y, 16.0, 4) - 0.5) * 2.0).rem_euclid(16.0));
    let edge = sx.min(32.0 - sx).min(sy.min(16.0 - sy));
    let shade = 0.62 + 0.3 * grain(column, row as i32, 9) + 0.35 * (cloud(x, y, 4.0, 1) - 0.5) + 0.25 * (grain(x as i32, y as i32, 2) - 0.5);
    let mut c = times([118.0, 112.0, 126.0], shade);
    if edge < 1.4 {
        c = times(c, 0.28);
    } else if edge < 2.6 {
        // Light on the top edge, dark under the lower.
        c = times(c, if sy < 8.0 { 1.18 } else { 0.7 });
    }
    // Damp and moss, from the floor up.
    let wet = (moss * (y / T as f32).powi(2) * 1.6 + cloud(x, y, 8.0, 5) - 0.75).clamp(0.0, 1.0);
    mix(c, times([62.0, 104.0, 44.0], shade), wet * 0.85)
}

/// How far in a carved pumpkin's face a point is (1 and over: all in), and
/// the pumpkin's own skin; `(x, y)` from its middle, 1 at its edge.
fn pumpkin(x: f32, y: f32) -> Option<(Rgb, f32)> {
    let round = x * x + y * y * 1.18;
    // The stalk.
    if (-1.16..-0.8).contains(&y) && (x - (y + 0.8) * 0.35).abs() < 0.11 {
        return Some(([70.0, 92.0, 38.0], 0.0));
    }
    if round > 1.0 {
        return None;
    }
    let inside = |on: bool, a: f32| on.then_some(a);
    // Slanted eyes, a nose, and a grin with teeth in it.
    let ex = x.abs();
    let eye = inside(y > -0.46 + (0.62 - ex) * 0.42 && y < -0.08 - (ex - 0.4).abs() * 0.25 && ex > 0.17 && ex < 0.64, 1.0);
    let nose = inside(y > -0.06 && y < 0.12 && ex < (y + 0.06) * 0.6, 1.0);
    let bend = 0.24 + ex * ex * -0.42;
    let mouth_y = y - bend;
    let tooth = ((x * 4.4).rem_euclid(1.0) - 0.5).abs() < 0.2;
    let (top, low): (f32, f32) = (if tooth { 0.15 } else { 0.02 }, if tooth { 0.36 } else { 0.27 });
    let mouth = inside(ex < 0.72 && mouth_y > top - ex * 0.08 && mouth_y < low.max(top + 0.05) - ex * 0.22, 1.0);
    if eye.or(nose).or(mouth).is_some() {
        // Brightest low in the middle, where the candle is.
        let candle = 1.0 - ((x * x + (y - 0.3) * (y - 0.3)).sqrt() * 0.55).min(0.6);
        return Some(([255.0, 205.0 * candle + 20.0, 70.0 * candle], 1.0));
    }
    let rib = (x / (1.0 - y * y * 0.45).max(0.2).sqrt() * 7.5).cos().abs();
    let shade = (1.0 - round * 0.55) * (0.62 + 0.38 * rib);
    Some((times([236.0, 112.0, 22.0], shade), 0.16))
}

fn niche(x: f32, y: f32) -> bool {
    // An arch in the wall: round on top.
    let (dx, half) = ((x - 32.0).abs(), 17.0);
    dx < half && y < 54.0 && y > 27.0 - (half * half - dx * dx).max(0.0).sqrt()
}

/// The walls' pictures, in Block's order (none for Open).
fn wall(kind: Block) -> Picture {
    Picture::make(|x, y| {
        let c = stone(x, y, if kind == Block::Mossy { 1.0 } else { 0.35 });
        Some(match kind {
            Block::Web => {
                // Spun from the top corner: threads out of it, others across.
                let (dx, dy) = (x, y);
                let (far, turn) = ((dx * dx + dy * dy).sqrt(), dy.atan2(dx) / FRAC_PI_2);
                let spoke = (turn * 6.0).fract().min(1.0 - (turn * 6.0).fract()) * far * 0.26;
                let sag = ((turn * 6.0).fract() - 0.5).abs() * 2.4;
                let ring = (far - sag).rem_euclid(8.5);
                let thread = far < 52.0 && (spoke < 0.55 || (ring < 0.9 && far > 7.0));
                // And its spider, hanging.
                let (sx, sy) = (x - 44.0, y - 33.0);
                let spider = sx * sx + sy * sy * 0.7 < 9.0
                    || (sx.abs() < 7.5
                        && sx.abs() > 2.0
                        && ((sy.abs() - (7.5 - sx.abs()) * 0.5).abs() < 0.6 || (sy - sx.abs() * 0.5 - 0.5).abs() < 0.6));
                if spider {
                    (if sx.abs() < 1.2 && (sy + 1.0).abs() < 0.8 { [220.0, 30.0, 20.0] } else { [9.0, 8.0, 10.0] }, 0.0)
                } else if (sx + 0.2).abs() < 0.5 && y < 32.0 {
                    ([170.0, 170.0, 182.0], 0.0)
                } else if thread {
                    (mix(c, [205.0, 205.0, 220.0], 0.72), 0.02)
                } else {
                    (c, 0.0)
                }
            }
            Block::Lamp if niche(x, y) => match pumpkin((x - 32.0) / 14.0, (y - 41.5) / 12.5) {
                Some(p) => p,
                // The back of the niche, lit from in front of it.
                None => (times([150.0, 72.0, 22.0], 0.35 + 0.5 * (y / 54.0)), 0.35),
            },
            Block::Eyes if niche(x, y) => {
                let (ex, ey) = ((x - 32.0).abs() - 7.0, y - 32.0);
                let eye = ex * ex / 17.0 + ey * ey / 11.0;
                if eye < 1.0 && ey > -2.6 + ex * 0.42 {
                    // A slit down the middle of each.
                    (if ex.abs() < 0.9 { [20.0, 8.0, 0.0] } else { [225.0, 236.0, 60.0] }, 2.0)
                } else {
                    ([5.0, 4.0, 8.0], 0.0)
                }
            }
            Block::Coffin => {
                // Standing on its end against the wall: widest at the shoulders.
                let half = if y < 20.0 { 9.0 + (y - 4.0) * 0.5 } else { 17.0 - (y - 20.0) * 0.18 };
                let dx = (x - 32.0).abs();
                if !(4.0..62.0).contains(&y) || dx > half {
                    (c, 0.0)
                } else if dx > half - 1.6 || !(5.6..60.4).contains(&y) {
                    ([26.0, 15.0, 9.0], 0.0)
                } else if (dx < 1.6 && (14.0..42.0).contains(&y)) || (dx < 7.0 && (21.0..24.2).contains(&y)) {
                    ([196.0, 160.0, 74.0], 0.05)
                } else {
                    let plank = if (x + 3.0) % 7.0 < 0.9 { 0.5 } else { 1.0 };
                    let wood = 0.7 + 0.45 * cloud(x * 4.0 % 64.0, y, 8.0, 6);
                    (times([104.0, 62.0, 34.0], plank * wood), 0.0)
                }
            }
            _ => (c, 0.0),
        })
    })
}

/// Flagstones with earth between them.
fn floor() -> Picture {
    Picture::make(|x, y| {
        let (sx, sy) = (x.rem_euclid(32.0), y.rem_euclid(32.0));
        let edge = sx.min(32.0 - sx).min(sy.min(32.0 - sy)) + (cloud(x, y, 4.0, 11) - 0.5) * 2.4;
        let shade = 0.55 + 0.25 * grain((x / 32.0) as i32, (y / 32.0) as i32, 12) + 0.4 * (cloud(x, y, 8.0, 13) - 0.5);
        let c = times([96.0, 88.0, 92.0], shade + 0.2 * (grain(x as i32, y as i32, 14) - 0.5));
        Some((if edge < 1.6 { [30.0, 23.0, 18.0] } else { c }, 0.0))
    })
}

/// Black beams under the earth, and roots through it.
fn ceiling() -> Picture {
    Picture::make(|x, y| {
        let beam = y.rem_euclid(32.0) < 9.0;
        let shade = 0.6 + 0.6 * (cloud(if beam { x } else { x * 0.5 }, y, 8.0, 21) - 0.5) + 0.3 * (grain(x as i32, y as i32, 22) - 0.5);
        let root = (y - 20.0 - 5.0 * (x * PI / 32.0).sin()).abs() < 0.9 || (x - 40.0 - 4.0 * (y * PI / 16.0).sin()).abs() < 0.7;
        let c = if beam {
            [82.0, 54.0, 34.0]
        } else if root {
            [96.0, 76.0, 52.0]
        } else {
            [50.0, 38.0, 34.0]
        };
        Some((times(c, shade), 0.0))
    })
}

fn ghost() -> Picture {
    Picture::make(|x, y| {
        let (dx, dy) = ((x - 32.0) / 18.0, (y - 24.0) / 20.0);
        // A round head, a sheet under it with a ragged end.
        let hem = 56.0 + 4.0 * (x * 0.62).sin();
        let body = if y < 24.0 { dx * dx + dy * dy < 1.0 } else { y < hem && dx.abs() < 1.0 + 0.1 * (y * 0.25).sin() };
        if !body {
            return None;
        }
        let ex = (x - 32.0).abs() - 6.5;
        let eye = ex * ex / 11.0 + (y - 22.0) * (y - 22.0) / 26.0 < 1.0;
        let mouth = (x - 32.0) * (x - 32.0) / 12.0 + (y - 36.0) * (y - 36.0) / 40.0 < 1.0;
        let fold = 0.8 + 0.2 * (x * 0.55 + (y * 0.1).sin()).cos();
        Some(if eye || mouth { ([8.0, 10.0, 26.0], 0.4) } else { (times([176.0, 206.0, 232.0], fold * (1.0 - dx.abs() * 0.3)), 0.42) })
    })
}

/// A bat, wings up or down.
fn bat(up: bool) -> Picture {
    Picture::make(move |x, y| {
        let dx = (x - 32.0).abs() / 30.0;
        let y = (y - 32.0) / 30.0;
        let lift = if up { -0.45 } else { 0.32 };
        let top = lift * (dx * 2.6).min(1.0) - 0.05 + dx * dx * 0.2;
        // Scalloped behind.
        let low = top + 0.42 * (1.0 - dx) + 0.09 * (dx * 9.5).sin().abs();
        let body = dx * dx * 60.0 + y * y * 14.0 < 1.0;
        let ear = y > -0.42 && y < -0.2 && (dx - 0.07).abs() < (y + 0.42) * 0.25;
        if (dx - 0.045).abs() < 0.02 && (y + 0.12).abs() < 0.03 {
            Some(([255.0, 60.0, 30.0], 1.0))
        } else if body || ear || (dx < 1.0 && y > top && y < low) {
            Some((if body || ear { [34.0, 26.0, 36.0] } else { [52.0, 38.0, 52.0] }, 0.06))
        } else {
            None
        }
    })
}

/// A heap of skulls in a corner.
fn skulls() -> Picture {
    Picture::make(|x, y| {
        for (cx, cy) in [(32.0, 34.0), (21.0, 52.0), (43.0, 52.0)] {
            let (dx, dy) = ((x - cx) / 10.5, (y - cy) / 10.0);
            let jaw = dx.abs() < 0.55 && (0.5..1.12).contains(&dy);
            if dx * dx + dy * dy < 1.0 || jaw {
                let ex = dx.abs() - 0.42;
                let hole = ex * ex / 0.06 + (dy - 0.12) * (dy - 0.12) / 0.075 < 1.0 || (dx.abs() < 0.13 && (0.42..0.62).contains(&dy));
                let gap = jaw && dy > 0.78 && (dx * 9.0).rem_euclid(2.0) < 0.5;
                let shade = 1.0 - 0.45 * (dx * dx + dy * dy).min(1.0) + 0.14 * (grain(x as i32, y as i32, 31) - 0.5);
                return Some((if hole || gap { [18.0, 13.0, 11.0] } else { times([206.0, 196.0, 164.0], shade) }, 0.0));
            }
        }
        None
    })
}

/// Pumpkins standing about, and the one at the end.
fn lantern() -> Picture {
    Picture::make(|x, y| pumpkin((x - 32.0) / 30.0, (y - 36.0) / 27.0))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pumpkin,
    Skulls,
    Ghost,
    Bat,
    End,
}

struct Thing {
    kind: Kind,
    x: f32,
    y: f32,
    /// Where it's going, for those that move, and where in its bobbing it is.
    to: (usize, usize),
    phase: f32,
}

struct Pictures {
    walls: Vec<Picture>,
    floor: Picture,
    ceiling: Picture,
    pumpkin: Picture,
    skulls: Picture,
    ghost: Picture,
    bats: [Picture; 2],
}

/// One maze, and the way through it.
struct Level {
    blocks: Vec<Block>,
    /// The lamps' light, L by L points to a block.
    light: Vec<f32>,
    things: Vec<Thing>,
    end: (usize, usize),
}

pub struct Maze {
    pictures: Pictures,
    level: Level,
    dice: Dice,
    time: f32,
    /// The block it's in, the way it came in and the way it goes out
    /// (0 east, 1 south, 2 west, 3 north), and how far through.
    at: (usize, usize),
    came: usize,
    goes: usize,
    through: f32,
    /// 1: as bright as it is; 0: dark. Between two mazes.
    fade: f32,
    done: bool,
    /// The torch, now.
    flame: f32,
    page: Vec<u32>,
    depth: Vec<f32>,
}

const WAYS: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

fn step((x, y): (usize, usize), way: usize) -> (usize, usize) {
    ((x as i32 + WAYS[way].0) as usize, (y as i32 + WAYS[way].1) as usize)
}

impl Level {
    fn new(dice: &mut Dice) -> Self {
        let mut blocks = vec![Block::Stone; N * N];
        // Dug from room to room until every one's been in; back to the last
        // with a way on when there's none.
        let mut trail = vec![(1usize, 1usize)];
        blocks[N + 1] = Block::Open;
        let mut end = ((1, 1), 0);
        while let Some(&(x, y)) = trail.last() {
            let ways: Vec<usize> = (0..4)
                .filter(|&w| {
                    let (nx, ny) = (x as i32 + WAYS[w].0 * 2, y as i32 + WAYS[w].1 * 2);
                    (1..N as i32 - 1).contains(&nx) && (1..N as i32 - 1).contains(&ny) && blocks[ny as usize * N + nx as usize] != Block::Open
                })
                .collect();
            if ways.is_empty() {
                // The deepest end of all is where it ends.
                if trail.len() > end.1 {
                    end = ((x, y), trail.len());
                }
                trail.pop();
                continue;
            }
            let way = ways[dice.next() as usize % ways.len()];
            let between = step((x, y), way);
            let next = step(between, way);
            for b in [between, next] {
                blocks[b.1 * N + b.0] = Block::Open;
            }
            trail.push(next);
        }
        let mut level = Self { blocks, light: Vec::new(), things: Vec::new(), end: end.0 };
        for block in level.blocks.iter_mut() {
            if *block != Block::Open {
                *block = match dice.next() % 24 {
                    0..=2 => Block::Lamp,
                    3 | 4 => Block::Eyes,
                    5 | 6 => Block::Web,
                    7 => Block::Coffin,
                    8..=13 => Block::Mossy,
                    _ => Block::Stone,
                };
            }
        }
        let open: Vec<(usize, usize)> = (0..N * N).map(|i| (i % N, i / N)).filter(|&p| level.open(p) && p != level.end && p.0 + p.1 > 4).collect();
        let mut put = |kind, many: usize, dice: &mut Dice| {
            for _ in 0..many {
                let (x, y) = open[dice.next() as usize % open.len()];
                // Standing ones out of the way, against a wall.
                let aside = if matches!(kind, Kind::Pumpkin | Kind::Skulls) { 0.31 } else { 0.0 };
                let side = |blocked: (bool, bool)| {
                    if blocked.0 {
                        -aside
                    } else if blocked.1 {
                        aside
                    } else {
                        0.0
                    }
                };
                let wall = |w: usize| {
                    level.blocks[{
                        let (a, b) = step((x, y), w);
                        b * N + a
                    }] != Block::Open
                };
                level.things.push(Thing {
                    kind,
                    x: x as f32 + 0.5 + side((wall(2), wall(0))),
                    y: y as f32 + 0.5 + side((wall(3), wall(1))),
                    to: (x, y),
                    phase: dice.between(0.0, 6.0),
                });
            }
        };
        put(Kind::Pumpkin, 9, dice);
        put(Kind::Skulls, 7, dice);
        put(Kind::Ghost, 5, dice);
        put(Kind::Bat, 8, dice);
        let (x, y) = level.end;
        level.things.push(Thing { kind: Kind::End, x: x as f32 + 0.5, y: y as f32 + 0.5, to: level.end, phase: 0.0 });
        level.light_up();
        level
    }

    fn open(&self, (x, y): (usize, usize)) -> bool {
        self.blocks[y * N + x] == Block::Open
    }

    fn block(&self, x: f32, y: f32) -> Block {
        let on = |v: f32| (v.max(0.0) as usize).min(N - 1);
        self.blocks[on(y) * N + on(x)]
    }

    /// How much of the lamps' light reaches each point.
    fn light_up(&mut self) {
        let mut lamps: Vec<(f32, f32, f32)> = self
            .things
            .iter()
            .filter_map(|t| match t.kind {
                Kind::Pumpkin => Some((t.x, t.y, 0.7)),
                Kind::End => Some((t.x, t.y, 2.4)),
                _ => None,
            })
            .collect();
        for y in 1..N - 1 {
            for x in 1..N - 1 {
                if self.blocks[y * N + x] == Block::Lamp {
                    // Out of each side that's open.
                    for (w, way) in WAYS.iter().enumerate() {
                        if self.open(step((x, y), w)) {
                            lamps.push((x as f32 + 0.5 + way.0 as f32 * 0.6, y as f32 + 0.5 + way.1 as f32 * 0.6, 0.9));
                        }
                    }
                }
            }
        }
        let side = N * L;
        self.light = (0..side * side)
            .map(|i| {
                let (x, y) = (((i % side) as f32 + 0.5) / L as f32, ((i / side) as f32 + 0.5) / L as f32);
                let one = |&(lx, ly, bright): &(f32, f32, f32)| {
                    let far = (lx - x).powi(2) + (ly - y).powi(2);
                    if far > 16.0 || !self.sees((lx, ly), (x, y)) {
                        0.0
                    } else {
                        bright / (1.0 + 5.0 * far) * (1.0 - far / 16.0)
                    }
                };
                lamps.iter().map(one).sum()
            })
            .collect();
    }

    /// Whether nothing's in between (the block it ends in may be a wall).
    fn sees(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        let last = (b.0 as i32, b.1 as i32);
        (1..12).map(|k| k as f32 / 12.0).all(|t| {
            let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            (p.0 as i32, p.1 as i32) == last || self.block(p.0, p.1) == Block::Open
        })
    }

    fn lit(&self, x: f32, y: f32) -> f32 {
        // Between the points round it.
        let side = N * L;
        let (fx, fy) = ((x * L as f32 - 0.5).max(0.0), (y * L as f32 - 0.5).max(0.0));
        let (ix, iy) = ((fx as usize).min(side - 2), (fy as usize).min(side - 2));
        let (tx, ty) = (fx - ix as f32, fy - iy as f32);
        let g = |a: usize, b: usize| self.light[(iy + b) * side + ix + a];
        let (top, low) = (g(0, 0) + (g(1, 0) - g(0, 0)) * tx, g(0, 1) + (g(1, 1) - g(0, 1)) * tx);
        top + (low - top) * ty
    }
}

impl Maze {
    pub fn new(seed: u32) -> Self {
        let mut dice = Dice::new(seed);
        let level = Level::new(&mut dice);
        let walls = [Block::Stone, Block::Mossy, Block::Web, Block::Lamp, Block::Eyes, Block::Coffin].into_iter().map(wall).collect();
        let pictures = Pictures {
            walls,
            floor: floor(),
            ceiling: ceiling(),
            pumpkin: lantern(),
            skulls: skulls(),
            ghost: ghost(),
            bats: [bat(true), bat(false)],
        };
        let mut maze = Self {
            pictures,
            level,
            dice,
            time: 0.0,
            at: (1, 1),
            came: 0,
            goes: 0,
            through: 0.5,
            fade: 0.0,
            done: false,
            flame: 1.0,
            page: Vec::new(),
            depth: Vec::new(),
        };
        maze.start();
        maze
    }

    /// At the first room, facing the way out of it.
    fn start(&mut self) {
        self.at = (1, 1);
        self.goes = (0..4).find(|&w| self.level.open(step((1, 1), w))).unwrap_or(0);
        (self.came, self.through, self.fade, self.done) = (self.goes, 0.5, 0.0, false);
    }

    /// A hand along the left wall: that finds every end in time.
    fn choose(&self) -> usize {
        [3, 0, 1, 2].into_iter().map(|turn| (self.came + turn) % 4).find(|&w| self.level.open(step(self.at, w))).unwrap_or(self.came)
    }

    pub fn tick(&mut self) {
        let dt = 1.0 / FPS;
        self.time += dt;
        let t = self.time;
        // The torch: never still, and once in a while nearly out.
        let gust = ((t * 0.37).sin() * (t * 0.113 + 2.0).sin() - 0.86).max(0.0) * 6.0;
        self.flame = (0.93 + 0.05 * (t * 11.3).sin() + 0.05 * (t * 17.9 + 1.0).sin() - gust).clamp(0.16, 1.05);

        if self.done {
            self.fade -= dt / 1.6;
            if self.fade <= 0.0 {
                self.level = Level::new(&mut self.dice);
                self.start();
            }
        } else {
            self.fade = (self.fade + dt / 1.6).min(1.0);
        }

        // On through the block: longer round a corner, longest back again.
        let takes = |m: &Self| [0.62, 0.9, 2.3, 0.9][(m.goes + 4 - m.came) % 4];
        let long = takes(self);
        let slow = if self.done { 0.45 } else { 1.0 };
        self.through += dt * slow / long;
        if !self.done && self.at == self.level.end && self.through > 0.02 {
            self.done = true;
        }
        if self.through >= 1.0 && !self.done {
            let over = (self.through - 1.0) * long;
            self.at = step(self.at, self.goes);
            self.came = self.goes;
            self.goes = self.choose();
            self.through = over / takes(self);
        }
        self.through = self.through.min(1.0);

        for i in 0..self.level.things.len() {
            let pace = match self.level.things[i].kind {
                Kind::Ghost => 0.55,
                Kind::Bat => 1.9,
                _ => continue,
            };
            let (to, x, y) = {
                let th = &self.level.things[i];
                (th.to, th.x, th.y)
            };
            let (dx, dy) = (to.0 as f32 + 0.5 - x, to.1 as f32 + 0.5 - y);
            let far = (dx * dx + dy * dy).sqrt();
            if far < pace * dt * 1.5 {
                // Anywhere next to here that's open.
                let ways: Vec<usize> = (0..4).filter(|&w| self.level.open(step(to, w))).collect();
                if !ways.is_empty() {
                    self.level.things[i].to = step(to, ways[self.dice.next() as usize % ways.len()]);
                }
            } else {
                let th = &mut self.level.things[i];
                th.x += dx / far * pace * dt;
                th.y += dy / far * pace * dt;
            }
        }
    }

    /// Where the eye is, and the way it looks.
    fn eye(&self) -> (f32, f32, f32) {
        let (cx, cy) = (self.at.0 as f32 + 0.5, self.at.1 as f32 + 0.5);
        let heading = |w: usize| w as f32 * FRAC_PI_2;
        let (inx, iny) = (WAYS[self.came].0 as f32, WAYS[self.came].1 as f32);
        let (outx, outy) = (WAYS[self.goes].0 as f32, WAYS[self.goes].1 as f32);
        let t = self.through;
        match (self.goes + 4 - self.came) % 4 {
            0 => (cx + inx * (t - 0.5), cy + iny * (t - 0.5), heading(self.came)),
            2 => {
                // To the middle, round, and back.
                let (walk, turned) = if t < 0.22 {
                    (t / 0.22 - 1.0, 0.0)
                } else if t < 0.78 {
                    let s = (t - 0.22) / 0.56;
                    (0.0, s * s * (3.0 - 2.0 * s))
                } else {
                    (-(t - 0.78) / 0.22, 1.0)
                };
                (cx + inx * walk * 0.5, cy + iny * walk * 0.5, heading(self.came) + PI * turned)
            }
            turn => {
                // A quarter of a circle round the corner.
                let way = if turn == 1 { 1.0 } else { -1.0 };
                let a = t * FRAC_PI_2;
                let (px, py) = (cx + (outx - inx) * 0.5, cy + (outy - iny) * 0.5);
                (px - outx * 0.5 * a.cos() + inx * 0.5 * a.sin(), py - outy * 0.5 * a.cos() + iny * 0.5 * a.sin(), heading(self.came) + way * a)
            }
        }
    }

    pub fn draw(&mut self, s: &mut Surface) {
        let (sw, sh) = (s.width, s.height);
        if sw == 0 || sh == 0 {
            return;
        }
        // The page: at most 300 high, each point some of the screen's.
        let big = sh.div_ceil(300).max(1);
        let (w, h) = (sw.div_ceil(big), sh.div_ceil(big));
        self.page.resize(w * h, 0);
        self.depth.resize(w, 0.0);
        self.render(w, h);
        let page = &self.page;
        for (y, line) in s.pixels_mut().chunks_exact_mut(sw).enumerate() {
            let from = &page[y / big * w..][..w];
            for (px, c) in line.chunks_mut(big).zip(from) {
                px.fill(*c);
            }
        }
    }

    fn render(&mut self, w: usize, h: usize) {
        let (ex, ey, turn) = self.eye();
        let (lx, ly) = (turn.cos(), turn.sin());
        // Across the page: a little over 70 degrees on a wide screen.
        let half = (w as f32 / h as f32 * 0.46).min(1.3);
        let (px, py) = (-ly * half, lx * half);
        let bob = (self.time * 5.2).sin() * h as f32 * 0.006;
        let middle = h as f32 * 0.5 + bob;
        // A wall one block away is this high.
        let tall = w as f32 / (2.0 * half);
        let (flame, fade, level) = (self.flame, self.fade * self.fade, &self.level);
        // The torch in the hand, the lamps, and a little moonlight from
        // nowhere, so the dark is blue and not nothing.
        let shine = |c: Rgb, own: f32, far: f32, lamps: f32| -> u32 {
            let torch = 1.25 * flame / (1.0 + 0.42 * far * far);
            let deep = 1.0 / (1.0 + 0.06 * far * far);
            let light = [torch + lamps * 1.5 + 0.05, torch * 0.76 + lamps * 0.72 + 0.045, torch * 0.46 + lamps * 0.2 + 0.085];
            let mut out = 0;
            for i in 0..3 {
                let v = c[i] * (light[i] * (1.0 - own.min(1.0)) + own.min(1.0)) * deep * fade;
                out = out << 8 | (v.clamp(0.0, 255.0) as u32);
            }
            out
        };

        // The floor and the ceiling, a line at a time.
        for y in 0..h {
            let off = y as f32 + 0.5 - middle;
            let row = &mut self.page[y * w..(y + 1) * w];
            let far = tall * 0.5 / off.abs().max(0.5);
            if far > 14.0 {
                row.fill(0);
                continue;
            }
            let picture = if off > 0.0 { &self.pictures.floor } else { &self.pictures.ceiling };
            let (mut x, mut z) = (ex + (lx - px) * far, ey + (ly - py) * far);
            let (dx, dz) = (px * 2.0 * far / w as f32, py * 2.0 * far / w as f32);
            // The lamps are low: less of their light gets up there.
            let up = if off > 0.0 { 1.0 } else { 0.55 };
            for p in row {
                if let Some((c, own)) = picture.at(x.rem_euclid(1.0), z.rem_euclid(1.0)) {
                    let lamps = if x > 0.0 && z > 0.0 && x < N as f32 && z < N as f32 { level.lit(x, z) * up } else { 0.0 };
                    *p = shine(c, own, far, lamps);
                }
                x += dx;
                z += dz;
            }
        }

        // The walls, a column at a time: along the ray from block to block.
        for x in 0..w {
            let across = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
            let (rx, ry) = (lx + px * across, ly + py * across);
            let (mut bx, mut by) = (ex as i32, ey as i32);
            let each = (1.0 / rx.abs().max(1e-6), 1.0 / ry.abs().max(1e-6));
            let first = |e: f32, b: i32, r: f32, each: f32| if r < 0.0 { (e - b as f32) * each } else { (b as f32 + 1.0 - e) * each };
            let mut next = (first(ex, bx, rx, each.0), first(ey, by, ry, each.1));
            let (mut far, mut upright) = (0.0, false);
            let mut kind = Block::Stone;
            while (0..N as i32).contains(&bx) && (0..N as i32).contains(&by) {
                kind = level.blocks[by as usize * N + bx as usize];
                if kind != Block::Open {
                    break;
                }
                upright = next.0 < next.1;
                if upright {
                    far = next.0;
                    next.0 += each.0;
                    bx += rx.signum() as i32;
                } else {
                    far = next.1;
                    next.1 += each.1;
                    by += ry.signum() as i32;
                }
            }
            let far = far.max(0.02);
            self.depth[x] = far;
            let (hx, hy) = (ex + rx * far, ey + ry * far);
            let mut u = if upright { hy } else { hx }.rem_euclid(1.0);
            // The same way round from either side.
            if (upright && rx < 0.0) || (!upright && ry > 0.0) {
                u = 1.0 - u;
            }
            let picture = &self.pictures.walls[(kind as usize).max(1) - 1];
            // Something in the hole: shut now and then, and not all at once.
            let asleep = kind == Block::Eyes && {
                let own = grain(bx, by, 77) * 9.0;
                let t = (self.time + own) % (4.0 + own * 0.4);
                t < 0.16 || (0.34..0.46).contains(&t) || t > 3.4 + own * 0.3
            };
            // Lit as the air just in front of it is.
            let lamps = level.lit(hx - rx * 0.06, hy - ry * 0.06) * if upright { 1.0 } else { 0.86 };
            let high = tall / far;
            let top = middle - high / 2.0;
            let (y0, y1) = (top.max(0.0) as usize, ((top + high).max(0.0) as usize).min(h));
            for y in y0..y1 {
                let v = ((y as f32 + 0.5 - top) / high).clamp(0.0, 0.999);
                if let Some((c, own)) = picture.at(u, v) {
                    let (c, own) = if own > 1.5 && asleep { ([5.0, 4.0, 8.0], 0.0) } else { (c, own) };
                    // A candle's never still either.
                    let own = if kind == Block::Lamp { own * (0.86 + 0.14 * flame) } else { own };
                    self.page[y * w + x] = shine(c, own, far * if own > 0.5 { 0.5 } else { 1.0 }, lamps);
                }
            }
        }

        // What stands or flies about, the farthest first.
        let mut seen: Vec<(f32, f32, &Thing)> = level
            .things
            .iter()
            .filter_map(|t| {
                let (dx, dy) = (t.x - ex, t.y - ey);
                let far = dx * lx + dy * ly;
                let side = (-dx * ly + dy * lx) / half;
                (far > 0.16 && far < 13.0 && side.abs() < far + 1.0).then_some((far, side, t))
            })
            .collect();
        seen.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (far, side, t) in seen {
            let beat = self.time + t.phase;
            // How big, and how high above the floor its foot is.
            let (picture, size, lift, solid) = match t.kind {
                Kind::Pumpkin => (&self.pictures.pumpkin, 0.34, 0.0, 1.0),
                Kind::End => (&self.pictures.pumpkin, 0.8, 0.02 + 0.03 * (beat * 1.7).sin(), 1.0),
                Kind::Skulls => (&self.pictures.skulls, 0.38, -0.02, 1.0),
                Kind::Ghost => (&self.pictures.ghost, 0.66, 0.17 + 0.05 * (beat * 1.3).sin(), 0.5 + 0.16 * (beat * 0.9).sin()),
                Kind::Bat => (&self.pictures.bats[usize::from((beat * 9.0) as i32 % 2 == 0)], 0.36, 0.55 + 0.1 * (beat * 2.3).sin(), 1.0),
            };
            // One walked into thins out and is gone, instead of a wall of it.
            let solid = solid * ((far - 0.2) / 0.5).clamp(0.0, 1.0);
            let high = tall / far * size;
            let foot = middle + tall / far * (0.5 - lift);
            let left = (side / far + 1.0) * 0.5 * w as f32 - high / 2.0;
            let lamps = level.lit(t.x, t.y);
            let (x0, x1) = (left.max(0.0) as usize, ((left + high).max(0.0) as usize).min(w));
            let (y0, y1) = ((foot - high).max(0.0) as usize, (foot.max(0.0) as usize).min(h));
            for x in x0..x1 {
                if self.depth[x] < far {
                    continue;
                }
                let u = ((x as f32 + 0.5 - left) / high).clamp(0.0, 0.999);
                for y in y0..y1 {
                    let v = ((y as f32 + 0.5 - (foot - high)) / high).clamp(0.0, 0.999);
                    let Some((c, own)) = picture.at(u, v) else { continue };
                    let c = shine(c, own, far * if own > 0.5 { 0.5 } else { 1.0 }, lamps);
                    let p = &mut self.page[y * w + x];
                    *p = if solid > 0.99 { c } else { blend(*p, c, (solid * 256.0) as u32) };
                }
            }
        }
    }
}

/// `t` (of 256) of `b` over `a`.
fn blend(a: u32, b: u32, t: u32) -> u32 {
    let part = |shift: u32| ((a >> shift & 255) * (256 - t) + (b >> shift & 255) * t) >> 8;
    part(16) << 16 | part(8) << 8 | part(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_maze_has_a_way_to_its_end() {
        for seed in 1..60 {
            let mut maze = Maze::new(seed);
            let level = &maze.level;
            assert!((0..N).all(|i| [(i, 0), (i, N - 1), (0, i), (N - 1, i)].iter().all(|&p| !level.open(p))), "walled in");
            assert!(level.end != (1, 1) && level.open(level.end));
            assert_eq!((0..ROOMS * ROOMS).filter(|i| level.open((i % ROOMS * 2 + 1, i / ROOMS * 2 + 1))).count(), ROOMS * ROOMS);
            // The walk gets there, never through a wall.
            let mut ticks = 0;
            while !maze.done {
                maze.tick();
                let (x, y, _) = maze.eye();
                assert_eq!(maze.level.block(x, y), Block::Open, "seed {seed}: in a wall at {x},{y}");
                ticks += 1;
                assert!(ticks < 60 * 30 * 8, "seed {seed}: lost");
            }
        }
    }

    #[test]
    fn it_moves_smoothly_and_starts_again() {
        let mut maze = Maze::new(5);
        let (mut was, mut ends) = (maze.eye(), 0);
        for _ in 0..30 * 60 * 9 {
            let before = maze.done;
            maze.tick();
            let now = maze.eye();
            if before && !maze.done {
                ends += 1;
            } else {
                let turn = (now.2 - was.2).rem_euclid(2.0 * PI);
                let turn = turn.min(2.0 * PI - turn);
                assert!((now.0 - was.0).hypot(now.1 - was.1) < 0.1 && turn < 0.16, "a jump: {was:?} to {now:?}");
            }
            was = now;
        }
        assert!(ends > 0, "another maze after the end");
    }

    #[test]
    fn it_draws_at_any_size() {
        let mut maze = Maze::new(11);
        for _ in 0..90 {
            maze.tick();
        }
        for (w, h) in [(1, 1), (172, 95), (640, 480), (1023, 767), (3440, 1440)] {
            let mut s = Surface::new(w, h);
            maze.draw(&mut s);
            assert!(w < 100 || s.pixels().iter().filter(|&&p| p != 0).count() > w * h / 3, "{w}x{h}: all dark");
        }
    }

    /// `FERRO_SAVER_PICTURES=folder cargo test -p ferro-screensaver pictures -- --ignored`
    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures() {
        let Some(dir) = std::env::var_os("FERRO_SAVER_PICTURES").map(std::path::PathBuf::from) else { return };
        let save = |name: String, s: &Surface| {
            let mut out = format!("P6\n{} {}\n255\n", s.width, s.height).into_bytes();
            out.extend(s.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(dir.join(name), out).unwrap();
        };
        let mut s = Surface::new(1280, 720);
        let mut maze = Maze::new(std::env::var("FERRO_SAVER_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(3));
        for i in 0..12 {
            for _ in 0..70 {
                maze.tick();
            }
            maze.draw(&mut s);
            save(format!("maze-{i:02}.ppm"), &s);
        }
        while !maze.done {
            maze.tick();
        }
        maze.draw(&mut s);
        save("maze-end.ppm".into(), &s);
        let mut sky = crate::stars::Starfield::new(1280, 720, 9);
        for i in 0..4 {
            for _ in 0..if i == 0 { 300 } else { 60 } {
                sky.tick();
            }
            sky.draw(&mut s);
            save(format!("stars-{i}.ppm"), &s);
        }
        let start = std::time::Instant::now();
        let mut s = Surface::new(1920, 1080);
        for _ in 0..60 {
            maze.draw(&mut s);
        }
        eprintln!("maze: {:?} a frame at 1920x1080", start.elapsed() / 60);
        let sky = crate::stars::Starfield::new(1920, 1080, 9);
        let start = std::time::Instant::now();
        for _ in 0..60 {
            sky.draw(&mut s);
        }
        eprintln!("stars: {:?} a frame at 1920x1080", start.elapsed() / 60);
    }
}
