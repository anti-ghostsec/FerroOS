//! A text file to read, in a window with a scroll bar (Help).
//!
//!   ferro-programs --view TITLE FILE

use crate::proto;
use crate::win::Win;
use ferro_gfx::{color, Bevel, Rect, Surface, GLYPH_H, GLYPH_W};
use ferro_ui::{button, Key, Res};
use x11rb::connection::Connection;
use x11rb::protocol::Event;

const W: i32 = 680;
const H: i32 = 500;
const LINE_H: i32 = GLYPH_H + 4;

/// Where things are in a window `w` x `h` big.
#[derive(Clone, Copy)]
struct Places {
    text: Rect,
    scroll: Rect,
    close: Rect,
}

impl Places {
    fn new((w, h): (i32, i32)) -> Self {
        let text = Rect::new(12, 12, w - 24 - 16, h - 60);
        Self { text, scroll: Rect::new(text.x + text.w, text.y, 16, text.h), close: Rect::new(w - 87, h - 36, 75, 24) }
    }

    fn rows(&self) -> usize {
        ((self.text.h - 8) / LINE_H) as usize
    }

    fn cols(&self) -> usize {
        ((self.text.w - 12) / GLYPH_W) as usize
    }
}

/// The scroll bar's thumb, for `top` of `total` lines with `rows` shown.
fn thumb(scroll: Rect, top: usize, total: usize, rows: usize) -> Rect {
    let track = Rect::new(scroll.x, scroll.y + 16, scroll.w, scroll.h - 32);
    if total <= rows {
        return track;
    }
    let h = ((track.h as usize * rows / total) as i32).max(12);
    let y = track.y + ((track.h - h) as usize * top / (total - rows)) as i32;
    Rect::new(track.x, y, track.w, h)
}

fn arrow(s: &mut Surface, r: Rect, up: bool) {
    s.fill(r, color::FACE);
    s.bevel(r, Bevel::Raised);
    let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
    for i in 0..4 {
        let y = if up { cy - 2 + i } else { cy + 1 - i };
        s.hline(cx - i, y, 2 * i + 1, color::BLACK);
    }
}

fn draw(s: &mut Surface, lines: &[String], top: usize, at: &Places) {
    let (text, scroll) = (at.text, at.scroll);
    s.fill(Rect::new(0, 0, s.width as i32, s.height as i32), color::FACE);
    s.fill(text, color::WHITE);
    s.bevel(Rect::new(text.x, text.y, text.w + scroll.w, text.h), Bevel::Sunken);
    for (n, l) in lines.iter().skip(top).take(at.rows()).enumerate() {
        s.text(text.x + 6, text.y + 5 + n as i32 * LINE_H, l, color::BLACK);
    }
    // Windows 95's scroll bar: a dotted track, the thumb, an arrow each end.
    let track = Rect::new(scroll.x, scroll.y + 16, scroll.w, scroll.h - 32);
    for y in track.y..track.bottom() {
        for x in track.x..track.right() {
            s.fill(Rect::new(x, y, 1, 1), if (x + y) % 2 == 0 { color::WHITE } else { color::LIGHT });
        }
    }
    let t = thumb(scroll, top, lines.len(), at.rows());
    s.fill(t, color::FACE);
    s.bevel(t, Bevel::Raised);
    arrow(s, Rect::new(scroll.x, scroll.y, 16, 16), true);
    arrow(s, Rect::new(scroll.x, scroll.bottom() - 16, 16, 16), false);
    button(s, at.close, "Close", true);
}

pub fn run(title: &str, file: &str) -> Res<()> {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| format!("{file} couldn't be read: {e}."));
    let wrapped = |cols: usize| -> Vec<String> { text.lines().flat_map(|l| proto::wrap(&proto::printable(l), cols)).collect() };
    let w = Win::open(title, "ferro-programs-text", W, H)?;
    let mut cols = Places::new((W, H)).cols();
    let mut lines = wrapped(cols);
    let mut top = 0usize;
    loop {
        let ev = w.fit.event(w.conn.wait_for_event()?);
        let at = Places::new(w.fit.size());
        // Another width: the lines are broken anew, about where it was.
        if at.cols() != cols {
            cols = at.cols();
            let was = lines.len().max(1);
            lines = wrapped(cols);
            top = top * lines.len() / was;
        }
        let most = lines.len().saturating_sub(at.rows());
        top = top.min(most);
        let (before, scroll) = (top, at.scroll);
        match ev {
            Event::Expose(e) if e.count == 0 => {}
            Event::MapNotify(_) => {
                w.focus()?;
                continue;
            }
            Event::ClientMessage(cm) if cm.data.as_data32()[0] == w.delete => return Ok(()),
            Event::ButtonPress(b) => {
                let (x, y) = (i32::from(b.event_x), i32::from(b.event_y));
                match b.detail {
                    4 => top = top.saturating_sub(3),
                    5 => top = (top + 3).min(most),
                    1 if at.close.contains(x, y) => return Ok(()),
                    1 if scroll.contains(x, y) => {
                        let t = thumb(scroll, top, lines.len(), at.rows());
                        top = if y < scroll.y + 16 {
                            top.saturating_sub(1)
                        } else if y >= scroll.bottom() - 16 {
                            (top + 1).min(most)
                        } else if y < t.y {
                            top.saturating_sub(at.rows())
                        } else if y >= t.bottom() {
                            (top + at.rows()).min(most)
                        } else {
                            top
                        };
                    }
                    _ => continue,
                }
                if top == before {
                    continue;
                }
            }
            Event::KeyPress(k) => {
                let key = w.keymap.typed(&k);
                match key {
                    Key::Escape | Key::Enter => return Ok(()),
                    Key::Up => top = top.saturating_sub(1),
                    Key::Down => top = (top + 1).min(most),
                    Key::Home => top = 0,
                    Key::End => top = most,
                    // Page Up / Page Down, and Space for a page on.
                    Key::Char(' ') => top = (top + at.rows()).min(most),
                    Key::Other => match k.detail {
                        112 => top = top.saturating_sub(at.rows()),
                        117 => top = (top + at.rows()).min(most),
                        _ => continue,
                    },
                    _ => continue,
                }
                if top == before {
                    continue;
                }
            }
            _ => continue,
        }
        let mut s = w.fit.surface(&[], &[]);
        draw(&mut s, &lines, top, &at);
        w.show(&s)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_goes_from_top_to_bottom() {
        let scroll = Places::new((W, H)).scroll;
        let track_top = scroll.y + 16;
        let track_bottom = scroll.bottom() - 16;
        assert_eq!(thumb(scroll, 0, 500, 30).y, track_top);
        assert_eq!(thumb(scroll, 470, 500, 30).bottom(), track_bottom);
        assert_eq!(thumb(scroll, 0, 10, 30).h, scroll.h - 32);
    }
}
