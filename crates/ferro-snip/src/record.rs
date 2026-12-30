//! Records a box of the screen until Stop, Esc, or it gets too big.
//!
//! It's all in memory: nothing goes to disk unless it's then saved. A thin
//! red line goes round the box, and a bar with the time and Stop beside it,
//! both outside what's recorded where there's room.

use crate::webp::Animation;
use ferro_gfx::{color, text_width, Bevel, Rect, Surface, GLYPH_H};
use ferro_ui::{button, Res};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// How often the screen's looked at, at most.
const EVERY: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(10 * 60);
/// The most it may take of memory, however much is free.
const BIGGEST: u64 = 150 << 20;
const BAR_W: i32 = 330;
const BAR_H: i32 = 32;
const STOP: Rect = Rect::new(BAR_W - 74, 4, 68, BAR_H - 8);
const LINE: i32 = 2;
const ESC: Keycode = 9;

/// Where the bar goes: under the box, else over it, else beside it; on it
/// only if there's no room anywhere.
fn bar_place(area: Rect, sw: i32, sh: i32) -> Rect {
    let gap = LINE + 4;
    let x = (area.x + (area.w - BAR_W) / 2).clamp(0, (sw - BAR_W).max(0));
    let y = (area.y + area.h - BAR_H).clamp(0, (sh - BAR_H).max(0));
    let at = |x, y| Rect::new(x, y, BAR_W, BAR_H);
    [at(x, area.bottom() + gap), at(x, area.y - gap - BAR_H), at(area.right() + gap, y), at(area.x - gap - BAR_W, y)]
        .into_iter()
        .find(|r| r.x >= 0 && r.y >= 0 && r.right() <= sw && r.bottom() <= sh)
        .unwrap_or(at((area.right() - BAR_W - 8).max(0), (area.bottom() - BAR_H - 8).max(0)))
}

/// The four sides of the line round the box, those on the screen.
fn outline(a: Rect, sw: i32, sh: i32) -> Vec<Rect> {
    let screen = Rect::new(0, 0, sw, sh);
    let (w, h) = (a.w + 2 * LINE, a.h);
    [
        Rect::new(a.x - LINE, a.y - LINE, w, LINE),
        Rect::new(a.x - LINE, a.bottom(), w, LINE),
        Rect::new(a.x - LINE, a.y, LINE, h),
        Rect::new(a.right(), a.y, LINE, h),
    ]
    .into_iter()
    .map(|r| r.intersect(&screen))
    .filter(|r| r.w > 0 && r.h > 0)
    .collect()
}

/// How big it may get: a quarter of the memory free now.
fn most(meminfo: &str) -> usize {
    let free = meminfo.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.split_whitespace().next()?.parse::<u64>().ok());
    free.map_or(BIGGEST / 4, |kb| (kb * 1024 / 4).min(BIGGEST)) as usize
}

/// `2:05  1.4 MB`
fn progress(seconds: u64, bytes: usize) -> String {
    let tenths = bytes * 10 / (1 << 20);
    format!("{}:{:02}  {}.{} MB", seconds / 60, seconds % 60, tenths / 10, tenths % 10)
}

fn bar(text: &str) -> Surface<'static> {
    let mut s = Surface::new(BAR_W as usize, BAR_H as usize);
    let r = Rect::new(0, 0, BAR_W, BAR_H);
    s.fill(r, color::FACE);
    s.bevel(r, Bevel::Raised);
    s.fill(Rect::new(12, (BAR_H - 8) / 2, 8, 8), color::RED);
    let y = (BAR_H - GLYPH_H) / 2;
    s.text(28, y, "Recording", color::BLACK);
    s.text(28 + text_width("Recording  "), y, text, color::BLACK);
    button(&mut s, STOP, "Stop", true);
    s
}

/// The mouse pointer drawn onto `px`, as it was on the screen.
fn draw_pointer(px: &mut [u32], area: Rect, at: (i32, i32), (w, h): (i32, i32), image: &[u32]) {
    let whole = Rect::new(at.0, at.1, w, h);
    let seen = whole.intersect(&area);
    for y in seen.y..seen.bottom() {
        for x in seen.x..seen.right() {
            let Some(&c) = image.get(((y - at.1) * w + x - at.0) as usize) else { return };
            let to = &mut px[((y - area.y) * area.w + x - area.x) as usize];
            let left = 255 - (c >> 24);
            // The pointer's colours come with how solid they are already in.
            *to = [16, 8, 0].iter().fold(0, |out, s| out | ((c >> s & 0xff) + (*to >> s & 0xff) * left / 255).min(255) << s);
        }
    }
}

struct Recorder<'a> {
    conn: &'a RustConnection,
    root: Window,
    area: Rect,
    pointer: bool,
}

impl Recorder<'_> {
    fn look(&self) -> Res<Vec<u32>> {
        let a = self.area;
        let img = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, a.x as i16, a.y as i16, a.w as u16, a.h as u16, !0)?;
        let cursor = if self.pointer { Some(self.conn.xfixes_get_cursor_image()?) } else { None };
        let mut px: Vec<u32> = img.reply()?.data.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes([c[0], c[1], c[2], 0])).collect();
        if px.len() != (a.w * a.h) as usize {
            return Err("the screen isn't 32 bits a pixel".into());
        }
        if let Some(c) = cursor.and_then(|c| c.reply().ok()) {
            let at = (i32::from(c.x) - i32::from(c.xhot), i32::from(c.y) - i32::from(c.yhot));
            draw_pointer(&mut px, a, at, (i32::from(c.width), i32::from(c.height)), &c.cursor_image);
        }
        Ok(px)
    }
}

/// Whether a window that covers the whole screen came up: the lock screen,
/// the screen saver. Those aren't recorded.
fn covers_all(conn: &RustConnection, e: &MapNotifyEvent, sw: i32, sh: i32) -> bool {
    e.override_redirect
        && conn.get_geometry(e.window).ok().and_then(|c| c.reply().ok()).is_some_and(|g| i32::from(g.width) >= sw && i32::from(g.height) >= sh)
}

/// Records `area`. The file, and why it stopped if it wasn't asked to.
pub fn record(conn: &RustConnection, screen: &Screen, area: Rect) -> Res<(Vec<u8>, Option<&'static str>)> {
    let root = screen.root;
    let (sw, sh) = (i32::from(screen.width_in_pixels), i32::from(screen.height_in_pixels));
    let window = |r: Rect, back: u32, events: EventMask| -> Res<Window> {
        let win = conn.generate_id()?;
        let look = CreateWindowAux::new().override_redirect(1).background_pixel(back).event_mask(events);
        let (w, h) = (r.w as u16, r.h as u16);
        conn.create_window(screen.root_depth, win, root, r.x as i16, r.y as i16, w, h, 0, WindowClass::INPUT_OUTPUT, screen.root_visual, &look)?;
        conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"ferro-snip\0ferro-snip\0")?;
        conn.map_window(win)?;
        Ok(win)
    };
    ferro_ui::watch_stacking(conn, root)?;
    let mut mine = Vec::new();
    for r in outline(area, sw, sh) {
        mine.push(window(r, color::RED, EventMask::NO_EVENT)?);
    }
    let bar_win = window(bar_place(area, sw, sh), color::FACE, EventMask::EXPOSURE | EventMask::BUTTON_PRESS)?;
    mine.push(bar_win);
    let gc = conn.generate_id()?;
    conn.create_gc(gc, bar_win, &CreateGCAux::new())?;
    // Esc, whichever window has the keyboard; with Caps Lock and Num Lock
    // on too. If another program has it already, there's still Stop.
    let locks = [ModMask::from(0u16), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2];
    for m in locks {
        let _ = conn.grab_key(true, root, m, ESC, GrabMode::ASYNC, GrabMode::ASYNC)?.check();
    }
    let pointer = conn.xfixes_query_version(4, 0).ok().and_then(|c| c.reply().ok()).is_some();
    let recorder = Recorder { conn, root, area, pointer };
    let most = most(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());

    // What the box was dragged over is drawn again first.
    conn.flush()?;
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    let now = || started.elapsed().as_millis() as u64;
    let mut film = Animation::new(area.w, area.h);
    film.frame(recorder.look()?, 0)?;
    let (mut next, mut raised) = (started + EVERY, started);
    let (mut text, mut covered) = (String::new(), false);
    let why = 'recording: loop {
        while let Some(event) = conn.poll_for_event()? {
            match event {
                Event::KeyPress(k) if k.detail == ESC => break 'recording None,
                Event::ButtonPress(b) if b.event == bar_win && b.detail == 1 && STOP.contains(b.event_x.into(), b.event_y.into()) => {
                    break 'recording None;
                }
                Event::Expose(e) if e.window == bar_win => text.clear(),
                Event::MapNotify(e) if !mine.contains(&e.window) => {
                    if covers_all(conn, &e, sw, sh) {
                        break 'recording Some("It stopped when something covered the whole screen.");
                    }
                    covered = true;
                }
                e if ferro_ui::screen_resized(&e, root).is_some() => {
                    break 'recording Some("It stopped when the screen changed its size.");
                }
                Event::ConfigureNotify(e) if !mine.contains(&e.window) => covered = true,
                _ => {}
            }
        }
        if started.elapsed() >= LONGEST {
            break Some("It stopped by itself: ten minutes is the longest.");
        }
        if film.size() >= most {
            break Some("It stopped by itself: it was getting too big for memory.");
        }
        // Not at once each time: another program may want to be on top too.
        if covered && raised.elapsed() >= Duration::from_millis(500) {
            for w in &mine {
                ferro_ui::raise(conn, *w)?;
            }
            (covered, raised) = (false, Instant::now());
        }
        let shown = progress(started.elapsed().as_secs(), film.size());
        if shown != text {
            ferro_ui::show(conn, bar_win, gc, screen.root_depth, &bar(&shown), BAR_W, BAR_H)?;
            text = shown;
        }
        if Instant::now() >= next {
            let begun = Instant::now();
            let at = now();
            // (The screen may have got smaller just now.)
            let Ok(px) = recorder.look() else { break Some("It stopped: the screen couldn't be read any more.") };
            film.frame(px, at)?;
            // It's at work at most half the time, however big the box.
            next = begun + EVERY.max(begun.elapsed() * 2);
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let end = now();
    for m in locks {
        conn.ungrab_key(ESC, root, m)?;
    }
    for w in mine {
        conn.destroy_window(w)?;
    }
    conn.free_gc(gc)?;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT))?;
    conn.flush()?;
    Ok((film.finish(end), why))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_keeps_out_of_the_box() {
        let (sw, sh) = (1280, 800);
        let screen = Rect::new(0, 0, sw, sh);
        for area in [
            Rect::new(400, 300, 200, 100),
            Rect::new(0, 0, 50, 50),
            Rect::new(1270, 790, 10, 10),
            Rect::new(0, 100, 1280, 700),
            Rect::new(0, 0, 800, 800),
            Rect::new(480, 0, 800, 800),
        ] {
            let bar = bar_place(area, sw, sh);
            assert!(!bar.overlaps(&area), "{area:?} {bar:?}");
            assert_eq!(bar.intersect(&screen), bar);
            for line in outline(area, sw, sh) {
                assert!(!line.overlaps(&area) && !line.overlaps(&bar), "{line:?}");
                assert_eq!(line.intersect(&screen), line);
            }
        }
        // The whole screen: nowhere else to go, but still on it.
        let bar = bar_place(screen, sw, sh);
        assert_eq!(bar.intersect(&screen), bar);
        assert!(outline(screen, sw, sh).is_empty());
    }

    #[test]
    fn how_much_memory() {
        assert_eq!(most("MemTotal: 1 kB\nMemAvailable:  400000 kB\n"), 102_400_000);
        assert_eq!(most("MemAvailable: 30000000 kB\n"), 150 << 20);
        assert_eq!(progress(125, 1_500_000), "2:05  1.4 MB");
    }

    #[test]
    fn the_pointer_goes_on_top() {
        let area = Rect::new(10, 10, 3, 2);
        let mut px = vec![0x0000ff; 6];
        // Half off the box: solid white, see-through, half black.
        draw_pointer(&mut px, area, (9, 10), (4, 1), &[0xff123456, 0xffffffff, 0, 0x80000000]);
        assert_eq!(px, [0xffffff, 0x0000ff, 0x00007f, 0x0000ff, 0x0000ff, 0x0000ff]);
    }
}
