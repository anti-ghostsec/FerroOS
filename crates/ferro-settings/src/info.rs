//! The Info page (ferro-settings --info): which FerroOS this is, whether it
//! waits for a restart, and what the computer is made of. Read from the
//! computer itself, nothing is looked up or sent. No names, addresses or
//! serial numbers, so what Copy takes is fit to show someone.

use ferro_gfx::{color, ellipsize, text_width, Bevel, Rect, Surface, GLYPH_W};
use ferro_ui::{Key, Keymap, Res};
use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::process::{Command, Stdio};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const W: i32 = 640;
const ROW_H: i32 = 24;
const TOP: i32 = 12;
const VALUE_X: i32 = 170;
const RELEASE: &str = "/usr/local/share/ferro/release";

pub struct Row {
    pub name: &'static str,
    pub said: String,
    /// Something to do about it: shown in red.
    pub look: bool,
}

fn row(name: &'static str, said: impl Into<String>) -> Row {
    Row { name, said: said.into(), look: false }
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default().trim().to_owned()
}

/// The FerroOS installed ("v1.0.148").
pub fn version() -> String {
    let v = read(RELEASE);
    if v.is_empty() {
        "not known".into()
    } else {
        v
    }
}

/// "3 days, 4 hours", "2 hours, 5 minutes".
fn how_long(secs: u64) -> String {
    let n = |n: u64, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    match (secs / 86400, secs / 3600 % 24, secs / 60 % 60) {
        (0, 0, m) => n(m, "minute"),
        (0, h, m) => format!("{}, {}", n(h, "hour"), n(m, "minute")),
        (d, h, _) => format!("{}, {}", n(d, "day"), n(h, "hour")),
    }
}

/// "7.4 GB", from KB.
fn gb(kb: u64) -> String {
    format!("{:.1} GB", kb as f64 / 1_048_576.0)
}

fn field(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':')?.split_whitespace().next()?.parse().ok())
}

/// Whether the desktop (mouse, taskbar, Task Manager) has its own share of memory
/// (heavy/ferro-reserve): `high` is what programs are held to, `desktop` what
/// the desktop's share holds (none: it isn't running in it yet).
fn reserve(high: &str, desktop: &str, total_kb: u64) -> (&'static str, bool) {
    let held = high.trim().parse::<u64>().is_ok_and(|h| h / 1024 < total_kb);
    let inside = desktop.trim().parse::<u64>().is_ok_and(|b| b > 0);
    match (held, inside) {
        (true, true) => ("On", false),
        (true, false) => ("Partly on: restart to finish", true),
        (false, true) => ("Off: programs can fill all the memory", true),
        (false, false) => ("Off until you restart", true),
    }
}

/// The computer's own name from its firmware ("LENOVO ThinkPad T14"), or its
/// board's where the maker left that empty, as on one put together at home.
fn model(vendor: &str, product: &str, version: &str, board_vendor: &str, board: &str) -> String {
    const EMPTY: [&str; 7] = ["system product name", "system version", "to be filled by o.e.m.", "default string", "not specified", "o.e.m.", "none"];
    let real = |s: &str| !s.is_empty() && !EMPTY.contains(&s.to_ascii_lowercase().as_str());
    // Lenovo's product name is a number; its version says what it is.
    let product = if vendor.eq_ignore_ascii_case("lenovo") && real(version) { version } else { product };
    let (maker, what) = if real(product) { (vendor, product) } else { (board_vendor, board) };
    match (real(maker) && !what.starts_with(maker), real(what)) {
        (true, true) => format!("{maker} {what}"),
        (false, true) => what.to_owned(),
        _ => "not known".into(),
    }
}

/// The processor's name, and its cores.
fn processor(cpuinfo: &str, threads: usize) -> String {
    let get = |key: &str| cpuinfo.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim()));
    let name = get("model name").unwrap_or("not known").replace("(R)", "").replace("(TM)", "").split_whitespace().collect::<Vec<_>>().join(" ");
    // Each processor numbers its own cores, and a big computer has several.
    let mut cores = std::collections::HashSet::new();
    let mut socket = "";
    for (k, v) in cpuinfo.lines().filter_map(|l| l.split_once(':')) {
        match k.trim() {
            "physical id" => socket = v,
            "core id" => _ = cores.insert((socket, v)),
            _ => {}
        }
    }
    match cores.len() {
        0 => name,
        c if c != threads => format!("{name} ({c} cores, {threads} threads)"),
        c => format!("{name} ({c} cores)"),
    }
}

/// The graphics cards in `lspci -mm`'s list: the name people know it by.
fn graphics(lspci: &str) -> Vec<String> {
    lspci
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('"').collect();
            let (class, maker, name) = (f.get(1)?, f.get(3)?, f.get(5)?);
            if !["VGA", "3D", "Display"].iter().any(|c| class.starts_with(c)) {
                return None;
            }
            // "TU116 [GeForce GTX 1660]": what's in the brackets.
            let name = name.rsplit_once('[').map_or(*name, |(_, n)| n.trim_end_matches(']'));
            Some(format!("{} {name}", maker.split_whitespace().next()?))
        })
        .collect()
}

fn output(program: &str, args: &[&str]) -> String {
    Command::new(program).args(args).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

fn rows(screen: (i32, i32)) -> Vec<Row> {
    let mem = read("/proc/meminfo");
    let total = field(&mem, "MemTotal").unwrap_or(0);
    let used = total.saturating_sub(field(&mem, "MemAvailable").unwrap_or(0));
    let up: u64 = read("/proc/uptime").split('.').next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // Put in place after the computer started: what's running is still the old.
    let updated = std::fs::metadata(RELEASE).map_or(0, |m| m.ctime().max(0) as u64);
    let waits = updated > now.saturating_sub(up);
    let group = |name: &str| read(&format!("/sys/fs/cgroup/{name}"));
    let (kept, look) = reserve(&group("user.slice/memory.high"), &group("ferrodesktop.slice/memory.current"), total);
    let dmi = |name: &str| read(&format!("/sys/class/dmi/id/{name}"));
    let threads = std::fs::read_to_string("/proc/cpuinfo").map_or(0, |c| c.lines().filter(|l| l.starts_with("processor")).count());
    let df = output("df", &["-k", "--output=size,avail", "/"]);
    let disk: Vec<u64> = df.lines().nth(1).unwrap_or("").split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let swap = field(&mem, "SwapTotal").unwrap_or(0);
    // Kept in memory (heavy/ferro-compress), not on a disk.
    let compressed = read("/proc/swaps").contains("/dev/zram0");

    let mut rows = vec![
        row("FerroOS", version()),
        Row { name: "Restart", said: if waits { "Needed: updated since the computer started" } else { "Not needed" }.into(), look: waits },
        row("On for", how_long(up)),
        Row { name: "System reserve", said: kept.into(), look },
        row("Debian", read("/etc/debian_version")),
        row("Kernel", read("/proc/sys/kernel/osrelease")),
        row("Computer", model(&dmi("sys_vendor"), &dmi("product_name"), &dmi("product_version"), &dmi("board_vendor"), &dmi("board_name"))),
        row("Processor", processor(&read("/proc/cpuinfo"), threads)),
    ];
    rows.extend(graphics(&output("lspci", &["-mm"])).into_iter().map(|g| row("Graphics", g)));
    rows.push(row("Memory", format!("{}, {} in use", gb(total), gb(used))));
    rows.push(row(
        if compressed { "Compressed" } else { "Swap" },
        if swap == 0 { "None".into() } else { format!("{}, {} in use", gb(swap), gb(swap - field(&mem, "SwapFree").unwrap_or(0).min(swap))) },
    ));
    if let [size, free] = disk[..] {
        rows.push(row("Disk", format!("{}, {} free", gb(size), gb(free))));
    }
    rows.push(row("Screen", format!("{} x {}", screen.0, screen.1)));
    rows
}

/// What Copy takes: a line for each.
fn as_text(rows: &[Row]) -> String {
    rows.iter().map(|r| format!("{}: {}\n", r.name, r.said)).collect()
}

fn copy(text: &str) -> bool {
    let Ok(mut child) = Command::new("xclip").args(["-selection", "clipboard", "-in"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn() else {
        return false;
    };
    child.stdin.take().is_some_and(|mut i| i.write_all(text.as_bytes()).is_ok()) && child.wait().is_ok_and(|s| s.success())
}

fn height(n: usize) -> i32 {
    TOP + n as i32 * ROW_H + 16 + 26 + 24
}

fn copy_button(n: usize) -> Rect {
    Rect::new(W - 12 - 100, height(n) - 38, 100, 26)
}

fn updates_button(n: usize) -> Rect {
    Rect::new(W - 12 - 100 - 8 - 120, height(n) - 38, 120, 26)
}

fn draw(s: &mut Surface, rows: &[Row], copied: Option<bool>) {
    let n = rows.len();
    s.fill(Rect::new(0, 0, W, height(n)), color::FACE);
    let list = Rect::new(10, TOP - 4, W - 20, n as i32 * ROW_H + 10);
    s.fill(list, color::WHITE);
    s.bevel(list, Bevel::Sunken);
    let room = ((s.place(list).w - VALUE_X) / GLYPH_W) as usize;
    for (i, r) in rows.iter().enumerate() {
        let y = TOP + i as i32 * ROW_H + 8;
        s.text_bold(22, y, r.name, color::BLACK);
        s.text(VALUE_X, y, &ellipsize(&r.said, room), if r.look { color::RED } else { color::BLACK });
    }
    if let Some(ok) = copied {
        s.text(14, copy_button(n).y + 9, if ok { "Copied: paste it anywhere" } else { "Couldn't copy" }, color::BLACK);
    }
    ferro_ui::button(s, updates_button(n), "Updates...", true);
    ferro_ui::button(s, copy_button(n), "Copy", true);
}

pub fn run() -> Res<()> {
    let (conn, n) = RustConnection::connect(None)?;
    let screen = conn.setup().roots[n].clone();
    let size = (i32::from(screen.width_in_pixels), i32::from(screen.height_in_pixels));
    let mut list = rows(size);
    let h = height(list.len());
    let (win, gc) = (conn.generate_id()?, conn.generate_id()?);
    let mask = EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE;
    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        ((size.0 - W) / 2) as i16,
        ((size.1 - h) / 2) as i16,
        W as u16,
        h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new().background_pixel(color::FACE).event_mask(mask),
    )?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;
    let atom = |name: &[u8]| -> Res<Atom> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
    let (wm_protocols, wm_delete) = (atom(b"WM_PROTOCOLS")?, atom(b"WM_DELETE_WINDOW")?);
    let title = "Info";
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    conn.change_property8(PropMode::REPLACE, win, atom(b"_NET_WM_NAME")?, atom(b"UTF8_STRING")?, title.as_bytes())?;
    conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete])?;
    let fit = ferro_ui::Fit::new(&conn, win, "ferro-settings-info", (W, h))?;
    conn.map_window(win)?;
    conn.flush()?;
    let keymap = Keymap::load(&conn)?;
    let mut copied = None;
    let paint = |list: &[Row], copied: Option<bool>| -> Res<()> {
        let mut s = fit.surface(&[(0, &[(260, 390)])], &[(TOP, TOP + list.len() as i32 * ROW_H)]);
        draw(&mut s, list, copied);
        fit.show(&conn, gc, screen.root_depth, &s)
    };
    loop {
        match fit.event(conn.wait_for_event()?) {
            Event::Expose(e) if e.count == 0 => paint(&list, copied)?,
            Event::FocusIn(_) => {
                let new = rows(size);
                // (The window has the room it opened with.)
                if new.len() == list.len() {
                    list = new;
                }
                paint(&list, copied)?;
            }
            Event::ClientMessage(cm) if cm.data.as_data32()[0] == wm_delete => return Ok(()),
            Event::ButtonPress(b) if b.detail == 1 => {
                let (x, y) = (i32::from(b.event_x), i32::from(b.event_y));
                if copy_button(list.len()).contains(x, y) {
                    copied = Some(copy(&as_text(&list)));
                    paint(&list, copied)?;
                } else if updates_button(list.len()).contains(x, y) {
                    super::launch("ferro-updates --settings");
                }
            }
            Event::KeyPress(k) if keymap.typed(&k) == Key::Escape => return Ok(()),
            _ => {}
        }
    }
}

/// The version, for the Control Panel's own window.
pub fn draw_version(s: &mut Surface, right: i32, y: i32, version: &str) {
    let text = format!("FerroOS {version}");
    s.text(right - text_width(&text), y, &text, color::BLACK);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_whether_the_mouse_is_safe() {
        assert_eq!(reserve("7000000000\n", "90000000\n", 8_000_000), ("On", false));
        assert_eq!(reserve("max", "0", 8_000_000), ("Off until you restart", true));
        assert_eq!(reserve("", "", 8_000_000), ("Off until you restart", true));
        assert!(reserve("7000000000", "0", 8_000_000).0.starts_with("Partly"));
        // A limit above what there is limits nothing.
        assert!(reserve("45945176064", "90000000", 32_034_144).0.starts_with("Off"));
    }

    #[test]
    fn names_the_computer() {
        assert_eq!(model("LENOVO", "20W0004", "ThinkPad T14", "LENOVO", "20W0004"), "LENOVO ThinkPad T14");
        assert_eq!(model("HP", "HP Laptop 15", "", "HP", "8706"), "HP Laptop 15");
        assert_eq!(model("ASUS", "System Product Name", "System Version", "ASUSTeK", "PRIME B650"), "ASUSTeK PRIME B650");
        assert_eq!(model("", "", "", "", ""), "not known");
    }

    #[test]
    fn names_its_parts() {
        let cpus = |sockets: usize, cores: usize, threads: usize| -> String {
            let one = |t: usize| {
                format!(
                    "processor\t: {t}\nmodel name\t: Intel(R) Core(TM) i5\nphysical id\t: {}\ncore id\t\t: {}\n\n",
                    t % sockets,
                    t / sockets % cores
                )
            };
            (0..threads).map(one).collect()
        };
        assert_eq!(processor(&cpus(1, 4, 8), 8), "Intel Core i5 (4 cores, 8 threads)");
        assert_eq!(processor(&cpus(1, 4, 4), 4), "Intel Core i5 (4 cores)");
        assert_eq!(processor(&cpus(8, 128, 2048), 2048), "Intel Core i5 (1024 cores, 2048 threads)");
        let pci = "00:1f.3 \"Audio device\" \"Intel Corporation\" \"Audio\" -r01\n\
                   03:00.0 \"VGA compatible controller\" \"NVIDIA Corporation\" \"TU116 [GeForce GTX 1660]\" -ra1 \"MSI\" \"Device 3792\"\n\
                   0a:00.0 \"VGA compatible controller\" \"Intel Corporation\" \"UHD Graphics\" -rcb \"x\" \"y\"\n";
        assert_eq!(graphics(pci), ["NVIDIA GeForce GTX 1660", "Intel UHD Graphics"]);
    }

    #[test]
    fn says_times_and_sizes_in_words() {
        assert_eq!(how_long(59), "0 minutes");
        assert_eq!(how_long(3 * 3600 + 60), "3 hours, 1 minute");
        assert_eq!(how_long(86400 + 7200), "1 day, 2 hours");
        assert_eq!(gb(7_759_462), "7.4 GB");
    }

    #[test]
    fn everything_fits() {
        let room = ((W - 20 - VALUE_X) / GLYPH_W) as usize;
        for (high, desk) in [("1", "1"), ("1", "0"), ("max", "1"), ("max", "0")] {
            assert!(reserve(high, desk, 1000).0.len() <= room);
        }
        assert!(updates_button(12).x > 14 + text_width("Copied: paste it anywhere"));
        assert_eq!(as_text(&[row("FerroOS", "v1.0.148"), row("Swap", "None")]), "FerroOS: v1.0.148\nSwap: None\n");
    }
}
