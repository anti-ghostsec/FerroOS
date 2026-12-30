//! Screens plugged in, pulled out or moved to another socket while the
//! computer's on. Without this nothing turned a newly plugged-in screen on:
//! X only does that as it starts, and then not for a second graphics card.
//!
//! It runs on a thread of its own with a connection of its own, waits for
//! the display to say its sockets changed (RANDR), and has `xrandr` do the
//! switching. A screen turned off on purpose stays off: only one that's just
//! been plugged in is turned on, or any there is if no screen would be left.
//!
//! The size chosen for a screen in Display Properties is here too. A size the
//! screen knows is given to it as it is. Any other, and everything on it made
//! bigger or smaller, is the desktop drawn at that size and fitted to the
//! screen by the graphics card, so nothing a screen can't show is ever sent
//! to it. What's chosen is kept by the name of the screen's socket, in
//! `~/.config/ferro/screen.conf`, and set again at the next log on.

use crate::Res;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{self, ConnectionExt as _, NotifyMask};
use x11rb::rust_connection::RustConnection;

/// How long after the last change it looks: a plug going in says so several
/// times, and the screen's own details come a little later.
const SETTLE: Duration = Duration::from_millis(1500);

/// A socket a screen can be plugged into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub name: String,
    pub connected: bool,
    pub primary: bool,
    /// Where on the desktop it shows, and how much of it: None when off.
    pub shows: Option<(i32, i32, i32, i32)>,
    /// Whether the mode it's in is one the screen says it can show.
    pub fits: bool,
    /// The sizes the screen can show.
    pub sizes: Vec<(i32, i32)>,
    /// What it's set to, and all it can be, its own first.
    pub mode: u32,
    pub modes: Vec<Mode>,
}

/// One way a screen can be driven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub id: u32,
    pub size: (i32, i32),
    /// Pictures a second, in thousandths.
    pub rate: u32,
}

/// What a person chose for a screen: its size, and how big everything on it
/// is, in percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub size: (i32, i32),
    pub percent: i32,
}

/// The smallest the desktop gets.
pub const SMALLEST: (i32, i32) = (640, 480);
/// How big everything can be made, and the least desktop that has to leave:
/// room for the Control Panel.
pub const PERCENTS: [i32; 11] = [60, 70, 80, 90, 100, 110, 125, 150, 175, 200, 250];
const ROOM: (i32, i32) = (800, 600);

impl Choice {
    /// How big the desktop is drawn.
    pub fn area(&self) -> (i32, i32) {
        let of = |v: i32| (v * 100 + self.percent / 2) / self.percent.max(1);
        (of(self.size.0), of(self.size.1))
    }

    /// The same with everything at `percent`, if that leaves room enough
    /// and is no more than `most`.
    pub fn at(self, percent: i32, most: (i32, i32)) -> Option<Self> {
        let c = Self { percent, ..self };
        let (w, h) = c.area();
        (percent == 100 || (w >= ROOM.0 && h >= ROOM.1 && w <= most.0 && h <= most.1)).then_some(c)
    }

    /// `1920x1080 125`, as it's kept.
    fn parse(text: &str) -> Option<Self> {
        let (size, percent) = text.trim().split_once(' ')?;
        let c = Self { size: parse_size(size)?, percent: percent.trim().parse().ok()? };
        (50..=400).contains(&c.percent).then_some(c)
    }
}

/// A size as a person writes it: `1600x900`, `1600 x 900`, `1600 900`.
pub fn parse_size(text: &str) -> Option<(i32, i32)> {
    let mut n = text.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(str::parse::<i32>);
    let (w, h) = (n.next()?.ok()?, n.next()?.ok()?);
    let fits = |v: i32, least: i32| (least..=16384).contains(&v);
    (n.next().is_none() && fits(w, SMALLEST.0) && fits(h, SMALLEST.1)).then_some((w, h))
}

/// What `xrandr` is to do now the sockets are as in `now`, having been as in
/// `before`. None: nothing.
pub fn plan(before: &[Output], now: &[Output]) -> Option<Vec<String>> {
    let was_in = |o: &Output| before.iter().any(|b| b.name == o.name && b.connected);
    let mut args: Vec<String> = Vec::new();
    let mut add = |name: &str, more: &[&str]| {
        args.extend(["--output", name].iter().chain(more).map(|s| s.to_string()));
    };
    let lit: Vec<&Output> = now.iter().filter(|o| o.connected && o.shows.is_some()).collect();
    let Some(main) = lit.iter().find(|o| o.primary).or(lit.first()).copied() else {
        // No screen is on: the one just plugged in, or else any there is.
        // With none at all, it's left as it was, for when one's back.
        let new = now.iter().find(|o| o.connected && !was_in(o)).or_else(|| now.iter().find(|o| o.connected))?;
        for gone in now.iter().filter(|o| o.shows.is_some()) {
            add(&gone.name, &["--off"]);
        }
        add(&new.name, &["--auto", "--pos", "0x0", "--primary"]);
        return Some(args);
    };

    // Those pulled out go off, and what's left moves up into the corner.
    let gone: Vec<&Output> = now.iter().filter(|o| !o.connected && o.shows.is_some() && was_in(o)).collect();
    for o in &gone {
        add(&o.name, &["--off"]);
    }
    let left = lit.iter().filter_map(|o| o.shows).map(|s| s.0).min().unwrap_or(0);
    let top = lit.iter().filter_map(|o| o.shows).map(|s| s.1).min().unwrap_or(0);
    let shifted = !gone.is_empty() && (left, top) != (0, 0);
    for o in &lit {
        let (x, y, ..) = o.shows.unwrap_or_default();
        let place = format!("{}x{}", x - left, y - top);
        let mut more: Vec<&str> = Vec::new();
        // Another screen in the same socket, that can't show the old one's mode.
        if !o.fits && !o.sizes.is_empty() && before.iter().any(|b| b.name == o.name && (b.fits || !b.connected)) {
            more.push("--auto");
        }
        if shifted {
            more.extend(["--pos", &place]);
        }
        if gone.iter().any(|g| g.primary) && o.name == main.name {
            more.push("--primary");
        }
        if !more.is_empty() {
            add(&o.name, &more);
        }
    }

    // A new one shows the same as the one there is: the desktop is one
    // screen, and side by side its taskbar would stretch over both.
    let (x, y, w, h) = main.shows.unwrap_or_default();
    let (place, size) = (if shifted { format!("{}x{}", x - left, y - top) } else { format!("{x}x{y}") }, format!("{w}x{h}"));
    for o in now.iter().filter(|o| o.connected && o.shows.is_none() && !was_in(o)) {
        if o.sizes.contains(&(w, h)) {
            add(&o.name, &["--mode", &size, "--pos", &place]);
        } else {
            // At its own size, with the whole desktop scaled to it.
            add(&o.name, &["--auto", "--scale-from", &size, "--pos", &place]);
        }
    }
    (!args.is_empty()).then_some(args)
}

/// The screen the desktop's on.
fn main_of(now: &[Output]) -> Option<&Output> {
    now.iter().filter(|o| o.connected && o.shows.is_some()).max_by_key(|o| o.primary)
}

/// What `xrandr` is to do for the desktop to be as chosen.
pub fn plan_size(now: &[Output], choice: Choice) -> Option<Vec<String>> {
    let main = main_of(now)?;
    let (x, y, w, h) = main.shows?;
    let area = choice.area();
    let mut args: Vec<String> = Vec::new();
    for o in now.iter().filter(|o| o.connected) {
        let Some(at) = o.shows else { continue };
        args.extend(["--output".into(), o.name.clone()]);
        if (at.0, at.1) != (x, y) {
            // One beside it only moves over.
            let along = |v: i32, edge: i32, more: i32| if v >= edge { v + more } else { v };
            args.extend(["--pos".into(), format!("{}x{}", along(at.0, x + w, area.0 - w), along(at.1, y + h, area.1 - h))]);
            continue;
        }
        // The size chosen, or the screen's own; as it's driven now if that's
        // it already, else as fast as it goes.
        let own = o.modes.first()?;
        let size = if o.modes.iter().any(|m| m.size == choice.size) { choice.size } else { own.size };
        let mode = o
            .modes
            .iter()
            .find(|m| m.id == o.mode && m.size == size)
            .or_else(|| Some(own).filter(|m| m.size == size))
            .or_else(|| o.modes.iter().filter(|m| m.size == size).max_by_key(|m| m.rate))?;
        args.extend(["--mode".into(), format!("{:#x}", mode.id), "--pos".into(), format!("{x}x{y}")]);
        if size == area {
            args.extend(["--transform".into(), "none".into()]);
        } else {
            args.extend(["--scale-from".into(), format!("{}x{}", area.0, area.1)]);
            // A whole number of dots for each: sharp.
            let whole = size.0 % area.0 == 0 && size.1 % area.1 == 0;
            args.extend(["--filter".into(), if whole { "nearest" } else { "bilinear" }.into()]);
        }
    }
    Some(args)
}

/// The screen the desktop's on, for Display Properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Showing {
    /// Its socket's name.
    pub name: String,
    /// The size it was made with, and all it can show, smallest first.
    pub own: (i32, i32),
    pub sizes: Vec<(i32, i32)>,
    /// The biggest desktop the graphics card takes.
    pub most: (i32, i32),
    pub now: Choice,
}

/// None: a display whose size can't be set.
pub fn showing(conn: &RustConnection, root: u32) -> Res<Option<Showing>> {
    let v = conn.randr_query_version(1, 3)?.reply()?;
    if (v.major_version, v.minor_version) < (1, 3) {
        return Ok(None);
    }
    let range = conn.randr_get_screen_size_range(root)?.reply()?;
    let now = outputs(conn, root)?;
    let Some(o) = main_of(&now) else { return Ok(None) };
    let (Some(own), Some((.., w, h))) = (o.modes.first(), o.shows) else { return Ok(None) };
    let mut sizes = o.sizes.clone();
    sizes.retain(|s| s.0 >= SMALLEST.0 && s.1 >= SMALLEST.1);
    sizes.sort_unstable();
    sizes.dedup();
    let kept = kept(&o.name).filter(|c| c.area() == (w, h));
    Ok(Some(Showing {
        name: o.name.clone(),
        own: own.size,
        sizes,
        most: (i32::from(range.max_width), i32::from(range.max_height)),
        now: kept.unwrap_or(Choice { size: (w, h), percent: 100 }),
    }))
}

/// Sets the desktop's size now. Whether it is that afterwards.
pub fn set(conn: &RustConnection, root: u32, choice: Choice) -> Res<bool> {
    let Some(args) = plan_size(&outputs(conn, root)?, choice) else { return Ok(false) };
    let done = Command::new("/usr/bin/xrandr").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).status();
    if let Err(e) = done {
        eprintln!("ferro: the screen's size wasn't set: xrandr: {e}");
    }
    let (w, h) = choice.area();
    Ok(main_of(&outputs(conn, root)?).and_then(|o| o.shows).is_some_and(|s| (s.2, s.3) == (w, h)))
}

fn conf() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/ferro/screen.conf"))
}

/// What was chosen for the screen in the socket `name`.
fn kept(name: &str) -> Option<Choice> {
    let text = std::fs::read_to_string(conf()?).ok()?;
    text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == name).and_then(|(_, v)| Choice::parse(v))
}

/// Keeps `choice` for the screen in the socket `name`.
pub fn keep(name: &str, choice: Choice) -> std::io::Result<()> {
    let Some(path) = conf() else { return Ok(()) };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut text = String::from("# Each screen's size, and how big everything on it is in percent (Display Properties, Screen).\n");
    for l in old.lines().filter(|l| l.split_once('=').is_some_and(|(k, _)| k.trim() != name) && !l.starts_with('#')) {
        text.push_str(l);
        text.push('\n');
    }
    text.push_str(&format!("{name} = {}x{} {}\n", choice.size.0, choice.size.1, choice.percent));
    std::fs::write(path, text)
}

/// The size chosen for the screen the desktop's on, if it isn't that already.
fn set_as_kept(conn: &RustConnection, root: u32) -> Res<()> {
    let now = outputs(conn, root)?;
    let Some(o) = main_of(&now) else { return Ok(()) };
    if let (Some(c), Some(s)) = (kept(&o.name), o.shows) {
        if c.area() != (s.2, s.3) && !set(conn, root, c)? {
            eprintln!("ferro: the screen's size chosen in Display Properties couldn't be set");
        }
    }
    Ok(())
}

/// The sockets as they are.
fn outputs(conn: &RustConnection, root: u32) -> Res<Vec<Output>> {
    let res = conn.randr_get_screen_resources_current(root)?.reply()?;
    let primary = conn.randr_get_output_primary(root)?.reply()?.output;
    let mut all = Vec::with_capacity(res.outputs.len());
    for &id in &res.outputs {
        let info = conn.randr_get_output_info(id, res.config_timestamp)?.reply()?;
        let modes: Vec<Mode> = info
            .modes
            .iter()
            .filter_map(|id| res.modes.iter().find(|m| m.id == *id))
            .filter(|m| !m.mode_flags.contains(randr::ModeFlag::INTERLACE))
            .map(|m| Mode {
                id: m.id,
                size: (i32::from(m.width), i32::from(m.height)),
                rate: (u64::from(m.dot_clock) * 1000 / (u64::from(m.htotal) * u64::from(m.vtotal)).max(1)) as u32,
            })
            .collect();
        let mut o = Output {
            mode: 0,
            name: String::from_utf8_lossy(&info.name).into_owned(),
            connected: info.connection == randr::Connection::CONNECTED,
            primary: id == primary,
            shows: None,
            fits: true,
            sizes: res.modes.iter().filter(|m| info.modes.contains(&m.id)).map(|m| (i32::from(m.width), i32::from(m.height))).collect(),
            modes,
        };
        if info.crtc != 0 {
            let c = conn.randr_get_crtc_info(info.crtc, res.config_timestamp)?.reply()?;
            if c.mode != 0 {
                o.shows = Some((i32::from(c.x), i32::from(c.y), i32::from(c.width), i32::from(c.height)));
                o.mode = c.mode;
                o.fits = info.modes.contains(&c.mode);
            }
        }
        all.push(o);
    }
    Ok(all)
}

fn watch() -> Res<()> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    // The version has to be said first: older ones know no outputs.
    let v = conn.randr_query_version(1, 3)?.reply()?;
    if (v.major_version, v.minor_version) < (1, 3) {
        return Ok(());
    }
    conn.randr_select_input(root, NotifyMask::OUTPUT_CHANGE | NotifyMask::SCREEN_CHANGE)?.check()?;
    set_as_kept(&conn, root)?;
    let mut before = outputs(&conn, root)?;
    loop {
        let now = outputs(&conn, root)?;
        if let Some(args) = plan(&before, &now) {
            // By its place, not $PATH: at the logon screen this is root.
            match Command::new("/usr/bin/xrandr").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
                // (The window manager's finished children go by themselves,
                // so there's no telling how it went: a look afterwards does.)
                Ok(mut child) => {
                    drop(child.wait());
                    set_as_kept(&conn, root)?;
                }
                Err(e) => eprintln!("ferro: the screens weren't switched: xrandr: {e}"),
            }
        }
        before = now;
        conn.wait_for_event()?;
        let mut last = Instant::now();
        while last.elapsed() < SETTLE {
            std::thread::sleep(Duration::from_millis(100));
            while conn.poll_for_event()?.is_some() {
                last = Instant::now();
            }
        }
    }
}

/// Starts watching. Without RANDR, nothing.
pub fn start() {
    std::thread::spawn(|| {
        if let Err(e) = watch() {
            eprintln!("ferro: screens plugged in later stay off: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (i32, i32) = (1920, 1080);

    fn out(name: &str, connected: bool, shows: Option<(i32, i32, i32, i32)>) -> Output {
        Output {
            name: name.into(),
            connected,
            primary: false,
            shows,
            fits: true,
            sizes: if connected { vec![HD, (1024, 768)] } else { vec![] },
            mode: 0,
            modes: vec![],
        }
    }
    fn on(name: &str) -> Output {
        Output { primary: true, ..out(name, true, Some((0, 0, 1920, 1080))) }
    }
    fn off(name: &str) -> Output {
        out(name, true, None)
    }
    fn empty(name: &str) -> Output {
        out(name, false, None)
    }
    fn planned(before: &[Output], now: &[Output]) -> String {
        plan(before, now).unwrap_or_default().join(" ")
    }

    #[test]
    fn a_size_chosen() {
        let mode = |id, w, h, rate| Mode { id, size: (w, h), rate };
        let modes = vec![mode(0x40, 1920, 1080, 60000), mode(0x41, 1280, 720, 50000), mode(0x42, 1280, 720, 60000)];
        let a = Output { mode: 0x40, modes, ..on("A") };
        let to = |now: &[Output], w, h, percent| plan_size(now, Choice { size: (w, h), percent }).unwrap_or_default().join(" ");
        let one = std::slice::from_ref(&a);
        assert_eq!(to(one, 1920, 1080, 100), "--output A --mode 0x40 --pos 0x0 --transform none");
        assert_eq!(to(one, 1280, 720, 100), "--output A --mode 0x42 --pos 0x0 --transform none", "the faster one");
        // Not one it knows: its own, with the desktop fitted to it.
        assert_eq!(to(one, 1600, 900, 100), "--output A --mode 0x40 --pos 0x0 --scale-from 1600x900 --filter bilinear");
        assert_eq!(to(one, 1920, 1080, 125), "--output A --mode 0x40 --pos 0x0 --scale-from 1536x864 --filter bilinear");
        assert_eq!(to(one, 1920, 1080, 200), "--output A --mode 0x40 --pos 0x0 --scale-from 960x540 --filter nearest");
        // One beside it moves over; none on, nothing.
        let beside = out("B", true, Some((1920, 0, 1920, 1080)));
        assert!(to(&[a, beside], 1280, 720, 100).ends_with("--output B --pos 1280x0"));
        assert_eq!(to(&[off("A")], 1280, 720, 100), "");
    }

    #[test]
    fn sizes_written_and_read() {
        for t in ["1600x900", " 1600 x 900 ", "1600 900", "1600 by 900"] {
            assert_eq!(parse_size(t), Some((1600, 900)), "{t}");
        }
        for t in ["", "1600", "1600x", "100x100", "1600x900x2", "99999999999x900", "20000x900"] {
            assert_eq!(parse_size(t), None, "{t}");
        }
        let c = Choice { size: HD, percent: 125 };
        assert_eq!(Choice::parse(" 1920x1080 125"), Some(c));
        assert_eq!(Choice::parse("1920x1080 0"), None);
        assert_eq!(Choice::parse("1920x1080"), None);
        assert_eq!(c.area(), (1536, 864));
        assert_eq!(c.at(200, (8192, 8192)), None, "no room for the Control Panel");
        assert_eq!(c.at(60, (3000, 3000)), None, "more than the card takes");
        assert_eq!(c.at(100, (0, 0)).map(|c| c.percent), Some(100), "always");
    }

    #[test]
    fn a_cable_moved_to_another_socket() {
        let before = [on("A"), empty("B")];
        let pulled = [Output { connected: false, sizes: vec![], ..on("A") }, empty("B")];
        assert_eq!(planned(&before, &pulled), "", "no screen at all: left for when one's back");
        assert_eq!(planned(&pulled, &before), "", "back in the same socket");
        let moved = [pulled[0].clone(), off("B")];
        let switch = "--output A --off --output B --auto --pos 0x0 --primary";
        assert_eq!(planned(&pulled, &moved), switch);
        assert_eq!(planned(&before, &moved), switch, "both at once");
    }

    #[test]
    fn a_screen_beside_the_one_there_is() {
        let before = [on("A"), empty("B")];
        assert_eq!(planned(&before, &[on("A"), off("B")]), "--output B --mode 1920x1080 --pos 0x0");
        let small = Output { sizes: vec![(1366, 768)], ..off("B") };
        assert_eq!(planned(&before, &[on("A"), small]), "--output B --auto --scale-from 1920x1080 --pos 0x0");
        let both = [on("A"), Output { primary: false, ..on("B") }];
        assert_eq!(planned(&before, &both), "", "already on: as it is");
        let pulled = [on("A"), Output { connected: false, sizes: vec![], ..both[1].clone() }];
        assert_eq!(planned(&both, &pulled), "--output B --off");
    }

    #[test]
    fn a_screen_turned_off_stays_off() {
        let now = [on("A"), off("B")];
        assert_eq!(planned(&now, &now), "");
        assert_eq!(planned(&[], &[]), "");
        // Unless it's the only one: as the desktop starts, X turns on none
        // of a second card's.
        let dark = [empty("A"), off("B")];
        assert_eq!(planned(&dark, &dark), "--output B --auto --pos 0x0 --primary");
    }

    #[test]
    fn the_left_one_of_two_pulled_out() {
        let right = out("B", true, Some((1920, 0, 1920, 1080)));
        let pulled = Output { connected: false, sizes: vec![], ..on("A") };
        assert_eq!(planned(&[on("A"), right.clone()], &[pulled, right]), "--output A --off --output B --pos 0x0 --primary");
    }

    #[test]
    fn another_screen_in_the_same_socket() {
        let other = Output { fits: false, sizes: vec![(1366, 768)], ..on("A") };
        assert_eq!(planned(&[on("A")], std::slice::from_ref(&other)), "--output A --auto");
        assert_eq!(planned(std::slice::from_ref(&other), std::slice::from_ref(&other)), "", "not again and again");
    }
}
