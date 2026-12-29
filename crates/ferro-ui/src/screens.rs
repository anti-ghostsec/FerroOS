//! Screens plugged in, pulled out or moved to another socket while the
//! computer's on. Without this nothing turned a newly plugged-in screen on:
//! X only does that as it starts, and then not for a second graphics card.
//!
//! It runs on a thread of its own with a connection of its own, waits for
//! the display to say its sockets changed (RANDR), and has `xrandr` do the
//! switching. A screen turned off on purpose stays off: only one that's just
//! been plugged in is turned on, or any there is if no screen would be left.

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

/// The sockets as they are.
fn outputs(conn: &RustConnection, root: u32) -> Res<Vec<Output>> {
    let res = conn.randr_get_screen_resources_current(root)?.reply()?;
    let primary = conn.randr_get_output_primary(root)?.reply()?.output;
    let mut all = Vec::with_capacity(res.outputs.len());
    for &id in &res.outputs {
        let info = conn.randr_get_output_info(id, res.config_timestamp)?.reply()?;
        let mut o = Output {
            name: String::from_utf8_lossy(&info.name).into_owned(),
            connected: info.connection == randr::Connection::CONNECTED,
            primary: id == primary,
            shows: None,
            fits: true,
            sizes: res.modes.iter().filter(|m| info.modes.contains(&m.id)).map(|m| (i32::from(m.width), i32::from(m.height))).collect(),
        };
        if info.crtc != 0 {
            let c = conn.randr_get_crtc_info(info.crtc, res.config_timestamp)?.reply()?;
            if c.mode != 0 {
                o.shows = Some((i32::from(c.x), i32::from(c.y), i32::from(c.width), i32::from(c.height)));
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
    let mut before = outputs(&conn, root)?;
    loop {
        let now = outputs(&conn, root)?;
        if let Some(args) = plan(&before, &now) {
            // By its place, not $PATH: at the logon screen this is root.
            match Command::new("/usr/bin/xrandr").args(&args).stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
                // (The window manager's finished children go by themselves,
                // so there's no telling how it went: a look afterwards does.)
                Ok(mut child) => drop(child.wait()),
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
        Output { name: name.into(), connected, primary: false, shows, fits: true, sizes: if connected { vec![HD, (1024, 768)] } else { vec![] } }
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
