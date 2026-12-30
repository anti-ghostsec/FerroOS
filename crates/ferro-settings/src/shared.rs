//! The Shared Drive page (ferro-settings --shared): turning it on, this
//! PC's name, whether this network is home, the folders this PC shares and
//! the PCs paired with it, and pairing another. Everything is done by
//! ferro-shared itself (its settings are the person's own, in
//! ~/.config/ferro/shared): this window only shows them and asks it.

use ferro_gfx::{color, ellipsize, Bands, Bevel, Rect, Surface, Zones, GLYPH_H, GLYPH_W};
use ferro_ui::{Key, Keymap, Res};
use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const W: i32 = 600;
const H: i32 = 470;
const TOOL: &str = "ferro-shared";
const ROW_H: i32 = 18;
const SHARE_ROWS: usize = 6;
const PC_ROWS: usize = 4;
const SHARE_LIST: Rect = Rect::new(20, 142, W - 40, ROW_H * SHARE_ROWS as i32 + 4);
const PC_LIST: Rect = Rect::new(20, 304, W - 40, ROW_H * PC_ROWS as i32 + 4);
const FOLDER_ROWS: usize = 15;
const FOLDER_LIST: Rect = Rect::new(20, 106, W - 40, ROW_H * FOLDER_ROWS as i32 + 4);
const GREEN: u32 = 0x008000;

/// What takes up the room of a bigger window, for what's shown in it.
fn spread(p: &Pairing) -> (Zones<'static>, Bands<'static>) {
    const EDGE: Bands = &[(W - 25, W - 5)];
    match p {
        Pairing::No => {
            (&[(0, EDGE), (120, &[(250, 400)])], &[(SHARE_LIST.y + 2, SHARE_LIST.y + SHARE_LIST.h - 2), (PC_LIST.y + 2, PC_LIST.y + PC_LIST.h - 2)])
        }
        Pairing::Adding => (&[(0, &[(100, 560)]), (380, &[(285, 295)])], &[(FOLDER_LIST.y + 2, FOLDER_LIST.y + FOLDER_LIST.h - 2)]),
        _ => (&[(0, EDGE), (400, &[(250, 480)])], &[(200, 400)]),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shared {
    pub name: String,
    pub path: String,
    pub writable: bool,
}

/// The settings as ferro-shared keeps them, and which PCs are there now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub on: bool,
    pub name: String,
    pub home: bool,
    pub shares: Vec<Shared>,
    pub pcs: Vec<(String, bool)>,
}

fn dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default();
    base.join("ferro").join("shared")
}

/// The shares file's lines: `ro|rw`, name, folder, a tab between.
pub fn parse_shares(text: &str) -> Vec<Shared> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(3, '\t').collect();
            (f.len() == 3).then(|| Shared { writable: f[0] == "rw", name: f[1].to_owned(), path: f[2].to_owned() })
        })
        .collect()
}

/// The paired PCs' names (the third field of each line), and whether each
/// is there now (the drive's status file: "home" or "away", then those there).
pub fn parse_pcs(peers: &str, status: &str) -> Vec<(String, bool)> {
    let there: Vec<&str> = status.lines().skip(1).collect();
    peers.lines().filter_map(|l| l.split('\t').nth(2)).map(|n| (n.to_owned(), there.contains(&n))).collect()
}

fn read_info() -> Info {
    let d = dir();
    let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap_or_default();
    let run = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_default();
    let status = std::fs::read_to_string(run.join("ferro-shared.status")).unwrap_or_default();
    // Whether this network is home: ferro-shared knows (it's the router's
    // hardware address, never shown).
    let out =
        Command::new(TOOL).arg("status").stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    Info {
        on: !d.join("off").exists(),
        name: read("name").trim().to_owned(),
        home: out.lines().any(|l| l == "This network: home"),
        shares: parse_shares(&read("shares")),
        pcs: parse_pcs(&read("peers"), &status),
    }
}

/// Runs ferro-shared with these words; what went wrong, if anything.
fn ask(args: &[&str]) -> Option<String> {
    match Command::new(TOOL).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output() {
        Ok(o) if o.status.success() => None,
        Ok(o) => Some(String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("ferro-shared: ").to_owned()),
        Err(_) => Some("ferro-shared isn't installed".into()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ctl {
    On,
    NameField,
    Rename,
    Home,
    Share(usize),
    Changes(usize),
    StopSharing,
    AddFolder,
    Pc(usize),
    Pair,
    Unpair,
    Close,
    // Pairing
    ShowCode,
    TypeCode,
    CodeField,
    Join,
    Back,
    // Choosing a folder to share
    Up,
    Folder(usize),
    Writable,
    ShareIt,
}

#[derive(Clone, Debug, PartialEq)]
enum Pairing {
    No,
    Choose,
    Showing,
    Typing,
    /// Not pairing: choosing a folder to share.
    Adding,
}

/// The folders in `dir` to choose from: not hidden ones, by name.
fn folders_in(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

fn folder_row(i: usize) -> Rect {
    Rect::new(FOLDER_LIST.x + 2, FOLDER_LIST.y + 2 + i as i32 * ROW_H, FOLDER_LIST.w - 4, ROW_H)
}

fn share_row(i: usize) -> Rect {
    Rect::new(SHARE_LIST.x + 2, SHARE_LIST.y + 2 + i as i32 * ROW_H, SHARE_LIST.w - 4, ROW_H)
}

fn pc_row(i: usize) -> Rect {
    Rect::new(PC_LIST.x + 2, PC_LIST.y + 2 + i as i32 * ROW_H, PC_LIST.w - 4, ROW_H)
}

fn controls(p: &Page) -> Vec<(Rect, Ctl)> {
    let back = (Rect::new(W - 110, H - 36, 90, 26), Ctl::Back);
    match p.pairing {
        Pairing::No => {}
        Pairing::Choose => {
            return vec![(Rect::new(40, 120, 230, 26), Ctl::ShowCode), (Rect::new(290, 120, 260, 26), Ctl::TypeCode), back];
        }
        Pairing::Showing => return vec![back],
        Pairing::Typing => return vec![(Rect::new(40, 120, 200, 22), Ctl::CodeField), (Rect::new(250, 118, 90, 26), Ctl::Join), back],
        Pairing::Adding => {
            let mut v = vec![(Rect::new(20, 78, 70, 22), Ctl::Up)];
            for i in 0..p.folders.len().saturating_sub(p.scroll).min(FOLDER_ROWS) {
                v.push((folder_row(i), Ctl::Folder(p.scroll + i)));
            }
            v.push((Rect::new(20, 392, 260, 18), Ctl::Writable));
            v.push((Rect::new(300, 388, 170, 26), Ctl::ShareIt));
            v.push(back);
            return v;
        }
    }
    let mut v = vec![
        (Rect::new(24, 44, 300, 18), Ctl::On),
        (Rect::new(150, 68, 200, 20), Ctl::NameField),
        (Rect::new(360, 67, 90, 22), Ctl::Rename),
        (Rect::new(360, 93, 190, 22), Ctl::Home),
    ];
    for i in 0..p.info.shares.len().min(SHARE_ROWS) {
        let r = share_row(i);
        v.push((Rect::new(r.right() - 162, r.y, 160, r.h), Ctl::Changes(i)));
        v.push((Rect::new(r.x, r.y, r.w - 164, r.h), Ctl::Share(i)));
    }
    v.push((Rect::new(20, 256, 130, 22), Ctl::AddFolder));
    v.push((Rect::new(W - 130, 256, 110, 22), Ctl::StopSharing));
    for i in 0..p.info.pcs.len().min(PC_ROWS) {
        v.push((pc_row(i), Ctl::Pc(i)));
    }
    v.push((Rect::new(20, 384, 120, 24), Ctl::Pair));
    v.push((Rect::new(150, 384, 90, 24), Ctl::Unpair));
    v.push((Rect::new(W - 110, H - 36, 90, 26), Ctl::Close));
    v
}

fn checkbox(s: &mut Surface, r: Rect, label: &str, on: bool) {
    s.placed(r, |s, r| checkbox_at(s, r, label, on));
}

fn checkbox_at(s: &mut Surface, r: Rect, label: &str, on: bool) {
    let b = Rect::new(r.x, r.y + (r.h - 13) / 2, 13, 13);
    s.fill(b, color::WHITE);
    s.bevel(b, Bevel::Sunken);
    if on {
        s.text(b.x + 3, b.y + 3, "x", color::BLACK);
    }
    s.text(r.x + 20, r.y + (r.h - GLYPH_H) / 2, label, color::BLACK);
}

struct Page {
    info: Info,
    name: String,
    editing: Option<Ctl>,
    share_sel: Option<usize>,
    pc_sel: Option<usize>,
    said: String,
    bad: bool,
    pairing: Pairing,
    code: String,
    child: Option<Child>,
    out: Arc<Mutex<Vec<String>>>,
    /// Choosing a folder: where, what's in it, which is picked, how far
    /// down the list is, and whether others may change it.
    browse: PathBuf,
    folders: Vec<String>,
    folder_sel: Option<usize>,
    scroll: usize,
    writable: bool,
}

impl Page {
    fn new() -> Page {
        let info = read_info();
        Page {
            name: info.name.clone(),
            info,
            editing: None,
            share_sel: None,
            pc_sel: None,
            said: String::new(),
            bad: false,
            pairing: Pairing::No,
            code: String::new(),
            child: None,
            out: Arc::new(Mutex::new(Vec::new())),
            browse: PathBuf::new(),
            folders: Vec::new(),
            folder_sel: None,
            scroll: 0,
            writable: false,
        }
    }

    fn browse_to(&mut self, dir: PathBuf) {
        self.folders = folders_in(&dir);
        self.browse = dir;
        self.folder_sel = None;
        self.scroll = 0;
    }

    /// The folder Share this folder shares: the one picked, or the one open.
    fn chosen(&self) -> PathBuf {
        match self.folder_sel.and_then(|i| self.folders.get(i)) {
            Some(n) => self.browse.join(n),
            None => self.browse.clone(),
        }
    }

    fn reload(&mut self) {
        self.info = read_info();
        if self.editing != Some(Ctl::NameField) {
            self.name = self.info.name.clone();
        }
        self.share_sel = self.share_sel.filter(|&i| i < self.info.shares.len());
        self.pc_sel = self.pc_sel.filter(|&i| i < self.info.pcs.len());
    }

    fn result(&mut self, r: Option<String>, ok: &str) {
        match r {
            None => {
                self.said = ok.to_owned();
                self.bad = false;
            }
            Some(e) => {
                self.said = e;
                self.bad = true;
            }
        }
        self.reload();
    }

    fn stop_child(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// Starts ferro-shared pair or join, its output gathered as it comes.
    fn start(&mut self, args: &[&str]) {
        self.stop_child();
        self.out = Arc::new(Mutex::new(Vec::new()));
        match Command::new(TOOL).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(mut c) => {
                for pipe in [
                    c.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
                    c.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
                ]
                .into_iter()
                .flatten()
                {
                    let out = self.out.clone();
                    std::thread::spawn(move || {
                        for line in std::io::BufReader::new(pipe).lines().map_while(Result::ok) {
                            out.lock().unwrap().push(line);
                        }
                    });
                }
                self.child = Some(c);
            }
            Err(_) => self.result(Some("ferro-shared isn't installed".into()), ""),
        }
    }

    /// While pairing: whether it's ended, and how. True if anything changed.
    fn poll(&mut self) -> bool {
        let Some(c) = self.child.as_mut() else { return false };
        match c.try_wait() {
            Ok(Some(status)) => {
                self.child = None;
                std::thread::sleep(Duration::from_millis(50));
                let lines = self.out.lock().unwrap().clone();
                let last = lines.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default();
                let last = last.trim_start_matches("ferro-shared: ").to_owned();
                self.pairing = Pairing::No;
                self.code.clear();
                self.result((!status.success()).then_some(last.clone()), &last);
                true
            }
            Ok(None) => false,
            Err(_) => false,
        }
    }

    /// The code shown, once ferro-shared pair has said it.
    fn shown_code(&self) -> Option<String> {
        self.out.lock().unwrap().iter().find_map(|l| l.strip_prefix("On the other PC, type this code: ").map(str::to_owned))
    }
}

fn draw(s: &mut Surface, p: &Page) {
    s.fill(Rect::new(0, 0, W, H), color::FACE);
    let (head, c) = if p.info.on { ("The Shared Drive is on", GREEN) } else { ("The Shared Drive is off", color::RED) };
    s.text_bold(14, 10, head, c);
    s.text(14, 24, "Folders shared between your own PCs, shown on each of them as one drive.", color::BLACK);
    let ctl = controls(p);
    let at = |c: Ctl| ctl.iter().find(|(_, k)| *k == c).map(|(r, _)| *r).unwrap_or_default();
    match p.pairing {
        Pairing::Choose => {
            s.text_bold(40, 70, "Pair this PC with another of yours", color::BLACK);
            s.text(40, 88, "Both must be on this home network. One shows a code, the other types it.", color::BLACK);
            ferro_ui::button(s, at(Ctl::ShowCode), "Show a code on this PC", true);
            ferro_ui::button(s, at(Ctl::TypeCode), "Type the code another PC shows", true);
            ferro_ui::button(s, at(Ctl::Back), "Back", true);
            return draw_said(s, p);
        }
        Pairing::Showing => {
            s.text_bold(40, 70, "On the other PC, type this code:", color::BLACK);
            match p.shown_code() {
                Some(code) => {
                    // Big and clear: each digit drawn twice over, spaced out.
                    let mut x = 60;
                    for ch in code.chars() {
                        let t = ch.to_string();
                        s.text_bold(x, 100, &t, color::NAVY);
                        s.text_bold(x + 1, 101, &t, color::NAVY);
                        x += GLYPH_W * 3;
                    }
                    s.text(40, 130, "It's good for five minutes, and for one try. Waiting for the other PC...", color::BLACK);
                }
                None => {
                    s.text(40, 100, "Making a code...", color::BLACK);
                }
            }
            ferro_ui::button(s, at(Ctl::Back), "Cancel", true);
            return draw_said(s, p);
        }
        Pairing::Typing => {
            s.text_bold(40, 70, "Type the code the other PC shows:", color::BLACK);
            ferro_ui::text_field(s, at(Ctl::CodeField), &p.code, p.child.is_none());
            ferro_ui::default_button(s, at(Ctl::Join), "Pair", p.child.is_none() && p.code.chars().filter(char::is_ascii_digit).count() == 8);
            if p.child.is_some() {
                s.text(40, 150, "Pairing...", color::BLACK);
            }
            ferro_ui::button(s, at(Ctl::Back), if p.child.is_some() { "Cancel" } else { "Back" }, true);
            return draw_said(s, p);
        }
        Pairing::Adding => {
            s.text_bold(20, 44, "Choose a folder to share", color::BLACK);
            s.text(20, 60, &ellipsize(&p.browse.display().to_string(), (s.place(FOLDER_LIST).w / GLYPH_W) as usize), color::BLACK);
            ferro_ui::button(s, at(Ctl::Up), "Up", p.browse.parent().is_some());
            s.text(100, 84, "Click a folder to pick it, click it again to open it.", color::SHADOW);
            s.fill(FOLDER_LIST, color::WHITE);
            s.bevel(FOLDER_LIST, Bevel::Sunken);
            if p.folders.is_empty() {
                s.text(28, FOLDER_LIST.y + 6, "No folders in here.", color::SHADOW);
            }
            for (i, name) in p.folders.iter().skip(p.scroll).take(FOLDER_ROWS).enumerate() {
                let r = folder_row(i);
                let y = r.y + (r.h - GLYPH_H) / 2;
                let label = ellipsize(name, ((s.place(r).w - 8) / GLYPH_W) as usize);
                if p.folder_sel == Some(p.scroll + i) {
                    s.fill(r, color::NAVY);
                    s.text(r.x + 4, y, &label, color::WHITE);
                } else {
                    s.text(r.x + 4, y, &label, color::BLACK);
                }
            }
            checkbox(s, at(Ctl::Writable), "Others may change what's in it", p.writable);
            ferro_ui::default_button(s, at(Ctl::ShareIt), "Share this folder", true);
            ferro_ui::button(s, at(Ctl::Back), "Back", true);
            return draw_said(s, p);
        }
        Pairing::No => {}
    }
    checkbox(s, at(Ctl::On), "Turn on the Shared Drive", p.info.on);
    s.text(24, 72, "This PC's name:", color::BLACK);
    ferro_ui::text_field(s, at(Ctl::NameField), &p.name, p.editing == Some(Ctl::NameField));
    ferro_ui::button(s, at(Ctl::Rename), "Rename", p.name.trim() != p.info.name && !p.name.trim().is_empty());
    s.text(24, 98, "This network:", color::BLACK);
    if p.info.home {
        s.text_bold(150, 98, "Home", GREEN);
    } else {
        s.text_bold(150, 98, "Not home: off here", color::RED);
    }
    ferro_ui::button(s, at(Ctl::Home), if p.info.home { "It isn't home" } else { "Mark this network as home" }, true);

    s.group_box(Rect::new(10, 124, W - 20, 160), "Folders this PC shares");
    s.fill(SHARE_LIST, color::WHITE);
    s.bevel(SHARE_LIST, Bevel::Sunken);
    if p.info.shares.is_empty() {
        s.text(28, SHARE_LIST.y + 6, "None yet.", color::SHADOW);
    }
    for (i, sh) in p.info.shares.iter().take(SHARE_ROWS).enumerate() {
        let r = share_row(i);
        let y = r.y + (r.h - GLYPH_H) / 2;
        let room = ((s.place(r).w - 172) / GLYPH_W) as usize;
        let label = ellipsize(&format!("{}  ({})", sh.name, sh.path), room);
        if p.share_sel == Some(i) {
            s.fill(Rect::new(r.x, r.y, r.w - 164, r.h), color::NAVY);
            s.text(r.x + 4, y, &label, color::WHITE);
        } else {
            s.text(r.x + 4, y, &label, color::BLACK);
        }
        checkbox(s, at(Ctl::Changes(i)), "Others may change", sh.writable);
    }
    ferro_ui::button(s, at(Ctl::AddFolder), "Add a folder...", true);
    s.text(160, 262, "Or: right-click it in File Explorer", color::SHADOW);
    ferro_ui::button(s, at(Ctl::StopSharing), "Stop sharing", p.share_sel.is_some());

    s.group_box(Rect::new(10, 288, W - 20, 128), "Paired PCs");
    s.fill(PC_LIST, color::WHITE);
    s.bevel(PC_LIST, Bevel::Sunken);
    if p.info.pcs.is_empty() {
        s.text(28, PC_LIST.y + 6, "None yet: pair one of your other PCs.", color::SHADOW);
    }
    for (i, (name, there)) in p.info.pcs.iter().take(PC_ROWS).enumerate() {
        let r = pc_row(i);
        let y = r.y + (r.h - GLYPH_H) / 2;
        let (fg, state) = if p.pc_sel == Some(i) {
            s.fill(r, color::NAVY);
            (color::WHITE, color::WHITE)
        } else {
            (color::BLACK, if *there { GREEN } else { color::SHADOW })
        };
        s.text(r.x + 4, y, &ellipsize(name, ((s.place(r).w - 90) / GLYPH_W) as usize), fg);
        s.text(r.right() - 60, y, if *there { "There" } else { "Away" }, state);
    }
    let more = p.info.pcs.len().saturating_sub(PC_ROWS) + p.info.shares.len().saturating_sub(SHARE_ROWS);
    if more > 0 {
        s.text(250, 390, &format!("And {more} more: ferro-shared status lists them all."), color::SHADOW);
    }
    ferro_ui::button(s, at(Ctl::Pair), "Pair a PC...", p.info.on);
    ferro_ui::button(s, at(Ctl::Unpair), "Unpair", p.pc_sel.is_some());
    ferro_ui::button(s, at(Ctl::Close), "Close", true);
    draw_said(s, p);
}

fn draw_said(s: &mut Surface, p: &Page) {
    if !p.said.is_empty() {
        let lines = ferro_gfx::wrap(&p.said, ((W - 150) / GLYPH_W) as usize);
        for (n, l) in lines.iter().take(2).enumerate() {
            s.text(14, H - 52 + n as i32 * 12, l, if p.bad { color::RED } else { color::BLACK });
        }
    }
}

fn click(p: &mut Page, c: Ctl) -> bool {
    p.editing = None;
    match c {
        Ctl::On => {
            let r = ask(&[if p.info.on { "off" } else { "on" }]);
            p.result(r, "");
        }
        Ctl::NameField => p.editing = Some(Ctl::NameField),
        Ctl::Rename => {
            let n = p.name.trim().to_owned();
            if !n.is_empty() && n != p.info.name {
                let r = ask(&["name", &n]);
                p.result(r, "Renamed. Other PCs see the new name the next time they pair.");
            }
        }
        Ctl::Home => {
            let r = ask(&["home", if p.info.home { "off" } else { "on" }]);
            p.result(r, "");
        }
        Ctl::Share(i) => p.share_sel = Some(i),
        Ctl::Changes(i) => {
            let Some(sh) = p.info.shares.get(i).cloned() else { return false };
            let r = ask(&["changes", &sh.name, if sh.writable { "off" } else { "on" }]);
            p.result(r, "");
        }
        Ctl::StopSharing => {
            let Some(sh) = p.share_sel.and_then(|i| p.info.shares.get(i)).cloned() else { return false };
            p.share_sel = None;
            let r = ask(&["unshare", &sh.name]);
            p.result(r, &format!("{} isn't shared any more (the folder itself is as it was).", sh.name));
        }
        Ctl::AddFolder => {
            p.said.clear();
            p.writable = false;
            p.pairing = Pairing::Adding;
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
            p.browse_to(home);
        }
        Ctl::Up => {
            if let Some(up) = p.browse.parent().map(PathBuf::from) {
                p.browse_to(up);
            }
        }
        Ctl::Folder(i) if p.folder_sel == Some(i) => {
            let Some(n) = p.folders.get(i).cloned() else { return false };
            let d = p.browse.join(n);
            p.browse_to(d);
        }
        Ctl::Folder(i) => p.folder_sel = Some(i),
        Ctl::Writable => p.writable = !p.writable,
        Ctl::ShareIt => {
            let folder = p.chosen();
            let f = folder.display().to_string();
            let mut args = vec!["share", f.as_str()];
            if p.writable {
                args.push("--changes");
            }
            let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match ask(&args) {
                None => {
                    p.pairing = Pairing::No;
                    p.result(None, &format!("{name} is shared: your paired PCs see it in their Shared Drive."));
                }
                Some(e) => {
                    p.said = e;
                    p.bad = true;
                }
            }
        }
        Ctl::Pc(i) => p.pc_sel = Some(i),
        Ctl::Pair if p.info.on => {
            p.said.clear();
            p.pairing = Pairing::Choose;
        }
        Ctl::Pair => return false,
        Ctl::Unpair => {
            let Some((name, _)) = p.pc_sel.and_then(|i| p.info.pcs.get(i)).cloned() else { return false };
            p.pc_sel = None;
            let r = ask(&["unpair", &name]);
            p.result(r, &format!("{name} is unpaired: it can't reach this PC any more. Unpair this PC on it too."));
        }
        Ctl::ShowCode => {
            p.pairing = Pairing::Showing;
            p.start(&["pair"]);
        }
        Ctl::TypeCode => {
            p.pairing = Pairing::Typing;
            p.code.clear();
            p.editing = Some(Ctl::CodeField);
        }
        Ctl::CodeField => p.editing = Some(Ctl::CodeField),
        Ctl::Join => {
            let code: String = p.code.chars().filter(char::is_ascii_digit).collect();
            if code.len() == 8 && p.child.is_none() {
                p.start(&["join", &code]);
            }
        }
        Ctl::Back => {
            p.stop_child();
            p.pairing = Pairing::No;
            p.said.clear();
        }
        Ctl::Close => return false,
    }
    true
}

fn typed(p: &mut Page, k: Key) -> bool {
    let field = match p.editing {
        Some(Ctl::NameField) => &mut p.name,
        Some(Ctl::CodeField) if p.child.is_none() => &mut p.code,
        _ => return false,
    };
    match k {
        Key::Char(c) if !c.is_control() => {
            if field.chars().count() < 60 {
                field.push(c);
            }
        }
        Key::Backspace => {
            field.pop();
        }
        Key::Enter => {
            let c = if p.editing == Some(Ctl::NameField) { Ctl::Rename } else { Ctl::Join };
            return click(p, c);
        }
        _ => return false,
    }
    true
}

pub fn run() -> Res<()> {
    let (conn, n) = RustConnection::connect(None)?;
    let screen = conn.setup().roots[n].clone();
    let mut page = Page::new();
    let (win, gc) = (conn.generate_id()?, conn.generate_id()?);
    let (sw, sh) = (i32::from(screen.width_in_pixels), i32::from(screen.height_in_pixels));
    let mask = EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE;
    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        ((sw - W) / 2) as i16,
        ((sh - H) / 2) as i16,
        W as u16,
        H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new().background_pixel(color::FACE).event_mask(mask),
    )?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;
    let atom = |name: &[u8]| -> Res<Atom> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
    let (wm_protocols, wm_delete) = (atom(b"WM_PROTOCOLS")?, atom(b"WM_DELETE_WINDOW")?);
    let title = "Shared Drive";
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    conn.change_property8(PropMode::REPLACE, win, atom(b"_NET_WM_NAME")?, atom(b"UTF8_STRING")?, title.as_bytes())?;
    conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete])?;
    let fit = ferro_ui::Fit::new(&conn, win, "ferro-settings-shared", (W, H))?;
    conn.map_window(win)?;
    conn.flush()?;
    let keymap = Keymap::load(&conn)?;
    let paint = |p: &Page| -> Res<()> {
        let (across, down) = spread(&p.pairing);
        let mut s = fit.surface(across, down);
        draw(&mut s, p);
        fit.show(&conn, gc, screen.root_depth, &s)
    };
    let mut shown_code = None;
    loop {
        // While pairing, look every tenth of a second for the code and the end.
        let event = if page.child.is_some() {
            match conn.poll_for_event()? {
                Some(e) => fit.event(e),
                None => {
                    let ended = page.poll();
                    let code = page.shown_code();
                    if ended || code != shown_code {
                        shown_code = code;
                        paint(&page)?;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                }
            }
        } else {
            fit.event(conn.wait_for_event()?)
        };
        match event {
            Event::Expose(e) if e.count == 0 => paint(&page)?,
            Event::FocusIn(_) if page.child.is_none() && page.editing.is_none() => {
                page.reload();
                paint(&page)?;
            }
            Event::ClientMessage(cm) if cm.data.as_data32()[0] == wm_delete => break,
            // The wheel, over the folders being chosen from.
            Event::ButtonPress(b) if (b.detail == 4 || b.detail == 5) && page.pairing == Pairing::Adding => {
                let most = page.folders.len().saturating_sub(FOLDER_ROWS);
                page.scroll = if b.detail == 4 { page.scroll.saturating_sub(3) } else { (page.scroll + 3).min(most) };
                paint(&page)?;
            }
            Event::ButtonPress(b) if b.detail == 1 => {
                let (x, y) = (i32::from(b.event_x), i32::from(b.event_y));
                let Some(c) = controls(&page).into_iter().find(|(r, _)| r.contains(x, y)).map(|(_, c)| c) else { continue };
                if c == Ctl::Close {
                    break;
                }
                click(&mut page, c);
                paint(&page)?;
            }
            Event::KeyPress(k) => match keymap.typed(&k) {
                Key::Escape if page.pairing != Pairing::No => {
                    click(&mut page, Ctl::Back);
                    paint(&page)?;
                }
                Key::Escape => break,
                key => {
                    if typed(&mut page, key) {
                        paint(&page)?;
                    }
                }
            },
            _ => {}
        }
    }
    page.stop_child();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_ferro_shared_keeps() {
        let shares = parse_shares("ro\tMovies\t/home/a/Movies\nrw\tPictures\t/home/a/My Pictures\nbad line\n");
        assert_eq!(shares.len(), 2);
        assert_eq!((shares[1].name.as_str(), shares[1].path.as_str(), shares[1].writable), ("Pictures", "/home/a/My Pictures", true));
        let pcs = parse_pcs("aa\tbb\tlaptop\t192.168.1.5:47310\ncc\tdd\tresearch PC\t\n", "home\nlaptop\n");
        assert_eq!(pcs, [("laptop".to_string(), true), ("research PC".to_string(), false)]);
    }

    #[test]
    fn controls_dont_overlap() {
        let mut p = Page::new();
        p.info.shares = (0..10).map(|i| Shared { name: format!("s{i}"), path: "/x".into(), writable: false }).collect();
        p.info.pcs = (0..10).map(|i| (format!("pc{i}"), false)).collect();
        p.folders = (0..40).map(|i| format!("f{i}")).collect();
        for pairing in [Pairing::No, Pairing::Choose, Pairing::Showing, Pairing::Typing, Pairing::Adding] {
            p.pairing = pairing;
            let c = controls(&p);
            for (i, (a, _)) in c.iter().enumerate() {
                for (b, _) in &c[i + 1..] {
                    assert!(!a.overlaps(b), "{a:?} {b:?}");
                }
                assert!(a.right() <= W && a.y + a.h <= H);
            }
        }
    }
}
