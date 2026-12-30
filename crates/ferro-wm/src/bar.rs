//! The taskbar and the Start menu: where their parts are and what they
//! look like. Pure geometry and pixels (ferro-gfx), like `frame`.

use crate::battery::Battery;
use ferro_gfx::icons::{self, Icon};
use ferro_gfx::{color, ellipsize, text_width, Bevel, Rect, Surface, GLYPH_H, GLYPH_W};
use std::fs;
use std::path::PathBuf;

pub const HEIGHT: i32 = 40;
const START: Rect = Rect::new(4, 4, 62, HEIGHT - 8);
const TASKS_X: i32 = 70;
/// A task button's width while there's room; many share what there is.
const TASK_W: i32 = 220;
/// Narrower than this, a task button keeps its title and drops the icon.
const TASK_ICON_MIN: i32 = 70;
pub const CLOCK_W: i32 = 215;
pub const TRAY_ICON_W: i32 = 18;
/// The battery's place at the right end, after the clock, on a computer with
/// one: the rest of the taskbar ends this much sooner (`rest_of`).
const BATTERY_W: i32 = 62;
/// Other programs' tray icons (Sunshine, Steam...): each a slot this wide,
/// with the icon this big in it.
const APP_SLOT_W: i32 = 20;
pub const APP_ICON: i32 = 16;
/// More programs' icons than this, and the rest wait behind < (opened,
/// they're all shown, and > folds them away again).
pub const APPS_FOLDED: usize = 5;
const MORE_W: i32 = 14;
/// Between the network's icon and the volume's.
const TRAY_GAP: i32 = 6;

/// Other programs' tray icons: how many, and whether all are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Apps {
    pub count: usize,
    pub open: bool,
}

impl Apps {
    pub const fn new(count: usize, open: bool) -> Self {
        Apps { count, open }
    }

    /// Whether there are enough for < or >.
    pub const fn folds(&self) -> bool {
        self.count > APPS_FOLDED
    }

    /// How many are in the taskbar.
    pub const fn shown(&self) -> usize {
        if self.folds() && !self.open {
            APPS_FOLDED
        } else {
            self.count
        }
    }
}

/// The desktops (workspaces): how many there are, the one shown, and the
/// ones with a window asking for attention (a bit each, the first lowest).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Desks {
    pub count: usize,
    pub current: usize,
    pub urgent: u32,
}

/// Each desktop's button in the taskbar, numbered 1, 2, 3...
const DESK_W: i32 = 18;

/// One running program's button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task<'a> {
    pub title: &'a str,
    /// Its program's icon, for the programs that have one here.
    pub icon: Option<Icon>,
    /// The window with the keyboard: its button looks pushed in.
    pub active: bool,
    /// When demanding attention / urgent, flashes between normal and orange.
    pub flashing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedApp {
    pub name: String,
    pub exec: String,
    pub icon: Icon,
}

fn pinned_config_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config").join("ferro").join("pinned.conf")
    } else {
        PathBuf::from("/etc/ferro/pinned.conf")
    }
}

/// The folder a pin opens, when it's a pinned folder (`ferro-files 'path'`).
pub fn pinned_folder(exec: &str) -> Option<PathBuf> {
    let rest = exec.strip_prefix("ferro-files ")?.trim();
    let path = rest.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')).map_or_else(|| rest.to_string(), |q| q.replace("'\\''", "'"));
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// A pin's icon, by what it starts. Folders first: a folder's path may
/// well contain "term" or "cmd".
pub fn pinned_icon(exec: &str) -> Icon {
    if exec.starts_with("ferro-files") {
        icons::FOLDER
    } else if exec.starts_with("xdg-open") {
        icons::FILE
    } else if exec.contains("cmd") || exec.contains("term") {
        icons::TERMINAL
    } else if exec.contains("network") {
        icons::NETWORK
    } else if exec.contains("taskmgr") {
        icons::TASKMGR
    } else {
        icons::COMPUTER
    }
}

/// A task button's icon, by its window's class; none for a program there's
/// no icon for (its title says which it is).
pub fn task_icon(class: &str) -> Option<Icon> {
    let class = class.to_ascii_lowercase();
    match class.as_str() {
        "ferro-files" | "ferro-share" => Some(icons::FOLDER),
        "ferro-archive" => Some(icons::ARCHIVE),
        "ferro-viewer" => Some(icons::PICTURE),
        "ferro-xgate" | "ferro-askpass" => Some(icons::KEY),
        "ferro-snip" => Some(icons::CAMERA),
        "ferro-network" => Some(icons::NETWORK),
        "ferro-taskmgr" => Some(icons::TASKMGR),
        "ferro-drives" | "ferro-backup" => Some(icons::DRIVE),
        "ferro-info" | "ferro-appearance" | "ferro-updates" | "ferro-program-props" => Some(icons::COMPUTER),
        "ferro-properties" | "ferro-notifications" | "ferro-associations" | "ferro-clipboard" => Some(icons::FILE),
        "ferro-datetime" => Some(icons::CLOCK),
        "ferro-volume" | "ferro-enhancer" => Some(icons::SPEAKER),
        _ if class.starts_with("ferro-settings") || class.starts_with("ferro-programs") => Some(icons::COMPUTER),
        "alacritty" | "lxterminal" | "xterm" => Some(icons::TERMINAL),
        // (As Python programs they call their windows by their file.)
        "folio" | "folio.py" | "leaflet" | "leaflet.py" => Some(icons::FILE),
        _ if class.starts_with("mpv") => Some(icons::VIDEO),
        _ if class.contains("pawkey") => Some(icons::KEY),
        _ if class.ends_with("wisp") => Some(icons::BROWSER),
        _ => None,
    }
}

pub fn default_pinned() -> Vec<PinnedApp> {
    vec![]
}

pub fn load_pinned() -> Vec<PinnedApp> {
    let path = pinned_config_path();
    if let Ok(content) = fs::read_to_string(&path) {
        let mut apps = Vec::new();
        for line in content.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((name, exec)) = line.split_once('=') {
                let name = name.trim().to_string();
                let exec = exec.trim().to_string();
                let icon = pinned_icon(&exec);
                apps.push(PinnedApp { name, exec, icon });
            }
        }
        return apps;
    }
    default_pinned()
}

pub fn save_pinned(apps: &[PinnedApp]) {
    let path = pinned_config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut lines = vec!["# FerroOS Pinned Applications".to_string()];
    for app in apps {
        lines.push(format!("{} = {}", app.name, app.exec));
    }
    let _ = fs::write(&path, lines.join("\n") + "\n");
}

pub const PINNED_W: i32 = 28;

pub fn pinned_rect(i: usize) -> Rect {
    Rect::new(START.right() + 4 + i as i32 * (PINNED_W + 4), 4, PINNED_W, HEIGHT - 8)
}

pub fn tasks_x(pinned_count: usize) -> i32 {
    if pinned_count == 0 {
        TASKS_X
    } else {
        START.right() + 6 + pinned_count as i32 * (PINNED_W + 4)
    }
}

/// What a click on the taskbar lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarPart {
    Start,
    Pinned(usize),
    Task(usize),
    /// A desktop's button: that desktop.
    Desk(usize),
    TrayIcon(usize),
    /// < or >: more of the programs' icons, or fewer.
    TrayMore,
    TrayClock,
    TrayRam,
    Tray,
    Nothing,
}

/// How far the taskbar's other parts go, on a screen `w` wide.
pub fn rest_of(w: i32, battery: bool) -> i32 {
    w - if battery { BATTERY_W } else { 0 }
}

/// Where the battery is, right of the clock.
pub fn battery_rect(w: i32) -> Rect {
    Rect::new(w - BATTERY_W - 4, 4, BATTERY_W, HEIGHT - 8)
}

pub fn clock_rect(w: i32) -> Rect {
    Rect::new(w - CLOCK_W - 4, 4, CLOCK_W, HEIGHT - 8)
}

pub fn tray_icon_rect(w: i32, i: usize) -> Rect {
    let c = clock_rect(w);
    let ix = c.x + 4 + i as i32 * (TRAY_ICON_W + TRAY_GAP);
    Rect::new(ix, 4, TRAY_ICON_W, HEIGHT - 8)
}

/// Where the network and volume icons end, and the memory begins.
fn tray_icons_end(c: Rect) -> i32 {
    c.x + 4 + 2 * TRAY_ICON_W + TRAY_GAP
}

pub fn tray_clock_rect(w: i32) -> Rect {
    let c = clock_rect(w);
    Rect::new(c.x + 118, 4, c.w.saturating_sub(118), HEIGHT - 8)
}

pub fn tray_ram_rect(w: i32) -> Rect {
    let c = clock_rect(w);
    let x = tray_icons_end(c);
    Rect::new(x, 4, c.x + 118 - x, HEIGHT - 8)
}

/// The box for `apps` other programs' tray icons, left of the clock's;
/// none while there are none.
pub fn apps_tray_rect(w: i32, apps: Apps) -> Option<Rect> {
    if apps.count == 0 {
        return None;
    }
    let more = if apps.folds() { MORE_W } else { 0 };
    // Right against the clock's: the two are drawn as the one tray, as
    // Windows 9x has every program's icons beside the clock.
    let width = apps.shown() as i32 * APP_SLOT_W + 6 + more;
    Some(Rect::new(clock_rect(w).x - width, 4, width, HEIGHT - 8))
}

/// The < (or >) at the left of the programs' icons, when there are more
/// than fit folded.
pub fn apps_more_rect(w: i32, apps: Apps) -> Option<Rect> {
    let r = apps_tray_rect(w, apps).filter(|_| apps.folds())?;
    Some(Rect::new(r.x + 2, r.y + 2, MORE_W, r.h - 4))
}

/// Where the `i`th of the programs' tray icons in the taskbar goes (its
/// top left).
pub fn app_icon_at(w: i32, apps: Apps, i: usize) -> (i32, i32) {
    let r = apps_tray_rect(w, apps).unwrap_or_else(|| clock_rect(w));
    let more = if apps.folds() { MORE_W } else { 0 };
    (r.x + 3 + more + i as i32 * APP_SLOT_W + (APP_SLOT_W - APP_ICON) / 2, r.y + (r.h - APP_ICON) / 2)
}

/// The desktops' buttons, left of the programs' tray icons; none while
/// there's only the one desktop.
pub fn desks_rect(w: i32, apps: Apps, desks: Desks) -> Option<Rect> {
    if desks.count < 2 {
        return None;
    }
    let width = desks.count as i32 * DESK_W + 4;
    Some(Rect::new(apps_tray_rect(w, apps).unwrap_or_else(|| clock_rect(w)).x - 4 - width, 4, width, HEIGHT - 8))
}

/// The `i`th desktop's button.
pub fn desk_rect(w: i32, apps: Apps, desks: Desks, i: usize) -> Option<Rect> {
    let r = desks_rect(w, apps, desks)?;
    Some(Rect::new(r.x + 2 + i as i32 * DESK_W, r.y + 2, DESK_W, r.h - 4))
}

/// Where the taskbar's buttons must end: before the desktops and the tray.
fn tasks_end(w: i32, apps: Apps, desks: Desks) -> i32 {
    desks_rect(w, apps, desks).or_else(|| apps_tray_rect(w, apps)).unwrap_or_else(|| clock_rect(w)).x - 4
}

/// Each button's width when `count` of them share the taskbar.
fn task_width(w: i32, count: usize, pinned_count: usize, apps: Apps, desks: Desks) -> i32 {
    let tx = tasks_x(pinned_count);
    let room = tasks_end(w, apps, desks) - tx;
    if count == 0 {
        return TASK_W;
    }
    (room / count as i32).clamp(1, TASK_W)
}

fn task_rect(w: i32, count: usize, i: usize, pinned_count: usize, apps: Apps, desks: Desks) -> Rect {
    let tx = tasks_x(pinned_count);
    let tw = task_width(w, count, pinned_count, apps, desks);
    Rect::new(tx + i as i32 * tw, 4, tw - 3, HEIGHT - 8)
}

/// Where text starts to sit in the middle of `left..right`.
fn centred(left: i32, right: i32, text: &str) -> i32 {
    left + ((right - left - text_width(text)) / 2).max(1)
}

/// `apps`: how many other programs' tray icons there are; `desks`: the desktops.
pub fn hit(w: i32, count: usize, pinned_count: usize, apps: Apps, desks: Desks, x: i32, y: i32) -> BarPart {
    if START.contains(x, y) {
        return BarPart::Start;
    }
    for i in 0..pinned_count {
        if pinned_rect(i).contains(x, y) {
            return BarPart::Pinned(i);
        }
    }
    let c = clock_rect(w);
    if c.contains(x, y) {
        for i in 0..2 {
            if tray_icon_rect(w, i).contains(x, y) {
                return BarPart::TrayIcon(i);
            }
        }
        if x >= c.x + 118 {
            return BarPart::TrayClock;
        }
        if x >= tray_icons_end(c) {
            return BarPart::TrayRam;
        }
        return BarPart::Tray;
    }
    if apps_more_rect(w, apps).is_some_and(|r| r.contains(x, y)) {
        return BarPart::TrayMore;
    }
    // Between the programs' icons (each icon gets its own clicks).
    if apps_tray_rect(w, apps).is_some_and(|r| r.contains(x, y)) {
        return BarPart::Tray;
    }
    if desks_rect(w, apps, desks).is_some_and(|r| r.contains(x, y)) {
        return (0..desks.count).find(|&i| desk_rect(w, apps, desks, i).is_some_and(|r| r.contains(x, y))).map_or(BarPart::Nothing, BarPart::Desk);
    }
    (0..count).find(|i| task_rect(w, count, *i, pinned_count, apps, desks).contains(x, y)).map_or(BarPart::Nothing, BarPart::Task)
}

/// Draws the taskbar over the whole of `s`; `w`: how far all but the
/// battery goes (`rest_of`).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    s: &mut Surface,
    w: i32,
    tasks: &[Task],
    pinned: &[PinnedApp],
    apps: Apps,
    desks: Desks,
    start_open: bool,
    tray: &str,
    switches: Option<&ferro_sandbox::store::Switches>,
    in_use: (bool, bool, bool),
    battery: Option<Battery>,
) {
    let whole = s.width as i32;
    s.fill(Rect::new(0, 0, whole, HEIGHT), color::FACE);
    s.hline(0, 1, whole, color::WHITE);
    s.button(START, start_open);
    let nudge = i32::from(start_open);
    s.text_bold(START.x + (START.w - text_width("Start")) / 2 + nudge, START.y + (START.h - GLYPH_H) / 2 + nudge, "Start", color::BLACK);

    // Pinned shortcuts / Quick Launch
    for (i, p) in pinned.iter().enumerate() {
        let r = pinned_rect(i);
        s.button(r, false);
        s.sprite(r.x + (r.w - 16) / 2, r.y + (r.h - 16) / 2, p.icon, 1);
    }

    for (i, t) in tasks.iter().enumerate() {
        let r = task_rect(w, tasks.len(), i, pinned.len(), apps, desks);
        // The text stays where it is while the button flashes; pushed in,
        // it moves with the button.
        let flash = t.flashing && !t.active;
        s.button(r, t.active);
        if flash {
            s.fill(r.inset(2), 0x0080FF);
        }
        let nudge = i32::from(t.active);
        let mut x = r.x + 6;
        if let Some(icon) = t.icon.filter(|_| r.w >= TASK_ICON_MIN) {
            s.sprite(x + nudge, r.y + (r.h - 16) / 2 + nudge, icon, 1);
            x += 16 + 5;
        }
        // Bold is a pixel wider, and pushed in a pixel along.
        let room = ((r.right() - 6 - x) / GLYPH_W).max(0) as usize;
        let text = ellipsize(t.title, room);
        let y = r.y + (r.h - GLYPH_H) / 2 + nudge;
        if flash {
            s.text_bold(x, y, &text, color::WHITE);
        } else if t.active {
            s.text_bold(x + nudge, y, &text, color::BLACK);
        } else {
            s.text(x, y, &text, color::BLACK);
        }
    }
    // The desktops: the one shown pushed in, one with a window asking for
    // attention in the taskbar buttons' flashing colour.
    if let Some(r) = desks_rect(w, apps, desks) {
        s.bevel(r, Bevel::Field);
        for i in 0..desks.count {
            let Some(b) = desk_rect(w, apps, desks, i) else { break };
            let current = i == desks.current;
            s.button(b, current);
            let label = (i + 1).to_string();
            let nudge = i32::from(current);
            let (tx, ty) = (b.x + (b.w - text_width(&label)) / 2 + nudge, b.y + (b.h - GLYPH_H) / 2 + nudge);
            if desks.urgent & (1 << i) != 0 && !current {
                s.fill(b.inset(2), 0x0080FF);
                s.text_bold(tx, ty, &label, color::WHITE);
            } else if current {
                s.text_bold(tx, ty, &label, color::BLACK);
            } else {
                s.text(tx, ty, &label, color::BLACK);
            }
        }
    }
    // One sunken tray: other programs' icons (windows of their own, laid
    // over its left end), then the network, volume, memory and clock.
    let c = clock_rect(w);
    let tray_box = apps_tray_rect(w, apps).map_or(c, |r| Rect::new(r.x, c.y, c.right() - r.x, c.h));
    let tray_box = if battery.is_some() { Rect::new(tray_box.x, c.y, battery_rect(whole).right() - tray_box.x, c.h) } else { tray_box };
    s.bevel(tray_box, Bevel::Field);
    if let Some(r) = apps_more_rect(w, apps) {
        let label = if apps.open { ">" } else { "<" };
        s.text_bold(r.x + (r.w - text_width(label)) / 2, r.y + (r.h - GLYPH_H) / 2, label, color::BLACK);
    }
    if let Some(b) = battery {
        draw_battery(s, battery_rect(whole), b);
    }
    let sw = switches.copied().unwrap_or_default();
    let icons = [(icons::NETWORK, sw.network), (icons::SPEAKER, true)];
    for (i, (icon, on)) in icons.into_iter().enumerate() {
        let ix = tray_icon_rect(w, i).x;
        let iy = c.y + (c.h - 16) / 2;
        s.sprite(ix, iy, icon, 1);
        if !on {
            for d in 0..2 {
                s.line(ix + 1 + d, iy + 14, ix + 14 + d, iy + 1, color::RED);
            }
        }
    }
    // Subtle separator after tray icons
    let sep1_x = tray_icons_end(c) + 2;
    s.vline(sep1_x, c.y + 4, c.h - 8, color::SHADOW);
    s.vline(sep1_x + 1, c.y + 4, c.h - 8, color::WHITE);

    if let Some((mem, clk)) = tray.split_once("  ") {
        let mem_x = sep1_x + 6;
        if in_use.0 || in_use.1 || in_use.2 {
            // In use: the microphone, the camera and the screen (a program
            // allowed to see it), on red, where the memory is (hovering
            // says which program).
            let lights = [(in_use.0, icons::MICROPHONE), (in_use.1, icons::CAMERA), (in_use.2, icons::COMPUTER)];
            for (k, (_, icon)) in lights.iter().filter(|l| l.0).enumerate() {
                let ix = mem_x + k as i32 * (TRAY_ICON_W + 2);
                s.fill(Rect::new(ix - 1, c.y + 3, TRAY_ICON_W, c.h - 6), color::RED);
                s.sprite(ix, c.y + (c.h - 16) / 2, icon, 1);
            }
        } else {
            s.text(centred(sep1_x + 2, c.x + 118, mem), c.y + (c.h - GLYPH_H) / 2, mem, color::BLACK);
        }

        let sep2_x = c.x + 118;
        s.vline(sep2_x, c.y + 4, c.h - 8, color::SHADOW);
        s.vline(sep2_x + 1, c.y + 4, c.h - 8, color::WHITE);

        s.text(centred(sep2_x + 2, c.right() - 2, clk), c.y + (c.h - GLYPH_H) / 2, clk, color::BLACK);
    } else {
        let text_x = sep1_x + 6;
        let text_w = c.w - (sep1_x - c.x) - 8;
        let offset = ((text_w - text_width(tray)) / 2).max(2);
        let draw_x = (text_x + offset).min(c.right() - text_width(tray) - 4);
        s.text(draw_x, c.y + (c.h - GLYPH_H) / 2, tray, color::BLACK);
    }
}

/// The battery, as full as it is, and how full in percent.
fn draw_battery(s: &mut Surface, r: Rect, b: Battery) {
    s.vline(r.x, r.y + 4, r.h - 8, color::SHADOW);
    s.vline(r.x + 1, r.y + 4, r.h - 8, color::WHITE);
    let (x, y) = (r.x + 6, r.y + (r.h - 16) / 2);
    s.sprite(x, y, icons::BATTERY, 1);
    let (rx, ry, rw, rh) = icons::BATTERY_ROOM;
    let ink = if b.low() { color::RED } else { 0x008000 };
    s.fill(Rect::new(x + rx, y + ry, (rw * b.percent + 50) / 100, rh), ink);
    if b.charging {
        // A bolt over it.
        for (dx, dy, w) in [(7, 3, 2), (6, 4, 2), (5, 5, 2), (4, 6, 2), (3, 7, 7), (7, 8, 2), (6, 9, 2), (5, 10, 2), (4, 11, 2)] {
            s.fill(Rect::new(x + dx - 1, y + dy, w + 2, 1), color::BLACK);
            s.fill(Rect::new(x + dx, y + dy, w, 1), 0xFFFF00);
        }
    }
    let label = format!("{}%", b.percent);
    s.text(centred(x + 16, r.right() - 2, &label), r.y + (r.h - GLYPH_H) / 2, &label, if b.low() { color::RED } else { color::BLACK });
}

/// What the pointer is on, in a box of its own (it goes over the taskbar).
/// One wider than the screen is cut.
pub fn tip(text: &str, w: i32) -> Surface<'static> {
    let text = ellipsize(text, ((w - 16) / GLYPH_W).max(0) as usize);
    let r = Rect::new(0, 0, text_width(&text) + 8, GLYPH_H + 8);
    let mut s = Surface::new(r.w as usize, r.h as usize);
    s.fill(r, color::BLACK);
    s.fill(r.inset(1), 0xFFFFE1);
    s.text(4, 4, &text, color::BLACK);
    s
}

// ---- Start menu & Context menus ---------------------------------------------

pub const START_ITEM_H: i32 = 34;
pub const CONTEXT_ITEM_H: i32 = 22;
pub const MENU_SEP_H: i32 = 8;
pub const MENU_BANNER_W: i32 = 21;
pub const START_MENU_W: i32 = 196;
pub const CONTEXT_MENU_W: i32 = 180;
#[allow(dead_code)]
pub const MAX_ITEMS: usize = 32;

/// One line of the Start menu or context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryItem<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
    pub submenu: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item<'a> {
    Entry(EntryItem<'a>),
    Separator,
}

impl<'a> Item<'a> {
    pub fn entry(label: &'a str, icon: Option<Icon>, submenu: bool) -> Self {
        Item::Entry(EntryItem { label, icon, submenu })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuLayout {
    pub width: i32,
    pub height: i32,
    pub cols: usize,
    pub items_per_col: usize,
    pub col_width: i32,
}

pub fn menu_layout(items: &[Item], with_band: bool, max_h: Option<i32>) -> MenuLayout {
    let (band_w, menu_w) = if with_band { (MENU_BANNER_W, START_MENU_W) } else { (0, menu_width(items)) };
    let single_h = items.iter().map(|item| item_height(item, with_band)).sum::<i32>() + 6;
    if with_band || max_h.is_none() || single_h <= max_h.unwrap() {
        return MenuLayout { width: menu_w, height: single_h, cols: 1, items_per_col: items.len().max(1), col_width: menu_w - band_w };
    }
    let cap = max_h.unwrap().max(120);
    let items_per_col = ((cap - 6) / CONTEXT_ITEM_H).max(4) as usize;
    let cols = items.len().div_ceil(items_per_col);
    let width = (cols as i32 * CONTEXT_MENU_W).max(CONTEXT_MENU_W);
    let height = (items_per_col as i32 * CONTEXT_ITEM_H + 6).min(cap);
    MenuLayout { width, height, cols, items_per_col, col_width: CONTEXT_MENU_W }
}

/// How wide a right-click menu is, for its longest line to fit.
pub fn menu_width(items: &[Item]) -> i32 {
    let longest = items.iter().map(|i| match i {
        // As they're drawn: the icon's side, and the arrow of one that opens.
        Item::Entry(e) => text_width(e.label) + if e.icon.is_some() { 34 } else { 18 } + if e.submenu { 18 } else { 4 },
        Item::Separator => 0,
    });
    longest.max().unwrap_or(0).clamp(CONTEXT_MENU_W, 440)
}

pub fn item_height(item: &Item, with_band: bool) -> i32 {
    match item {
        Item::Entry(_) => {
            if with_band {
                START_ITEM_H
            } else {
                CONTEXT_ITEM_H
            }
        }
        Item::Separator => MENU_SEP_H,
    }
}

#[allow(dead_code)]
pub fn menu_height(items: &[Item], with_band: bool) -> i32 {
    items.iter().map(|item| item_height(item, with_band)).sum::<i32>() + 6
}

/// Which item (by index) is at `(x, y)`, if it's one that can be chosen.
#[allow(dead_code)]
pub fn menu_hit(items: &[Item], x: i32, y: i32, with_band: bool, menu_w: i32) -> Option<usize> {
    let band_w = if with_band { MENU_BANNER_W } else { 0 };
    if !(band_w + 3..menu_w - 3).contains(&x) {
        return None;
    }
    let mut top = 3;
    for (i, item) in items.iter().enumerate() {
        let h = item_height(item, with_band);
        if (top..top + h).contains(&y) {
            return matches!(item, Item::Entry(_)).then_some(i);
        }
        top += h;
    }
    None
}

pub fn menu_hit_with_layout(items: &[Item], x: i32, y: i32, with_band: bool, layout: &MenuLayout) -> Option<usize> {
    if layout.cols > 1 {
        if !(3..layout.width - 3).contains(&x) || !(3..layout.height - 3).contains(&y) {
            return None;
        }
        let col = (x - 3) / layout.col_width;
        let row = (y - 3) / CONTEXT_ITEM_H;
        if col < 0 || col >= layout.cols as i32 || row < 0 || row >= layout.items_per_col as i32 {
            return None;
        }
        let idx = col as usize * layout.items_per_col + row as usize;
        if idx < items.len() && matches!(items[idx], Item::Entry(_)) {
            return Some(idx);
        }
        return None;
    }
    menu_hit(items, x, y, with_band, layout.width)
}

/// The middle of item `idx`, in menu coordinates: where a click on it
/// lands (the keyboard "clicks" there too). `None` for separators.
pub fn menu_item_center(items: &[Item], idx: usize, with_band: bool, layout: &MenuLayout) -> Option<(i32, i32)> {
    if !matches!(items.get(idx)?, Item::Entry(_)) {
        return None;
    }
    if layout.cols > 1 {
        let (col, row) = ((idx / layout.items_per_col) as i32, (idx % layout.items_per_col) as i32);
        return Some((3 + col * layout.col_width + layout.col_width / 2, 3 + row * CONTEXT_ITEM_H + CONTEXT_ITEM_H / 2));
    }
    let (band_w, menu_w) = if with_band { (MENU_BANNER_W, START_MENU_W) } else { (0, CONTEXT_MENU_W) };
    let top = 3 + items[..idx].iter().map(|item| item_height(item, with_band)).sum::<i32>();
    Some(((band_w + menu_w) / 2, top + item_height(&items[idx], with_band) / 2))
}

/// The next selectable item from `from` going `down` (or up), wrapping
/// round; the first (or last) when nothing is selected yet.
pub fn menu_step(items: &[Item], from: Option<usize>, down: bool) -> Option<usize> {
    let n = items.len();
    let entries = |i: &usize| matches!(items[*i], Item::Entry(_));
    match from {
        None if down => (0..n).find(entries),
        None => (0..n).rev().find(entries),
        Some(f) => (1..=n).map(|k| if down { (f + k) % n } else { (f + n - k) % n }).find(entries),
    }
}

/// A menu entry's icon, in the middle of its 16-pixel place: some, such as
/// the cross, are smaller than that.
fn menu_icon(s: &mut Surface, r: Rect, icon: Icon) {
    let (w, h) = (icon.first().map_or(0, |row| row.len() as i32), icon.len() as i32);
    s.sprite(r.x + 4 + (16 - w) / 2, r.y + (r.h - h) / 2, icon, 1);
}

pub fn draw_menu_with_layout(s: &mut Surface, items: &[Item], hover: Option<usize>, with_band: bool, layout: &MenuLayout) {
    let (band_w, _) = if with_band { (MENU_BANNER_W, START_MENU_W) } else { (0, CONTEXT_MENU_W) };
    let all = Rect::new(0, 0, layout.width, layout.height);
    s.fill(all, color::FACE);
    s.bevel(all, Bevel::Window);

    if with_band {
        let banner = Rect::new(3, 3, MENU_BANNER_W, layout.height - 6);
        s.fill(banner, color::SHADOW);
        let bottom = banner.bottom() - 6;
        let used = s.text_vertical(banner.x + 7, bottom, "Ferro", color::WHITE);
        s.text_vertical(banner.x + 8, bottom, "Ferro", color::WHITE);
        s.text_vertical(banner.x + 7, bottom - used, "OS", color::FACE);
    }

    if layout.cols > 1 {
        for c in 1..layout.cols {
            let vx = c as i32 * layout.col_width;
            s.etched_vline(vx, 3, layout.height - 6);
        }
        for (i, item) in items.iter().enumerate() {
            let col = i / layout.items_per_col;
            let row = i % layout.items_per_col;
            let ix = col as i32 * layout.col_width + 3;
            let iy = 3 + row as i32 * CONTEXT_ITEM_H;
            let iw = layout.col_width - 6;
            let ih = CONTEXT_ITEM_H;
            match item {
                Item::Entry(e) => {
                    let r = Rect::new(ix, iy, iw, ih);
                    let chosen = hover == Some(i);
                    if chosen {
                        s.fill(r, color::NAVY);
                    }
                    if let Some(icon) = e.icon {
                        menu_icon(s, r, icon);
                    }
                    let text_x = if e.icon.is_some() { r.x + 24 } else { r.x + 8 };
                    let col = if chosen { color::WHITE } else { color::BLACK };
                    let arrow_reserve = if e.submenu { 18 } else { 4 };
                    let room = ((r.right() - text_x - arrow_reserve) / GLYPH_W).max(0) as usize;
                    s.text(text_x, r.y + (ih - GLYPH_H) / 2, &ellipsize(e.label, room), col);
                    if e.submenu {
                        s.sprite_mono(r.right() - 14, r.y + (ih - 7) / 2, icons::GLYPH_SUBMENU, col);
                    }
                }
                Item::Separator => {
                    let sy = iy + ih / 2 - 1;
                    s.etched_hline(ix + 1, sy, iw - 2);
                }
            }
        }
        return;
    }

    let mut top = 3;
    for (i, item) in items.iter().enumerate() {
        let ih = item_height(item, with_band);
        match item {
            Item::Entry(e) => {
                let r = Rect::new(band_w + 3, top, layout.width - band_w - 6, ih);
                let chosen = hover == Some(i);
                if chosen {
                    s.fill(r, color::NAVY);
                }
                if let Some(icon) = e.icon {
                    if with_band {
                        s.sprite(r.x + 4, r.y + (ih - 16 * 2) / 2, icon, 2);
                    } else {
                        menu_icon(s, r, icon);
                    }
                }
                let text_x = if e.icon.is_some() {
                    if with_band {
                        r.x + 42
                    } else {
                        r.x + 24
                    }
                } else if with_band {
                    r.x + 12
                } else {
                    r.x + 8
                };
                let col = if chosen { color::WHITE } else { color::BLACK };
                let arrow_reserve = if e.submenu { 18 } else { 4 };
                let room = ((r.right() - text_x - arrow_reserve) / GLYPH_W).max(0) as usize;
                s.text(text_x, r.y + (ih - GLYPH_H) / 2, &ellipsize(e.label, room), col);

                if e.submenu {
                    s.sprite_mono(r.right() - 14, r.y + (ih - 7) / 2, icons::GLYPH_SUBMENU, col);
                }
            }
            Item::Separator => {
                let sy = top + ih / 2 - 1;
                s.etched_hline(band_w + 4, sy, layout.width - band_w - 8);
            }
        }
        top += ih;
    }
}

#[allow(dead_code)]
pub fn draw_menu(s: &mut Surface, items: &[Item], hover: Option<usize>, with_band: bool) {
    let layout = menu_layout(items, with_band, None);
    draw_menu_with_layout(s, items, hover, with_band, &layout);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_clicks_land_on_their_items() {
        let items =
            [Item::entry("Programs", None, true), Item::entry("Documents", None, false), Item::Separator, Item::entry("Shut Down", None, false)];
        for band in [true, false] {
            let layout = menu_layout(&items, band, None);
            for i in [0, 1, 3] {
                let (x, y) = menu_item_center(&items, i, band, &layout).unwrap();
                assert_eq!(menu_hit_with_layout(&items, x, y, band, &layout), Some(i), "item {i}, band {band}");
            }
            assert_eq!(menu_item_center(&items, 2, band, &layout), None);
        }
        // Up and down skip separators and wrap round.
        assert_eq!(menu_step(&items, None, true), Some(0));
        assert_eq!(menu_step(&items, Some(1), true), Some(3));
        assert_eq!(menu_step(&items, Some(3), true), Some(0));
        assert_eq!(menu_step(&items, Some(0), false), Some(3));
        assert_eq!(menu_step(&items, None, false), Some(3));
    }

    #[test]
    fn finds_start_and_task_buttons() {
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), 20, 20), BarPart::Start);
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), 75, 20), BarPart::Task(0));
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), 75 + TASK_W, 20), BarPart::Task(1));
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), 75 + 2 * TASK_W, 20), BarPart::Nothing);
        assert_eq!(hit(1024, 0, 0, Apps::default(), Desks::default(), 75, 20), BarPart::Nothing);
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), 1000, 20), BarPart::TrayClock);
        let c = clock_rect(1024);
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), c.x + 5, 20), BarPart::TrayIcon(0));
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), c.x + 5 + TRAY_ICON_W, 20), BarPart::Tray, "the gap between them");
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), c.x + 5 + TRAY_ICON_W + TRAY_GAP, 20), BarPart::TrayIcon(1));
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), c.x + 5 + 2 * TRAY_ICON_W + TRAY_GAP, 20), BarPart::TrayRam);
        assert_eq!(hit(1024, 2, 0, Apps::default(), Desks::default(), c.x + 120, 20), BarPart::TrayClock);
        assert!(task_rect(1024, 30, 29, 0, Apps::default(), Desks::default()).right() <= clock_rect(1024).x);

        // Pinned app hit test
        assert_eq!(hit(1024, 2, 2, Apps::default(), Desks::default(), pinned_rect(0).x + 2, 20), BarPart::Pinned(0));
        assert_eq!(hit(1024, 2, 2, Apps::default(), Desks::default(), pinned_rect(1).x + 2, 20), BarPart::Pinned(1));
    }

    /// Where a button's title is drawn: the first column with ink of colour `c`.
    fn ink(s: &Surface, r: Rect, c: u32) -> Option<i32> {
        let at = |x: i32| (r.y + 2..r.bottom() - 2).any(|y| s.pixels()[y as usize * s.width + x as usize] == c);
        let mut cols = (r.x + 2..r.right() - 2).filter(|&x| at(x));
        cols.next()
    }

    #[test]
    fn titles_stay_put_and_inside_their_buttons() {
        let w = 1024;
        let bar = |tasks: &[Task]| {
            let mut s = Surface::new(w as usize, HEIGHT as usize);
            draw(&mut s, w, tasks, &[], Apps::default(), Desks::default(), false, "512 MB  12:05 PM", None, (false, false, false), None);
            s
        };
        let title = "A title much longer than any button in the taskbar has room for";
        let task = |active, flashing| Task { title, icon: None, active, flashing };
        let r = task_rect(w, 1, 0, 0, Apps::default(), Desks::default());
        let plain = ink(&bar(&[task(false, false)]), r, color::BLACK).unwrap();
        let flash = ink(&bar(&[task(false, true)]), r, color::WHITE).unwrap();
        assert_eq!(plain, flash, "flashing doesn't move the title");
        for (active, count) in [(false, 1), (true, 1), (true, 9), (true, 30)] {
            let tasks: Vec<Task> = (0..count).map(|_| Task { icon: Some(icons::FOLDER), ..task(active, false) }).collect();
            let r = task_rect(w, count, 0, 0, Apps::default(), Desks::default());
            let s = bar(&tasks);
            let gap = r.right() as usize;
            assert!((4..HEIGHT as usize - 4).all(|y| s.pixels()[y * w as usize + gap] == color::FACE), "{count} buttons: nothing past the edge");
        }
        // A tooltip wider than the screen is cut, not a crash.
        assert!(tip(&"x".repeat(400), 1000).width <= 1000);
    }

    #[test]
    fn the_battery_is_right_of_the_clock() {
        let w = 1366;
        assert_eq!(rest_of(w, false), w);
        let (rest, b) = (rest_of(w, true), battery_rect(w));
        assert_eq!(clock_rect(rest).right(), b.x, "right against it");
        assert!(b.right() <= w - 4);
        assert_eq!(hit(rest, 0, 0, Apps::default(), Desks::default(), b.x + 5, 20), BarPart::Nothing);
        // "100%" fits, and a low one is red.
        assert!(b.x + 6 + 16 + text_width("100%") < b.right() - 2);
        let mut s = Surface::new(w as usize, HEIGHT as usize);
        let low = Battery { percent: 8, charging: false, plugged: false, minutes: None };
        draw(&mut s, rest, &[], &[], Apps::default(), Desks::default(), false, "512 MB  12:05 PM", None, (false, false, false), Some(low));
        assert!(s.pixels().contains(&color::RED));
    }

    #[test]
    fn programs_tray_icons() {
        let c = clock_rect(1024);
        assert_eq!(apps_tray_rect(1024, Apps::default()), None);
        let three = Apps::new(3, false);
        let r = apps_tray_rect(1024, three).unwrap();
        assert!(r.right() <= c.x, "left of the clock's box");
        for i in 0..3 {
            let (x, y) = app_icon_at(1024, three, i);
            assert!(r.contains(x, y) && r.contains(x + APP_ICON - 1, y + APP_ICON - 1), "icon {i} inside its box");
        }
        // Between icons is the tray; the buttons make room for it.
        assert_eq!(hit(1024, 2, 0, three, Desks::default(), r.x + 1, 20), BarPart::Tray);
        assert_eq!(apps_more_rect(1024, three), None, "few enough: no <");
        assert!(task_rect(1024, 30, 29, 0, three, Desks::default()).right() <= r.x);
    }

    #[test]
    fn many_programs_icons_fold_behind_more() {
        let folded = Apps::new(8, false);
        let open = Apps::new(8, true);
        assert_eq!((folded.shown(), open.shown()), (APPS_FOLDED, 8));
        let (rf, ro) = (apps_tray_rect(1024, folded).unwrap(), apps_tray_rect(1024, open).unwrap());
        assert!(ro.w > rf.w && ro.right() == rf.right(), "opened, it grows to the left");
        for apps in [folded, open] {
            let r = apps_tray_rect(1024, apps).unwrap();
            let m = apps_more_rect(1024, apps).unwrap();
            assert!(r.contains(m.x, m.y) && m.right() <= r.right());
            assert_eq!(hit(1024, 2, 0, apps, Desks::default(), m.x + 2, 20), BarPart::TrayMore);
            for i in 0..apps.shown() {
                let (x, y) = app_icon_at(1024, apps, i);
                assert!(x >= m.right() && r.contains(x + APP_ICON - 1, y + APP_ICON - 1), "icon {i} right of <, inside");
            }
            assert!(task_rect(1024, 30, 29, 0, apps, Desks::default()).right() <= r.x);
        }
    }

    #[test]
    fn desktops_buttons_sit_left_of_the_tray() {
        assert_eq!(desks_rect(1024, Apps::default(), Desks { count: 1, current: 0, urgent: 0 }), None, "one desktop: no buttons");
        let three = Apps::new(3, false);
        let desks = Desks { count: 4, current: 1, urgent: 0 };
        let r = desks_rect(1024, three, desks).unwrap();
        assert!(r.right() <= apps_tray_rect(1024, three).unwrap().x, "left of the programs' icons");
        for i in 0..4 {
            let b = desk_rect(1024, three, desks, i).unwrap();
            assert!(r.contains(b.x, b.y) && r.contains(b.right() - 1, b.bottom() - 1));
            assert_eq!(hit(1024, 2, 0, three, desks, b.x + b.w / 2, 20), BarPart::Desk(i));
        }
        // The buttons make room for them.
        assert!(task_rect(1024, 30, 29, 0, three, desks).right() <= r.x);
    }

    #[test]
    fn menu_items_and_separators() {
        let items = [
            Item::entry("Programs", Some(icons::FOLDER), true),
            Item::entry("Documents", Some(icons::FILE), false),
            Item::Separator,
            Item::entry("Shut Down...", Some(icons::COMPUTER), false),
        ];
        assert_eq!(menu_height(&items, true), 3 * START_ITEM_H + MENU_SEP_H + 6);
        assert_eq!(menu_hit(&items, 100, 5, true, START_MENU_W), Some(0));
        assert_eq!(menu_hit(&items, 100, 3 + START_ITEM_H + 2, true, START_MENU_W), Some(1));
        assert_eq!(menu_hit(&items, 100, 3 + 2 * START_ITEM_H + 3, true, START_MENU_W), None);
        assert_eq!(menu_hit(&items, 100, 3 + 2 * START_ITEM_H + MENU_SEP_H + 2, true, START_MENU_W), Some(3));
        assert_eq!(menu_hit(&items, 5, 5, true, START_MENU_W), None);
        let mut s = Surface::new(START_MENU_W as usize, menu_height(&items, true) as usize);
        draw_menu(&mut s, &items, Some(0), true);
        assert_eq!(s.pixels()[5 * START_MENU_W as usize + 150], color::NAVY);
    }

    #[test]
    fn context_menu_without_band() {
        let items = [Item::entry("New Folder", Some(icons::FOLDER), false), Item::entry("Open in Terminal", Some(icons::TERMINAL), false)];
        assert_eq!(menu_hit(&items, 50, 8, false, CONTEXT_MENU_W), Some(0));
        let mut s = Surface::new(CONTEXT_MENU_W as usize, menu_height(&items, false) as usize);
        draw_menu(&mut s, &items, None, false);
        assert_eq!(s.pixels()[5 * CONTEXT_MENU_W as usize + 5], color::FACE);
    }

    #[test]
    fn tray_clock_text_fits_inside_screen_and_clock_box() {
        let w = 1024;
        let c = clock_rect(w);
        assert!(c.right() <= w);
        let sample_text = "16384 MB  12:05 PM";
        let text_w = c.w - (4 + 2 * TRAY_ICON_W + 4) - 4;
        let offset = ((text_w - text_width(sample_text)) / 2).max(2);
        let draw_x = (c.x + 4 + 2 * TRAY_ICON_W + 4 + offset).min(c.right() - text_width(sample_text) - 4);
        let text_right = draw_x + text_width(sample_text);
        assert!(text_right <= c.right() - 4, "Tray text must not exceed clock right border");
        assert!(text_right < w, "Tray text must not be cut off by the screen edge");
    }
}
