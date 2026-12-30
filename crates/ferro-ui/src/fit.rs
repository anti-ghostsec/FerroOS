//! A window laid out for one size that can be made bigger: what's in it fills
//! it (see [`Grow`]), clicks land on what they were on, and the desktop
//! knows it by a name of its own, so it opens again at the size it was left.

use crate::Res;
use ferro_gfx::{Bands, Grow, Rect, Surface, Zones};
use std::cell::{Cell, RefCell};
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub struct Fit {
    win: Window,
    laid_out: Cell<(i32, i32)>,
    now: Cell<(i32, i32)>,
    /// Where the pointer last was, in the window as it is.
    raw: Cell<(i32, i32)>,
    grow: RefCell<Grow>,
}

/// Gives `win` its name: the desktop keeps a window's size and place under
/// it, so every kind of window has one of its own (never a file's name).
pub fn name(conn: &RustConnection, win: Window, name: &str) -> Res<()> {
    let class = format!("{name}\0{name}\0");
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, class.as_bytes())?;
    Ok(())
}

/// Tells the desktop the smallest `win` gets.
pub fn smallest(conn: &RustConnection, win: Window, w: i32, h: i32) -> Res<()> {
    let hints = x11rb::properties::WmSizeHints { min_size: Some((w, h)), ..Default::default() };
    hints.set_normal_hints(conn, win)?;
    Ok(())
}

impl Fit {
    /// Before the window is shown. `w` x `h` is what it's laid out for, and
    /// the smallest it gets.
    pub fn new(conn: &RustConnection, win: Window, called: &str, (w, h): (i32, i32)) -> Res<Self> {
        name(conn, win, called)?;
        smallest(conn, win, w, h)?;
        // Told of its size as well as what it asked for already.
        let mask = conn.get_window_attributes(win)?.reply()?.your_event_mask | EventMask::STRUCTURE_NOTIFY;
        conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().event_mask(mask))?;
        Ok(Self { win, laid_out: Cell::new((w, h)), now: Cell::new((w, h)), raw: Cell::default(), grow: RefCell::default() })
    }

    /// Laid out for another size from now on (a column more).
    pub fn relaid(&self, conn: &RustConnection, w: i32, h: i32) -> Res<()> {
        self.laid_out.set((w, h));
        smallest(conn, self.win, w, h)
    }

    /// Before it's shown: it opens at `w` x `h`, bigger than it's laid out
    /// for, and gets no smaller.
    pub fn opens_at(&self, conn: &RustConnection, w: i32, h: i32) -> Res<()> {
        self.now.set((w, h));
        smallest(conn, self.win, w, h)
    }

    /// How it's spread out now.
    pub fn grow(&self) -> Grow {
        self.grow.borrow().clone()
    }

    /// Its size now, never less than it's laid out for.
    pub fn size(&self) -> (i32, i32) {
        let ((w, h), (lw, lh)) = (self.now.get(), self.laid_out.get());
        (w.max(lw), h.max(lh))
    }

    /// To draw on, as big as the window is, the extra room going to the
    /// stretches named: see [`Zones`]. Clicks go by these too, until the
    /// next drawing.
    pub fn surface(&self, xs: Zones, ys: Bands) -> Surface<'static> {
        let (w, h) = self.size();
        let g = Grow::new((w - self.laid_out.get().0, h - self.laid_out.get().1), xs, ys);
        let mut s = Surface::new(w as usize, h as usize);
        s.set_grow(Some(g.clone()));
        self.grow.replace(g);
        s
    }

    pub fn show(&self, conn: &RustConnection, gc: Gcontext, depth: u8, s: &Surface) -> Res<()> {
        crate::show(conn, self.win, gc, depth, s, s.width as i32, s.height as i32)
    }

    /// Where something laid out at `r` is.
    pub fn place(&self, r: Rect) -> Rect {
        self.grow.borrow().place(r)
    }

    /// Where the pointer really was at the last click or move.
    pub fn pointer(&self) -> (i32, i32) {
        self.raw.get()
    }

    /// Which row of a list drawn with `Surface::rows` the pointer is on.
    pub fn row(&self, list: Rect, row: i32) -> Option<usize> {
        let (r, (x, y)) = (self.place(list), self.raw.get());
        let n = (y - r.y) / row;
        (r.contains(x, y) && n < r.h / row).then_some(n as usize)
    }

    /// How many rows of a list fit.
    pub fn rows(&self, list: Rect, row: i32) -> usize {
        (self.place(list).h / row).max(1) as usize
    }

    /// An event straight from the display server, a click or the pointer
    /// put where it is in the window as laid out. A new size is noted here;
    /// the Expose that follows it draws the window again.
    pub fn event(&self, mut e: Event) -> Event {
        let back = |x: &mut i16, y: &mut i16| {
            self.raw.set((i32::from(*x), i32::from(*y)));
            let (bx, by) = self.grow.borrow().back(i32::from(*x), i32::from(*y));
            (*x, *y) = (bx as i16, by as i16);
        };
        match &mut e {
            Event::ConfigureNotify(c) if c.window == self.win => self.now.set((i32::from(c.width), i32::from(c.height))),
            Event::ButtonPress(b) | Event::ButtonRelease(b) if b.event == self.win => back(&mut b.event_x, &mut b.event_y),
            Event::MotionNotify(m) if m.event == self.win => back(&mut m.event_x, &mut m.event_y),
            _ => {}
        }
        e
    }
}
