//! ferro-notifications: the notifications shown lately (Windows+N), newest
//! first, as Windows' notification list has them. dunst shows them in the
//! corner and keeps them in memory only, never on the disk, until you log
//! off; this asks it for them (`dunstctl history`). Clear All forgets them;
//! Do Not Disturb holds new ones back until it's turned off, and Apps...
//! has which programs' pop up in the corner at all (`--apps` opens there;
//! `--off NAME` and `--on NAME` are the pop-ups' own right-click menu's).

use ferro_gfx::{color, ellipsize, text_width, Bands, Bevel, Rect, Surface, Zones, GLYPH_H, GLYPH_W};
use ferro_ui::{Key, Keymap, Res};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

mod json;
mod off;

use off::Off;

const W: i32 = 440;
const H: i32 = 480;
const ROW_H: i32 = 52;
const LIST: Rect = Rect::new(10, 10, W - 20, H - 56);

/// Where the notes go in it, and what takes up the room of a bigger window.
const ROWS: Rect = Rect::new(LIST.x, LIST.y + 4, LIST.w, LIST.h - 4);
const ZONES: Zones = &[(0, &[(200, 400)]), (H - 44, &[(268, 290)])];
const BANDS: Bands = &[(100, 400)];

/// The programs, in the other view, under what it says of them.
const APP_H: i32 = 24;
const APPS: Rect = Rect::new(LIST.x, LIST.y + 40, LIST.w, LIST.h - 44);

/// The programs heard from since logging in, and those that are off, by
/// name; and whether each one's pop up.
fn programs(notes: &[Note], off: &[String]) -> Vec<(String, bool)> {
    let mut all: Vec<(String, bool)> = off.iter().map(|a| (a.clone(), false)).collect();
    for n in notes.iter().filter(|n| !n.app.trim().is_empty()) {
        if !all.iter().any(|(a, _)| *a == n.app) {
            all.push((n.app.clone(), true));
        }
    }
    all.sort_by_key(|(a, _)| a.to_lowercase());
    all
}

#[derive(Debug, PartialEq, Eq)]
struct Note {
    app: String,
    summary: String,
    body: String,
}

/// The notifications in `dunstctl history`'s answer, newest first.
fn parse(history: &str) -> Vec<Note> {
    let Some(v) = json::parse(history) else { return Vec::new() };
    let field = |n: &json::Value, k: &str| n.get(k).and_then(|f| f.get("data")).and_then(json::Value::as_str).unwrap_or("").to_owned();
    let Some(json::Value::Array(groups)) = v.get("data") else { return Vec::new() };
    groups
        .iter()
        .filter_map(|g| match g {
            json::Value::Array(notes) => Some(notes),
            _ => None,
        })
        .flatten()
        .map(|n| Note { app: field(n, "appname"), summary: field(n, "summary"), body: strip_markup(&field(n, "body")) })
        .collect()
}

/// `<b>` and the like out: text only.
fn strip_markup(s: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'")
}

fn dunstctl(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("dunstctl").args(args).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn load() -> (Vec<Note>, bool) {
    let notes = dunstctl(&["history"]).map(|h| parse(&h)).unwrap_or_default();
    let paused = dunstctl(&["is-paused"]).is_some_and(|p| p.trim() == "true");
    (notes, paused)
}

/// Turns a program's pop-ups off or on, for dunst too.
fn set(app: &str, off: bool) -> Result<(), String> {
    let rules = Off::here().ok_or("There's no home folder to keep it in.")?;
    rules.set(app, off).map_err(|e| format!("It couldn't be kept: {e}"))?;
    dunstctl(&["reload"]).map(|_| ()).ok_or_else(|| "It counts from the next time you log in.".to_owned())
}

fn buttons() -> (Rect, Rect, Rect, Rect) {
    let y = H - 38;
    (Rect::new(10, y, 90, 26), Rect::new(106, y, 176, 26), Rect::new(294, y, 70, 26), Rect::new(W - 70, y, 60, 26))
}

fn draw_apps(s: &mut Surface, apps: &[(String, bool)], scroll: usize) {
    let room = ((s.place(LIST).w - 20) / GLYPH_W) as usize;
    let said = if apps.is_empty() { "No program has shown a notification yet." } else { "Checked programs pop up in the corner." };
    s.text(LIST.x + 10, LIST.y + 10, &ellipsize(said, room), color::BLACK);
    if !apps.is_empty() {
        s.text(LIST.x + 10, LIST.y + 23, &ellipsize("The others' only go in the list.", room), color::SHADOW);
    }
    s.rows(APPS, APP_H, |s, rows| {
        for (k, (app, on)) in apps.iter().skip(scroll).take(rows).enumerate() {
            let line = format!("{} {app}", if *on { "[v]" } else { "[ ]" });
            s.text(LIST.x + 10, APPS.y + k as i32 * APP_H + 8, &ellipsize(&line, room), color::BLACK);
        }
    });
}

fn draw(s: &mut Surface, notes: &[Note], paused: bool, scroll: usize, apps: Option<&[(String, bool)]>) {
    s.fill(Rect::new(0, 0, W, H), color::FACE);
    draw_buttons(s, notes, paused, apps.is_some());
    s.fill(LIST, color::WHITE);
    s.bevel(LIST, Bevel::Sunken);
    if let Some(apps) = apps {
        return draw_apps(s, apps, scroll);
    }
    let room = ((s.place(LIST).w - 20) / GLYPH_W) as usize;
    if notes.is_empty() {
        let said = "No new notifications";
        s.placed(LIST, |s, r| s.text(r.x + (r.w - text_width(said)) / 2, r.y + 40, said, color::SHADOW));
    }
    s.rows(ROWS, ROW_H, |s, rows| {
        for (k, n) in notes.iter().skip(scroll).take(rows).enumerate() {
            let y = LIST.y + 4 + k as i32 * ROW_H;
            let app = if n.app.is_empty() { "Notification" } else { &n.app };
            s.text(LIST.x + 10, y + 4, &ellipsize(app, room), color::SHADOW);
            s.text_bold(LIST.x + 10, y + 4 + GLYPH_H + 5, &ellipsize(&n.summary, room), color::BLACK);
            let body = n.body.lines().next().unwrap_or("");
            s.text(LIST.x + 10, y + 4 + 2 * (GLYPH_H + 5), &ellipsize(body, room), color::BLACK);
            s.hline(LIST.x + 6, y + ROW_H - 3, LIST.w - 12, color::LIGHT);
        }
    });
}

fn draw_buttons(s: &mut Surface, notes: &[Note], paused: bool, in_apps: bool) {
    let (clear, dnd, which, close) = buttons();
    ferro_ui::button(s, clear, "Clear All", !notes.is_empty());
    ferro_ui::button(s, dnd, if paused { "[v] Do Not Disturb" } else { "[  ] Do Not Disturb" }, true);
    ferro_ui::button(s, which, if in_apps { "Back" } else { "Apps..." }, true);
    ferro_ui::button(s, close, "Close", true);
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut in_apps = false;
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {}
        ["--apps"] => in_apps = true,
        [flag @ ("--off" | "--on"), app] if !app.trim().is_empty() => {
            if let Err(e) = set(app, flag == "--off") {
                eprintln!("ferro-notifications: {e}");
                std::process::exit(1);
            }
            return Ok(());
        }
        _ => {
            eprintln!("usage: ferro-notifications [--apps | --off PROGRAM | --on PROGRAM]");
            std::process::exit(2);
        }
    }
    let (conn, n) = RustConnection::connect(None)?;
    let screen = conn.setup().roots[n].clone();
    let (win, gc) = (conn.generate_id()?, conn.generate_id()?);
    let (sw, sh) = (i32::from(screen.width_in_pixels), i32::from(screen.height_in_pixels));
    // Bottom right, over the clock, where Windows keeps it.
    let (x, y) = (sw - W - 10, sh - H - 80);
    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        x as i16,
        y.max(0) as i16,
        W as u16,
        H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new().background_pixel(color::FACE).event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS),
    )?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;
    let atom = |name: &[u8]| -> Res<Atom> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
    let (wm_protocols, wm_delete) = (atom(b"WM_PROTOCOLS")?, atom(b"WM_DELETE_WINDOW")?);
    let title = "Notifications";
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    conn.change_property8(PropMode::REPLACE, win, atom(b"_NET_WM_NAME")?, atom(b"UTF8_STRING")?, title.as_bytes())?;
    conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete])?;
    let fit = ferro_ui::Fit::new(&conn, win, "ferro-notifications", (W, H))?;
    conn.map_window(win)?;
    conn.flush()?;
    let keymap = Keymap::load(&conn)?;
    let (mut notes, mut paused) = load();
    let mut scroll = 0usize;
    let off = || Off::here().map(|o| o.apps()).unwrap_or_default();
    let mut apps = programs(&notes, &off());
    let paint = |notes: &[Note], paused: bool, scroll: usize, apps: Option<&[(String, bool)]>| -> Res<()> {
        let mut s = fit.surface(ZONES, BANDS);
        draw(&mut s, notes, paused, scroll, apps);
        fit.show(&conn, gc, screen.root_depth, &s)
    };
    loop {
        let event = fit.event(conn.wait_for_event()?);
        let last = if in_apps { apps.len().saturating_sub(fit.rows(APPS, APP_H)) } else { notes.len().saturating_sub(fit.rows(ROWS, ROW_H)) };
        match event {
            Event::Expose(e) if e.count == 0 => paint(&notes, paused, scroll, in_apps.then_some(&apps[..]))?,
            Event::ClientMessage(cm) if cm.data.as_data32()[0] == wm_delete => return Ok(()),
            Event::ButtonPress(b) => {
                let (px, py) = (i32::from(b.event_x), i32::from(b.event_y));
                let (clear, dnd, which, close) = buttons();
                match b.detail {
                    4 => scroll = scroll.saturating_sub(1),
                    5 => scroll = (scroll + 1).min(last),
                    1 if clear.contains(px, py) => {
                        dunstctl(&["history-clear"]);
                        (notes, paused) = load();
                        scroll = 0;
                    }
                    1 if dnd.contains(px, py) => {
                        dunstctl(&["set-paused", "toggle"]);
                        (notes, paused) = load();
                    }
                    1 if which.contains(px, py) => {
                        in_apps = !in_apps;
                        (notes, paused) = load();
                        apps = programs(&notes, &off());
                        scroll = 0;
                    }
                    1 if close.contains(px, py) => return Ok(()),
                    1 if in_apps && APPS.contains(px, py) => {
                        let Some((app, on)) = fit.row(APPS, APP_H).and_then(|k| apps.get(scroll + k)) else { continue };
                        if let Err(e) = set(app, *on) {
                            eprintln!("ferro-notifications: {e}");
                        }
                        // As it's kept, whatever came of that. (Those on
                        // again stay in the list, to be told apart.)
                        let off = off();
                        for (a, on) in &mut apps {
                            *on = !off.contains(a);
                        }
                    }
                    _ => continue,
                }
                paint(&notes, paused, scroll, in_apps.then_some(&apps[..]))?;
            }
            Event::KeyPress(k) => match keymap.typed(&k) {
                Key::Escape | Key::Enter => return Ok(()),
                Key::Up => {
                    scroll = scroll.saturating_sub(1);
                    paint(&notes, paused, scroll, in_apps.then_some(&apps[..]))?;
                }
                Key::Down => {
                    scroll = (scroll + 1).min(last);
                    paint(&notes, paused, scroll, in_apps.then_some(&apps[..]))?;
                }
                _ => {}
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_dunsts_history() {
        let history = r#"{"type":"aa{sv}","data":[[{"body":{"type":"s","data":"Open it from <b>My Computer</b>."},"message":{"type":"s","data":"x"},"summary":{"type":"s","data":"STICK is ready"},"appname":{"type":"s","data":"Drives"},"id":{"type":"i","data":7}},{"body":{"type":"s","data":"a &amp; b"},"summary":{"type":"s","data":"Download finished"},"appname":{"type":"s","data":"LibreWolf"}}]]}"#;
        let notes = parse(history);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0], Note { app: "Drives".into(), summary: "STICK is ready".into(), body: "Open it from My Computer.".into() });
        assert_eq!(notes[1].body, "a & b");
        let named = |a: &str, on| (a.to_owned(), on);
        assert_eq!(programs(&notes, &["Mail".into(), "Drives".into()]), [named("Drives", false), named("LibreWolf", true), named("Mail", false)]);
        assert!(parse("").is_empty());
        assert!(parse("{\"data\":[[]]}").is_empty());
    }
}
