//! ferro-ui: what FerroOS Heavy's own windows (the logon screen, the
//! installer) share. Showing a picture drawn with ferro-gfx in an X11
//! window, turning key presses into what was typed, and the two controls
//! every dialog has: a text box and a button.

pub mod admin;
pub mod edit;
pub mod screens;
#[cfg(unix)]
pub mod steady;
pub mod xdnd;
pub use edit::{Edit, TextEdit};

use ferro_gfx::{color, text_width, Bevel, Rect, Surface, GLYPH_H, GLYPH_W};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

// The few keys that aren't characters (X11 "keysyms").
const KEY_BACKSPACE: u32 = 0xff08;
const KEY_TAB: u32 = 0xff09;
const KEY_RETURN: u32 = 0xff0d;
const KEY_ESCAPE: u32 = 0xff1b;
const KEY_HOME: u32 = 0xff50;
const KEY_LEFT: u32 = 0xff51;
const KEY_UP: u32 = 0xff52;
const KEY_RIGHT: u32 = 0xff53;
const KEY_DOWN: u32 = 0xff54;
const KEY_END: u32 = 0xff57;
const KEY_DELETE: u32 = 0xffff;
const KEY_KP_ENTER: u32 = 0xff8d;

/// What a key press means to a dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Delete,
    Home,
    End,
    Left,
    Right,
    /// Tab: on to the next control.
    Next,
    Enter,
    Escape,
    Up,
    Down,
    Other,
}

/// Turns the two symbols on a key (plain and shifted) and the modifier
/// state into what was typed.
pub fn key(plain: u32, shifted: u32, shift: bool, caps: bool) -> Key {
    match plain {
        KEY_BACKSPACE => return Key::Backspace,
        KEY_DELETE => return Key::Delete,
        KEY_HOME => return Key::Home,
        KEY_END => return Key::End,
        KEY_LEFT => return Key::Left,
        KEY_RIGHT => return Key::Right,
        KEY_TAB => return Key::Next,
        KEY_RETURN | KEY_KP_ENTER => return Key::Enter,
        KEY_ESCAPE => return Key::Escape,
        KEY_UP => return Key::Up,
        KEY_DOWN => return Key::Down,
        _ => {}
    }
    let letter = (0x61..=0x7a).contains(&plain);
    // Caps Lock only changes letters; Shift picks the key's second symbol.
    let sym = if shift != (caps && letter) && shifted != 0 { shifted } else { plain };
    match char::from_u32(sym) {
        // Latin-1 symbols are their own characters.
        Some(c) if (0x20..0x7f).contains(&sym) || (0xa0..=0xff).contains(&sym) => Key::Char(c),
        _ => Key::Other,
    }
}

/// The server's keyboard map: which symbols are on each key.
pub struct Keymap {
    first: u8,
    /// The plain and the shifted symbol of each key.
    keys: Vec<(u32, u32)>,
}

impl Keymap {
    pub fn load(conn: &RustConnection) -> Res<Self> {
        let setup = conn.setup();
        let (first, count) = (setup.min_keycode, setup.max_keycode - setup.min_keycode + 1);
        let map = conn.get_keyboard_mapping(first, count)?.reply()?;
        let per = usize::from(map.keysyms_per_keycode).max(1);
        let keys = map.keysyms.chunks(per).map(|k| (k[0], k.get(1).copied().unwrap_or(0))).collect();
        Ok(Self { first, keys })
    }

    pub fn typed(&self, e: &KeyPressEvent) -> Key {
        let Some(&(plain, shifted)) = self.keys.get(usize::from(e.detail.saturating_sub(self.first))) else { return Key::Other };
        key(plain, shifted, e.state.contains(KeyButMask::SHIFT), e.state.contains(KeyButMask::LOCK))
    }
}

/// Tells the window manager `win` is `w` x `h` only (a dialog laid out for
/// that size): it opens at it, and isn't resized or maximized.
pub fn fixed_size(conn: &RustConnection, win: u32, w: i32, h: i32) -> Res<()> {
    let hints = x11rb::properties::WmSizeHints { min_size: Some((w, h)), max_size: Some((w, h)), ..Default::default() };
    hints.set_normal_hints(conn, win)?;
    Ok(())
}

pub mod fit;
pub use fit::Fit;

/// Puts the top-left `w` x `h` of a drawn picture into a window.
pub fn show(conn: &RustConnection, win: u32, gc: u32, depth: u8, s: &Surface, w: i32, h: i32) -> Res<()> {
    if w <= 0 || h <= 0 {
        return Ok(());
    }
    let px = s.pixels();
    // In pieces, so no request outgrows what the server accepts.
    let rows_per = (48 * 1024 / (w as usize * 4)).max(1) as i32;
    let mut row = 0;
    let mut data = Vec::with_capacity((w * rows_per * 4) as usize);
    while row < h {
        let n = rows_per.min(h - row);
        data.clear();
        for p in &px[(row * w) as usize..((row + n) * w) as usize] {
            data.extend_from_slice(&p.to_le_bytes());
        }
        conn.put_image(ImageFormat::Z_PIXMAP, win, gc, w as u16, n as u16, 0, row as i16, 0, depth, &data)?;
        row += n;
    }
    conn.flush()?;
    Ok(())
}

/// Puts the part `r` of a drawn picture into the same place in a window,
/// leaving the rest as it was: for a change that covers a little of a big
/// window (a menu's highlight), so the whole of it isn't sent again.
pub fn show_part(conn: &RustConnection, win: u32, gc: u32, depth: u8, s: &Surface, r: Rect) -> Res<()> {
    let r = r.intersect(&Rect::new(0, 0, s.width as i32, s.height as i32));
    if r.w <= 0 || r.h <= 0 {
        return Ok(());
    }
    let (px, stride, w) = (s.pixels(), s.stride, r.w as usize);
    let rows_per = (48 * 1024 / (w * 4)).max(1) as i32;
    let mut row = r.y;
    let mut data = Vec::with_capacity(w * rows_per as usize * 4);
    while row < r.bottom() {
        let n = rows_per.min(r.bottom() - row);
        data.clear();
        for y in row..row + n {
            let start = y as usize * stride + r.x as usize;
            for p in &px[start..start + w] {
                data.extend_from_slice(&p.to_le_bytes());
            }
        }
        conn.put_image(ImageFormat::Z_PIXMAP, win, gc, r.w as u16, n as u16, r.x as i16, row as i16, 0, depth, &data)?;
        row += n;
    }
    conn.flush()?;
    Ok(())
}

/// Takes the whole keyboard and pointer for `win`, as a lock or logon
/// screen must: until the connection closes, no other program gets a key
/// or a click, and none of the window manager's shortcuts work. Retries
/// for a few seconds, since an open menu or a drag may hold them briefly.
/// `false` if they couldn't be had.
pub fn grab_input(conn: &RustConnection, win: u32, pointer_events: EventMask) -> Res<bool> {
    for _ in 0..100 {
        let kb = conn.grab_keyboard(false, win, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?.status;
        if kb == GrabStatus::SUCCESS {
            let ptr = conn
                .grab_pointer(false, win, pointer_events, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, x11rb::CURRENT_TIME)?
                .reply()?
                .status;
            if ptr == GrabStatus::SUCCESS {
                return Ok(true);
            }
            conn.ungrab_keyboard(x11rb::CURRENT_TIME)?;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(false)
}

/// Lets go of what [`grab_input`] took.
pub fn release_input(conn: &RustConnection) -> Res<()> {
    conn.ungrab_pointer(x11rb::CURRENT_TIME)?;
    conn.ungrab_keyboard(x11rb::CURRENT_TIME)?;
    conn.flush()?;
    Ok(())
}

/// For a window that must stay in front of everything (the lock screen,
/// the screen saver, the password box over them): hear of every window
/// that's shown or moved in the stack, to go back on top
/// ([`another_window_moved`]). VisibilityNotify alone can't be relied on:
/// with a compositor (picom) X reports every window as never covered, and
/// a program that opened while the screen was locked showed over the lock.
/// And of the screen's own size changing ([`screen_resized`]).
pub fn watch_stacking(conn: &RustConnection, root: u32) -> Res<()> {
    let mask = EventMask::SUBSTRUCTURE_NOTIFY | EventMask::STRUCTURE_NOTIFY;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask))?;
    conn.flush()?;
    Ok(())
}

/// The screen's new size, if `event` (from [`watch_stacking`]) says it
/// changed. Only the display's own word: one sent by a program could have
/// the lock screen uncover the desktop. To be asked before
/// [`another_window_moved`], which it also is.
pub fn screen_resized(event: &x11rb::protocol::Event, root: u32) -> Option<(i32, i32)> {
    match event {
        x11rb::protocol::Event::ConfigureNotify(e) if e.window == root && e.response_type & 0x80 == 0 => {
            Some((i32::from(e.width), i32::from(e.height)))
        }
        _ => None,
    }
}

/// The screen's size now. (The one a connection starts with is from then: it
/// may have changed before [`watch_stacking`] was there to tell.)
pub fn screen_size(conn: &RustConnection, root: u32) -> Res<(i32, i32)> {
    let g = conn.get_geometry(root)?.reply()?;
    Ok((i32::from(g.width), i32::from(g.height)))
}

/// Whether `event` (from [`watch_stacking`]) is another window shown, or
/// moved in the stack, so `win` may no longer be on top.
pub fn another_window_moved(event: &x11rb::protocol::Event, win: u32) -> bool {
    use x11rb::protocol::Event;
    match event {
        Event::MapNotify(e) => e.window != win,
        Event::ConfigureNotify(e) => e.window != win,
        Event::CirculateNotify(e) => e.window != win,
        _ => false,
    }
}

/// Puts `win` back on top of everything (after a VisibilityNotify says
/// something covered it, or [`another_window_moved`]).
pub fn raise(conn: &RustConnection, win: u32) -> Res<()> {
    conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
    conn.flush()?;
    Ok(())
}

/// The dotted outline Windows draws round the control that has the
/// keyboard (Tab moves it; Space or Enter presses that control).
pub fn focus_rect(s: &mut Surface, r: Rect) {
    s.placed(r, |s, r| {
        for x in (r.x..r.right()).step_by(2) {
            s.hline(x, r.y, 1, color::BLACK);
            s.hline(x, r.bottom() - 1, 1, color::BLACK);
        }
        for y in (r.y..r.bottom()).step_by(2) {
            s.vline(r.x, y, 1, color::BLACK);
            s.vline(r.right() - 1, y, 1, color::BLACK);
        }
    });
}

/// What Tab (or Shift+Tab, `back`) does to the focus among `n` controls:
/// on to the next, round again after the last.
pub fn focus_step(focus: Option<usize>, n: usize, back: bool) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match focus {
        None if back => n - 1,
        None => 0,
        Some(i) if back => (i.min(n - 1) + n - 1) % n,
        Some(i) => (i + 1) % n,
    })
}

/// What a key does for a window's controls (`controls`, in its order):
/// Tab and Shift+Tab move the focus, Space and Enter press the focused
/// control, as a left click in its middle would.
pub enum FocusKey {
    /// The focus moved: repaint.
    Moved(Option<usize>),
    /// Press here: give this to the window's click handling.
    Click(i32, i32),
    /// Not a focus key.
    Other,
}

pub fn focus_key(e: &KeyPressEvent, key: Key, focus: Option<usize>, controls: &[Rect]) -> FocusKey {
    match key {
        Key::Next => FocusKey::Moved(focus_step(focus, controls.len(), e.state.contains(KeyButMask::SHIFT))),
        Key::Enter | Key::Char(' ') => match focus.and_then(|i| controls.get(i)) {
            Some(r) => FocusKey::Click(r.x + r.w / 2, r.y + r.h / 2),
            None => FocusKey::Other,
        },
        _ => FocusKey::Other,
    }
}

/// A left click at (x, y) on `window`, for handing a keyboard press to a
/// window's own click handling.
pub fn click_event(window: u32, x: i32, y: i32) -> x11rb::protocol::Event {
    x11rb::protocol::Event::ButtonPress(ButtonPressEvent {
        response_type: BUTTON_PRESS_EVENT,
        detail: 1,
        sequence: 0,
        time: x11rb::CURRENT_TIME,
        root: window,
        event: window,
        child: x11rb::NONE,
        root_x: x as i16,
        root_y: y as i16,
        event_x: x as i16,
        event_y: y as i16,
        state: KeyButMask::default(),
        same_screen: true,
    })
}

/// Forgets a typed secret: its memory is overwritten, not just let go.
pub fn forget(secret: &mut String) {
    let mut bytes = std::mem::take(secret).into_bytes();
    bytes.fill(0);
    // Keeps the overwriting from being optimized away as pointless.
    std::hint::black_box(&bytes);
}

/// A white box holding typed text, with the caret when it has the typing.
pub fn text_field(s: &mut Surface, r: Rect, text: &str, focused: bool) {
    s.placed(r, |s, r| {
        s.fill(r, color::WHITE);
        s.bevel(r, Bevel::Sunken);
        // The end of a long entry is what's being typed.
        let room = ((r.w - 12) / GLYPH_W).max(1) as usize;
        let count = text.chars().count();
        let shown: String = text.chars().skip(count.saturating_sub(room)).collect();
        let end = r.x + 5 + s.text(r.x + 5, r.y + (r.h - GLYPH_H) / 2, &shown, color::BLACK);
        if focused {
            s.vline(end + 1, r.y + 4, r.h - 8, color::BLACK);
        }
    });
}

/// A white box holding typed text with cursor positioning, optional selection range, and scrolling.
pub fn text_field_with_cursor(s: &mut Surface, r: Rect, text: &str, cursor: usize, selection: Option<(usize, usize)>, focused: bool) {
    s.placed(r, |s, r| {
        s.fill(r, color::WHITE);
        s.bevel(r, Bevel::Sunken);
        let room = ((r.w - 12) / GLYPH_W).max(1) as usize;
        let chars: Vec<char> = text.chars().collect();
        let total = chars.len();
        let cur = cursor.min(total);

        let offset = if cur >= room { cur - room + 1 } else { 0 };

        let (sel_min, sel_max) = match selection {
            Some((a, b)) => (a.min(b).min(total), a.max(b).min(total)),
            None => (0, 0),
        };
        let has_sel = selection.is_some() && sel_min < sel_max;

        let end_idx = total.min(offset + room);
        let visible_chars = if offset < total { &chars[offset..end_idx] } else { &[] };
        let mut cur_x = r.x + 5;
        let mut buf = [0u8; 4];
        for (i, &ch) in visible_chars.iter().enumerate() {
            let idx = offset + i;
            let is_selected = has_sel && idx >= sel_min && idx < sel_max;
            let char_rect = Rect::new(cur_x, r.y + (r.h - GLYPH_H) / 2 - 1, GLYPH_W, GLYPH_H + 2);
            let s_ch = ch.encode_utf8(&mut buf);
            if is_selected {
                s.fill(char_rect, color::NAVY);
                s.text(cur_x, r.y + (r.h - GLYPH_H) / 2, s_ch, color::WHITE);
            } else {
                s.text(cur_x, r.y + (r.h - GLYPH_H) / 2, s_ch, color::BLACK);
            }
            cur_x += GLYPH_W;
        }

        if focused {
            let cursor_screen_x = r.x + 5 + ((cur.saturating_sub(offset)) as i32 * GLYPH_W);
            if cursor_screen_x >= r.x + 4 && cursor_screen_x <= r.right() - 4 {
                s.vline(cursor_screen_x, r.y + 4, r.h - 8, color::BLACK);
            }
        }
    });
}

/// A push button; greyed out when it can't be used yet.
pub fn button(s: &mut Surface, r: Rect, label: &str, enabled: bool) {
    s.placed(r, |s, r| {
        s.button(r, false);
        let (x, y) = (r.x + (r.w - text_width(label)) / 2, r.y + (r.h - GLYPH_H) / 2);
        if enabled {
            s.text(x, y, label, color::BLACK);
        } else {
            s.text_disabled(x, y, label);
        }
    });
}

/// The default button, the one Enter presses: as on Windows 95, a black
/// frame round the button and the dotted outline inside it. Every question
/// and notice box has one (OK, Yes, or what goes on); see `dialog_answer`.
pub fn default_button(s: &mut Surface, r: Rect, label: &str, enabled: bool) {
    button(s, r, label, enabled);
    s.placed(r, |s, r| {
        s.hline(r.x - 1, r.y - 1, r.w + 2, color::BLACK);
        s.hline(r.x - 1, r.bottom(), r.w + 2, color::BLACK);
        s.vline(r.x - 1, r.y - 1, r.h + 2, color::BLACK);
        s.vline(r.right(), r.y - 1, r.h + 2, color::BLACK);
        if enabled {
            focus_rect(s, r.inset(4));
        }
    });
}

/// What a key answers in a question or notice box, the same in every
/// FerroOS program: Enter is the default button (`Some(true)`: OK, Yes, go
/// on), Esc is Cancel or No (`Some(false)`). Anything else isn't an answer.
pub fn dialog_answer(key: Key) -> Option<bool> {
    match key {
        Key::Enter => Some(true),
        Key::Escape => Some(false),
        _ => None,
    }
}

/// Plays a system sound ("error" with a problem, "ding" with a question,
/// "empty", "startup") unless System sounds is off; never waits for it.
pub fn sound(name: &str) {
    if let Ok(mut child) = std::process::Command::new("ferro-sound")
        .arg(name)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        // ferro-sound returns at once; collect it so it isn't left a zombie.
        std::thread::spawn(move || child.wait());
    }
}

/// What's being dragged, drawn beside the pointer over everything (any
/// window, the desktop) as a desktop icon being dragged looks: the icon or
/// thumbnail, and its name in a navy label. A window of its own, cut to
/// that shape (nothing around it shows), so it isn't cut off at the edge of
/// the window it came from; the pointer goes through it to what's under.
pub struct DragIcon {
    win: u32,
    grab: (i32, i32),
}

impl DragIcon {
    const W: i32 = 96;
    const H: i32 = 32 + 6 + 2 * (GLYPH_H + 2);
    /// Drawn where the window is cut away.
    const KEY: u32 = 0xff00ff;

    /// Shown with the pointer at `at` on the screen, holding the picture
    /// where it was grabbed: `grab` is the pointer's place from the icon's
    /// top-left corner (as on a 32 by 32 icon; below it is the name).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        conn: &RustConnection,
        screen: &Screen,
        icon: ferro_gfx::icons::Icon,
        thumb: Option<&ferro_gfx::DecodedImage>,
        label: &str,
        at: (i32, i32),
        grab: (i32, i32),
    ) -> Res<Self> {
        use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
        let (win, gc) = (conn.generate_id()?, conn.generate_id()?);
        let grab = Self::held(grab);
        let (x, y) = Self::origin(at, grab);
        conn.create_window(
            screen.root_depth,
            win,
            screen.root,
            x as i16,
            y as i16,
            Self::W as u16,
            Self::H as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &CreateWindowAux::new().override_redirect(1).background_pixel(color::NAVY),
        )?;
        conn.create_gc(gc, win, &CreateGCAux::new())?;

        let mut s = Surface::new(Self::W as usize, Self::H as usize);
        s.fill(Rect::new(0, 0, Self::W, Self::H), Self::KEY);
        let ix = (Self::W - 32) / 2;
        match thumb {
            Some(t) => {
                s.draw_image_scaled(Rect::new(ix, 1, 32, 32), t);
                s.bevel(Rect::new(ix - 1, 0, 34, 34), Bevel::Sunken);
            }
            None => s.sprite(ix, 1, icon, 2),
        }
        // The name as the desktop shows a selected icon's: up to two lines.
        let per = (Self::W / GLYPH_W - 1).max(1) as usize;
        let chars: Vec<char> = label.chars().collect();
        let first: String = chars.iter().take(per).collect();
        let rest: String = chars.iter().skip(per).collect();
        let lines: Vec<String> = if rest.is_empty() { vec![first] } else { vec![first, ferro_gfx::ellipsize(&rest, per)] };
        let mut ly = 32 + 5;
        for line in &lines {
            let lw = text_width(line);
            let lx = (Self::W - lw) / 2;
            s.fill(Rect::new(lx - 2, ly - 1, lw + 4, GLYPH_H + 2), color::NAVY);
            s.text(lx, ly, line, color::WHITE);
            ly += GLYPH_H + 2;
        }

        // The window is only where something was drawn.
        let mut rects = Vec::new();
        let px = s.pixels();
        for row in 0..Self::H {
            let mut col = 0;
            while col < Self::W {
                if px[(row * Self::W + col) as usize] == Self::KEY {
                    col += 1;
                    continue;
                }
                let from = col;
                while col < Self::W && px[(row * Self::W + col) as usize] != Self::KEY {
                    col += 1;
                }
                rects.push(Rectangle { x: from as i16, y: row as i16, width: (col - from) as u16, height: 1 });
            }
        }
        conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, win, 0, 0, &rects)?;
        // And takes no clicks: the pointer finds what's under it.
        conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[])?;

        conn.map_window(win)?;
        conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        show(conn, win, gc, screen.root_depth, &s, Self::W, Self::H)?;
        conn.free_gc(gc)?;
        Ok(DragIcon { win, grab })
    }

    /// Where the icon was grabbed, kept on the picture.
    fn held((gx, gy): (i32, i32)) -> (i32, i32) {
        let ix = (Self::W - 32) / 2;
        (gx.clamp(-ix, Self::W - ix - 1), gy.clamp(-1, Self::H - 2))
    }

    /// Where the window goes for the pointer at `(x, y)`: the place that
    /// was grabbed under the pointer, as a desktop icon moves.
    fn origin((x, y): (i32, i32), (gx, gy): (i32, i32)) -> (i32, i32) {
        (x - (Self::W - 32) / 2 - gx, y - 1 - gy)
    }

    /// Follows the pointer, now at `(x, y)` on the screen.
    pub fn move_to(&self, conn: &RustConnection, at: (i32, i32)) -> Res<()> {
        let (x, y) = Self::origin(at, self.grab);
        conn.configure_window(self.win, &ConfigureWindowAux::new().x(x).y(y).stack_mode(StackMode::ABOVE))?;
        conn.flush()?;
        Ok(())
    }

    pub fn close(self, conn: &RustConnection) -> Res<()> {
        conn.destroy_window(self.win)?;
        conn.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn enter_and_esc_answer_every_dialog() {
        assert_eq!(super::dialog_answer(super::Key::Enter), Some(true));
        assert_eq!(super::dialog_answer(super::Key::Escape), Some(false));
        assert_eq!(super::dialog_answer(super::Key::Char('y')), None);
    }

    use super::*;

    #[test]
    fn keys_become_characters() {
        // The "a" key and the "1" key (which has "!" on it).
        assert_eq!(key(0x61, 0x41, false, false), Key::Char('a'));
        assert_eq!(key(0x61, 0x41, true, false), Key::Char('A'));
        assert_eq!(key(0x31, 0x21, false, false), Key::Char('1'));
        assert_eq!(key(0x31, 0x21, true, false), Key::Char('!'));
        // Caps Lock makes letters capital, Shift undoes it, digits don't care.
        assert_eq!(key(0x61, 0x41, false, true), Key::Char('A'));
        assert_eq!(key(0x61, 0x41, true, true), Key::Char('a'));
        assert_eq!(key(0x31, 0x21, false, true), Key::Char('1'));
        assert_eq!(key(0x20, 0x20, false, false), Key::Char(' '));
        assert_eq!(key(KEY_RETURN, 0, false, false), Key::Enter);
        assert_eq!(key(KEY_TAB, 0, false, false), Key::Next);
        assert_eq!(key(KEY_BACKSPACE, 0, false, false), Key::Backspace);
        assert_eq!(key(KEY_UP, 0, false, false), Key::Up);
        assert_eq!(key(KEY_DOWN, 0, false, false), Key::Down);
        // Shift by itself types nothing; navigation keys are mapped.
        assert_eq!(key(0xffe1, 0, false, false), Key::Other);
        assert_eq!(key(0xff51, 0, false, false), Key::Left);
        assert_eq!(key(0xff53, 0, false, false), Key::Right);
        assert_eq!(key(0xffff, 0, false, false), Key::Delete);
    }

    #[test]
    fn a_long_entry_shows_its_end() {
        let mut a = Surface::new(120, 30);
        let mut b = Surface::new(120, 30);
        let r = Rect::new(2, 2, 100, 22);
        // Eleven characters fit; what's before them isn't drawn.
        text_field(&mut a, r, "0123456789abcdefghij", false);
        text_field(&mut b, r, "9abcdefghij", false);
        assert_eq!(a.pixels(), b.pixels());
    }

    #[test]
    fn the_caret_follows_the_text() {
        let mut s = Surface::new(120, 30);
        s.clear(color::FACE);
        let r = Rect::new(10, 2, 100, 22);
        text_field(&mut s, r, "ab", true);
        // Just right of the two characters, and nowhere left of the box.
        let at = |x: i32, y: i32| s.pixels()[(y * 120 + x) as usize];
        assert_eq!(at(r.x + 5 + 2 * GLYPH_W + 1, r.y + 10), color::BLACK);
        assert!((0..r.x).all(|x| at(x, r.y + 10) != color::BLACK));
    }
}
