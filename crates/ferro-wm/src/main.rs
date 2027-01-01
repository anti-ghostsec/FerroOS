//! ferro-wm: FerroOS Heavy's window manager. Every program's window gets a
//! Windows 95 frame (drawn by the `frame` module with ferro-gfx): a title
//! bar to drag it by, minimize, maximize and close buttons, borders to
//! resize it by. Click a window to bring it forward and give it the keyboard.
//!
//! It speaks the X11 protocol itself (no C libraries), so it's one static
//! binary like the rest of FerroOS. Programs that ask for the whole screen
//! (games) get it, without a frame.
//!
//! The taskbar along the bottom is part of it (the `bar` module draws it):
//! Start opens a menu of every installed program (`apps`), each open window
//! has a button to bring it forward or put it away, and there's a clock.
//!
//! There are several desktops (workspaces, `workspaces`): each window is on
//! one, and the taskbar shows the one in front and its windows' buttons.

mod appearance;
mod apps;
mod bar;
mod battery;
mod desktop;
mod frame;
mod idle;
mod later;
mod popups;
mod search;
mod tray;
mod windows;
mod workspaces;

use appearance::Appearance;
use bar::{BarPart, Desks, Item, Task};
use ferro_gfx::{color, icons, Rect, Surface};
use frame::{Look, Part};
use std::collections::HashMap;
use windows::WindowStore;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// The few X11 names (atoms) the window manager uses.
struct Atoms {
    wm_protocols: Atom,
    wm_delete_window: Atom,
    wm_state: Atom,
    net_wm_name: Atom,
    utf8_string: Atom,
    net_wm_state: Atom,
    net_wm_state_fullscreen: Atom,
    net_wm_state_modal: Atom,
    /// On every desktop (a pager's or `wmctrl -b add,sticky`'s ask).
    net_wm_state_sticky: Atom,
    net_wm_window_type: Atom,
    net_wm_window_type_dock: Atom,
    net_wm_window_type_desktop: Atom,
    net_wm_window_type_dialog: Atom,
    net_wm_window_type_menu: Atom,
    net_wm_window_type_popup_menu: Atom,
    net_wm_window_type_dropdown_menu: Atom,
    net_wm_window_type_tooltip: Atom,
    net_wm_window_type_notification: Atom,
    net_wm_window_type_combo: Atom,
    net_wm_window_type_dnd: Atom,
    net_wm_window_type_utility: Atom,
    net_wm_window_type_splash: Atom,
    net_active_window: Atom,
    net_supported: Atom,
    net_client_list: Atom,
    net_wm_state_demands_attention: Atom,
    wm_hints: Atom,
    ferro_appearance: Atom,
    /// Which programs may see the screen until they quit (ferro-xgate writes it).
    ferro_screen: Atom,
    ferro_switches: Atom,
    xrootpmap_id: Atom,
    esetroot_pmap_id: Atom,
    ferro_tick: Atom,
    /// Where the Recycle Bin's icon is, for the file manager's drops.
    ferro_recycle_bin: Atom,
    /// The desktop's folder icons, one "x y w h path" line each, for the
    /// file manager to drop things into.
    ferro_desktop_folders: Atom,
    ferro_refresh: Atom,
    /// Files dropped on the desktop from the file manager: where they go.
    ferro_place: Atom,
    net_wm_pid: Atom,
    /// The folder a file manager window shows, for pinning that folder.
    ferro_current_dir: Atom,
    /// A sandboxed program asking for the Info window (ferro-info).
    ferro_info: Atom,
    /// The desktops (workspaces): how many, which is shown, their names,
    /// and which one each window is on.
    net_number_of_desktops: Atom,
    net_current_desktop: Atom,
    net_desktop_names: Atom,
    net_desktop_geometry: Atom,
    net_desktop_viewport: Atom,
    net_wm_desktop: Atom,
}

impl Atoms {
    fn new(conn: &RustConnection) -> Res<Self> {
        let get = |name: &str| -> Res<Atom> { Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom) };
        Ok(Self {
            wm_protocols: get("WM_PROTOCOLS")?,
            wm_delete_window: get("WM_DELETE_WINDOW")?,
            wm_state: get("WM_STATE")?,
            net_wm_name: get("_NET_WM_NAME")?,
            utf8_string: get("UTF8_STRING")?,
            net_wm_state: get("_NET_WM_STATE")?,
            net_wm_state_fullscreen: get("_NET_WM_STATE_FULLSCREEN")?,
            net_wm_state_modal: get("_NET_WM_STATE_MODAL")?,
            net_wm_state_sticky: get("_NET_WM_STATE_STICKY")?,
            net_wm_state_demands_attention: get("_NET_WM_STATE_DEMANDS_ATTENTION")?,
            wm_hints: get("WM_HINTS")?,
            net_wm_window_type: get("_NET_WM_WINDOW_TYPE")?,
            net_wm_window_type_dock: get("_NET_WM_WINDOW_TYPE_DOCK")?,
            net_wm_window_type_desktop: get("_NET_WM_WINDOW_TYPE_DESKTOP")?,
            net_wm_window_type_dialog: get("_NET_WM_WINDOW_TYPE_DIALOG")?,
            net_wm_window_type_menu: get("_NET_WM_WINDOW_TYPE_MENU")?,
            net_wm_window_type_popup_menu: get("_NET_WM_WINDOW_TYPE_POPUP_MENU")?,
            net_wm_window_type_dropdown_menu: get("_NET_WM_WINDOW_TYPE_DROPDOWN_MENU")?,
            net_wm_window_type_tooltip: get("_NET_WM_WINDOW_TYPE_TOOLTIP")?,
            net_wm_window_type_notification: get("_NET_WM_WINDOW_TYPE_NOTIFICATION")?,
            net_wm_window_type_combo: get("_NET_WM_WINDOW_TYPE_COMBO")?,
            net_wm_window_type_dnd: get("_NET_WM_WINDOW_TYPE_DND")?,
            net_wm_window_type_utility: get("_NET_WM_WINDOW_TYPE_UTILITY")?,
            net_wm_window_type_splash: get("_NET_WM_WINDOW_TYPE_SPLASH")?,
            net_active_window: get("_NET_ACTIVE_WINDOW")?,
            net_supported: get("_NET_SUPPORTED")?,
            net_client_list: get("_NET_CLIENT_LIST")?,
            ferro_appearance: get("_FERRO_APPEARANCE")?,
            ferro_screen: get("_FERRO_SCREEN")?,
            ferro_switches: get("_FERRO_SWITCHES")?,
            xrootpmap_id: get("_XROOTPMAP_ID")?,
            esetroot_pmap_id: get("ESETROOT_PMAP_ID")?,
            ferro_tick: get("_FERRO_TICK")?,
            ferro_recycle_bin: get("_FERRO_RECYCLE_BIN")?,
            ferro_desktop_folders: get("_FERRO_DESKTOP_FOLDERS")?,
            ferro_refresh: get("_FERRO_REFRESH")?,
            ferro_place: get("_FERRO_PLACE")?,
            net_wm_pid: get("_NET_WM_PID")?,
            ferro_current_dir: get("_FERRO_CURRENT_DIR")?,
            ferro_info: get("_FERRO_INFO")?,
            net_number_of_desktops: get("_NET_NUMBER_OF_DESKTOPS")?,
            net_current_desktop: get("_NET_CURRENT_DESKTOP")?,
            net_desktop_names: get("_NET_DESKTOP_NAMES")?,
            net_desktop_geometry: get("_NET_DESKTOP_GEOMETRY")?,
            net_desktop_viewport: get("_NET_DESKTOP_VIEWPORT")?,
            net_wm_desktop: get("_NET_WM_DESKTOP")?,
        })
    }
}

/// One program window and the frame around it.
struct Managed {
    client: Window,
    frame: Window,
    pid: Option<u32>,
    class: String,
    /// The frame's place on screen.
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    title: String,
    /// Where it goes back to from maximized or full screen.
    restore: Option<(i32, i32, i32, i32)>,
    maximized: bool,
    fullscreen: bool,
    minimized: bool,
    /// Put away because the window it belongs to was: back with it.
    with_parent: bool,
    is_dialog: bool,
    /// The program window a dialog belongs to (its WM_TRANSIENT_FOR).
    parent: Option<Window>,
    /// It says it's one size only (its smallest and largest the same):
    /// opened at that size, never resized or maximized.
    fixed: bool,
    /// The smallest its frame gets: it said how small it can be.
    least: (i32, i32),
    /// Unmaps we caused ourselves (reparenting, minimizing), not the program closing its window.
    ignore_unmaps: u32,
    urgent: bool,
    /// Which of the frame cursors the frame shows (see FrameCursors).
    cursor: usize,
    /// The desktop it's on (`workspaces::ALL`: every one).
    desktop: u32,
}

/// Every window under `top` among `links` (a frame, its program's window, and
/// the program's window it belongs to), each after the one it belongs to.
/// Windows that say they belong to each other are gone through once.
fn family(links: &[(Window, Window, Option<Window>)], top: Window) -> Vec<Window> {
    let mut found = Vec::new();
    let mut waiting = vec![top];
    while let Some(at) = waiting.pop() {
        if at != top {
            found.push(at);
        }
        let Some(client) = links.iter().find(|l| l.0 == at).map(|l| l.1) else { continue };
        // Taken from the end: the last (frontmost) goes on first, to come out last.
        for l in links.iter().rev().filter(|l| l.2 == Some(client)) {
            if l.0 != top && !found.contains(&l.0) && !waiting.contains(&l.0) {
                waiting.push(l.0);
            }
        }
    }
    found
}

/// What the mouse is in the middle of doing.
enum Drag {
    Move {
        frame: Window,
        dx: i32,
        dy: i32,
    },
    /// While it's dragged only an outline follows (`outline`, at `now`),
    /// as in Windows 95: the window takes its new size once, when it's let
    /// go, so neither it nor its program redraws (and flashes) on the way.
    Resize {
        frame: Window,
        sides: (bool, bool, bool, bool),
        start: (i32, i32),
        origin: (i32, i32, i32, i32),
        now: (i32, i32, i32, i32),
        outline: [Window; 4],
    },
    Desktop {
        item: usize,
        start: (i32, i32),
        origin: (i32, i32),
        moved: bool,
        others: Vec<(usize, i32, i32)>,
    },
    DesktopSelect {
        start_x: i32,
        start_y: i32,
        cur_x: i32,
        cur_y: i32,
    },
    TaskBar {
        task: usize,
        start_x: i32,
        moved: bool,
        was_active: bool,
    },
}

struct Wm {
    conn: RustConnection,
    /// Whose notifications are popped up, for their right-click menu.
    popups: popups::Popups,
    /// The window they're shown in (dunst's).
    popup_windows: Vec<Window>,
    root: Window,
    screen_w: i32,
    screen_h: i32,
    depth: u8,
    visual: Visualid,
    gc: Gcontext,
    atoms: Atoms,
    /// By frame window.
    windows: HashMap<Window, Managed>,
    /// Frames, back to front.
    order: Vec<Window>,
    active: Option<Window>,
    drag: Option<Drag>,
    /// Desktop icons dragged over a window: drawn beside the pointer there
    /// (the desktop itself is under the window).
    drag_icon: Option<ferro_ui::DragIcon>,
    /// For desktop icons let go over another program's window (XDND).
    xdnd: ferro_ui::xdnd::Atoms,
    /// Events that came while a drop was being handed over: handled next.
    held: Vec<Event>,
    /// The pointer over a frame's edges: arrows that say it resizes.
    cursors: FrameCursors,
    /// The taskbar's window.
    bar: Window,
    /// Other programs' tray icons, docked in the taskbar.
    tray: tray::Tray,
    /// Frames in the order their windows opened: the taskbar's buttons.
    tasks: Vec<Window>,
    /// The taskbar shows something that has changed.
    bar_stale: bool,
    /// The Start menu or context menu, while it's open.
    menu: Option<Menu>,
    /// The flyout submenu (e.g. Programs or Settings), while it's open.
    submenu: Option<Menu>,
    /// The tertiary flyout submenu (e.g. category apps), while it's open.
    nested_submenu: Option<Menu>,
    /// Where the pointer last was while a menu was open: which way it's
    /// heading decides whether passing over items may close a flyout.
    menu_pointer: (i32, i32),
    /// In-memory cache of installed applications.
    app_cache: Option<Vec<apps::App>>,
    /// Timestamp when application cache was last updated.
    app_cache_time: Option<std::time::Instant>,
    /// Desktop items manager (files, folders, shortcuts).
    desktop: desktop::DesktopManager,
    /// Window placement persistence across sessions.
    window_store: WindowStore,
    /// Pinned applications on the taskbar.
    pinned_apps: Vec<bar::PinnedApp>,
    /// Last click time on window title bar for double click maximize detection.
    last_title_click: Option<(std::time::Instant, Window)>,
    /// Last click time and item index on desktop for double click launch.
    last_desktop_click: Option<(std::time::Instant, usize)>,
    /// Desktop appearance and theme settings.
    appearance: Appearance,
    /// The wallpaper at the screen's size; none for a plain colour. The only
    /// picture of the desktop kept: the file's own can be many times bigger,
    /// and the display server has the finished desktop.
    desktop_bg: Option<Surface<'static>>,
    /// Dedicated desktop window beneath all client windows for fast hardware-composited desktop.
    desktop_win: Window,
    /// Root window background pixmap for flicker-free desktop and hardware caching.
    root_pixmap: Pixmap,
    /// Windows minimized by Show Desktop shortcut (Win+D).
    show_desktop_minimized: Option<Vec<Window>>,
    /// Privacy and kill switch choices.
    store: ferro_sandbox::store::Store,
    keymap: ferro_ui::Keymap,
    /// The keys that start the Snipping Tool: Print Screen's and Insert's.
    print_keys: Vec<u8>,
    /// The Windows key is down and nothing else was pressed with it yet:
    /// letting it go opens the Start menu, as on Windows.
    super_alone: bool,
    /// What's been typed in the Start menu, while it shows what matches.
    search: Option<String>,
    /// A click on the one desktop icon already selected: let go without a
    /// drag and with no second click soon after, its name is typed.
    rename_armed: Option<usize>,
    rename_soon: Option<(usize, std::time::Instant)>,
    /// Programs asked to close (their process, and when): looked at again
    /// a moment later (`reap_closed`).
    closing: std::cell::RefCell<Vec<(u32, std::time::Instant)>>,
    /// When the Desktop folder last changed, as last seen: something saved
    /// or downloaded there shows without a refresh.
    desktop_changed: Option<std::time::SystemTime>,
    /// Alt+Tab's list while Alt is held: its window, the windows (most
    /// recently used first) and the one picked.
    switcher: Option<(Window, Vec<Window>, usize)>,
    flash_tick: u32,
    /// What the pointer is on in the taskbar, where, and the box saying so.
    tray_tooltip: Option<(String, Rect, Window)>,
    /// The Recycle Bin's place as last published, and how many it holds.
    bin_published: Option<Rect>,
    /// The folder icons last published (`_FERRO_DESKTOP_FOLDERS`).
    folders_published: String,
    bin_count: usize,
    last_tray_text: String,
    /// The computer's battery, if it has one.
    battery: Option<battery::Battery>,
    /// The programs using the microphone and the camera right now, shown
    /// in the tray while they do.
    in_use: (Option<String>, Option<String>),
    /// The programs allowed to see the screen (until they quit), likewise.
    screen_seen_by: Option<String>,
    last_clock_text: String,
    /// How many desktops there are, and the one on screen (from 0).
    desktops: u32,
    current_desktop: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SubmenuKind {
    Programs,
    Settings,
    Category(String),
    View,
    SortBy,
    New,
}

/// One line of an open menu and what choosing it does.
/// What the menu on a name being typed does to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditOp {
    Undo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

#[derive(Clone, Debug)]
enum Choice {
    /// The menu on a desktop item's name while it's typed.
    EditName(EditOp),
    /// New > Folder (true) or Text Document: made, then named, as on Windows.
    NewOnDesktop(bool),
    /// The Start menu's search: what's been typed (it does nothing clicked).
    SearchLine(String),
    /// Something the search found: a program, a setting, a file or a folder.
    Found {
        label: String,
        command: String,
        icon: ferro_gfx::icons::Icon,
        /// A file or folder found: where it is (for Open file location).
        path: Option<std::path::PathBuf>,
    },
    Submenu(SubmenuKind),
    Run(apps::App),
    Action {
        label: &'static str,
        command: String,
        icon: Option<ferro_gfx::icons::Icon>,
    },
    PinTaskbar {
        name: String,
        exec: String,
    },
    UnpinTaskbar(usize),
    CreateDesktopShortcut {
        name: String,
        exec: String,
    },
    /// Hide from Start menu: by the program's `.desktop` file.
    HideFromStart(String),
    /// Show Hidden Programs (N): brings back everything hidden.
    ShowHidden(String),
    DeleteDesktopItem(usize),
    RenameDesktopItem(usize),
    DesktopProperties(usize),
    CutDesktopSelection,
    CopyDesktopSelection,
    PasteToDesktop,
    ToggleAutoArrange(bool),
    ToggleAlignToGrid(bool),
    ArrangeIconsByName,
    ArrangeIconsByType,
    #[allow(dead_code)]
    AlignToGrid,
    RefreshDesktop,
    WindowRestore(Window),
    WindowMinimize(Window),
    WindowMaximize(Window),
    WindowClose(Window),
    ToggleShowDesktop,
    /// The notification pop-up right-clicked, closed: its window, and where.
    ClosePopup {
        window: Window,
        x: i16,
        y: i16,
    },
    /// A window to another desktop (or, `workspaces::ALL`, to all of them).
    MoveToDesktop {
        frame: Window,
        desk: u32,
        label: String,
    },
    NewDesktop,
    CloseDesktop(u32),
    LogOff,
    ShutDown,
    Restart,
    RestartDesktop,
    Separator,
}

struct Menu {
    window: Window,
    x: i32,
    y: i32,
    choices: Vec<Choice>,
    hover: Option<usize>,
    with_band: bool,
    width: i32,
    layout: bar::MenuLayout,
    #[allow(dead_code)]
    kind: Option<SubmenuKind>,
}

impl Menu {
    fn items(&self) -> Vec<Item<'_>> {
        self.choices
            .iter()
            .map(|c| match c {
                Choice::Submenu(SubmenuKind::Programs) => Item::entry("Programs", Some(icons::FOLDER), true),
                Choice::Submenu(SubmenuKind::Settings) => Item::entry("Settings", Some(icons::COMPUTER), true),
                Choice::Submenu(SubmenuKind::Category(cat)) => Item::entry(cat, Some(apps::category_icon(cat)), true),
                Choice::Submenu(SubmenuKind::View) => Item::entry("View", None, true),
                Choice::Submenu(SubmenuKind::SortBy) => Item::entry("Sort by", None, true),
                Choice::Submenu(SubmenuKind::New) => Item::entry("New", None, true),
                Choice::Run(app) => {
                    let icon = if app.terminal {
                        Some(icons::TERMINAL)
                    } else if app.exec.contains("file") || app.name.contains("File") {
                        Some(icons::FOLDER)
                    } else {
                        Some(icons::FILE)
                    };
                    Item::entry(&app.name, icon, false)
                }
                Choice::Action { label, icon, .. } => Item::entry(label, *icon, false),
                Choice::PinTaskbar { .. } => Item::entry("Pin to taskbar", Some(icons::FERRO), false),
                Choice::UnpinTaskbar(_) => Item::entry("Unpin from taskbar", Some(icons::RECYCLE), false),
                Choice::CreateDesktopShortcut { .. } => Item::entry("Create Desktop Shortcut", Some(icons::COMPUTER), false),
                Choice::HideFromStart(_) => Item::entry("Hide from Start menu", Some(icons::RECYCLE), false),
                Choice::ShowHidden(label) => Item::entry(label, Some(icons::FOLDER), false),
                Choice::DeleteDesktopItem(_) => Item::entry("Delete", Some(icons::RECYCLE), false),
                Choice::RenameDesktopItem(_) => Item::entry("Rename", None, false),
                Choice::SearchLine(text) => Item::entry(text, Some(icons::HELP), false),
                Choice::Found { label, icon, .. } => Item::entry(label, Some(*icon), false),
                Choice::NewOnDesktop(true) => Item::entry("Folder", Some(icons::FOLDER), false),
                Choice::NewOnDesktop(false) => Item::entry("Text Document", Some(icons::FILE), false),
                Choice::EditName(op) => Item::entry(
                    match op {
                        EditOp::Undo => "Undo",
                        EditOp::Cut => "Cut",
                        EditOp::Copy => "Copy",
                        EditOp::Paste => "Paste",
                        EditOp::Delete => "Delete",
                        EditOp::SelectAll => "Select All",
                    },
                    None,
                    false,
                ),
                Choice::DesktopProperties(_) => Item::entry("Properties", None, false),
                Choice::CutDesktopSelection => Item::entry("Cut", None, false),
                Choice::CopyDesktopSelection => Item::entry("Copy", None, false),
                Choice::PasteToDesktop => Item::entry("Paste", None, false),
                Choice::ToggleAutoArrange(on) => {
                    let label = if *on { "[v] Auto arrange icons" } else { "[  ] Auto arrange icons" };
                    Item::entry(label, None, false)
                }
                Choice::ToggleAlignToGrid(on) => {
                    let label = if *on { "[v] Align icons to grid" } else { "[  ] Align icons to grid" };
                    Item::entry(label, None, false)
                }
                Choice::RefreshDesktop => Item::entry("Refresh", None, false),
                Choice::ArrangeIconsByName => Item::entry("Arrange by Name", None, false),
                Choice::ArrangeIconsByType => Item::entry("Arrange by Type", None, false),
                Choice::AlignToGrid => Item::entry("Align to Grid", None, false),
                Choice::WindowRestore(_) => Item::entry("Restore", None, false),
                Choice::WindowMinimize(_) => Item::entry("Minimize", None, false),
                Choice::WindowMaximize(_) => Item::entry("Maximize", None, false),
                Choice::ClosePopup { .. } => Item::entry("Close", None, false),
                Choice::WindowClose(_) => Item::entry("Close", None, false),
                Choice::ToggleShowDesktop => Item::entry("Show the desktop", Some(icons::COMPUTER), false),
                Choice::MoveToDesktop { label, .. } => Item::entry(label, None, false),
                Choice::NewDesktop => Item::entry("New desktop", Some(icons::COMPUTER), false),
                Choice::CloseDesktop(_) => Item::entry("Close desktop", None, false),
                Choice::LogOff => Item::entry("Log Off...", Some(icons::FERRO), false),
                Choice::ShutDown => Item::entry("Shut Down...", Some(icons::COMPUTER), false),
                Choice::Restart => Item::entry("Restart...", Some(icons::COMPUTER), false),
                Choice::RestartDesktop => Item::entry("Restart Desktop", Some(icons::FERRO), false),
                Choice::Separator => Item::Separator,
            })
            .collect()
    }
}

/// Where installed programs describe themselves.
fn app_dirs() -> Vec<String> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(format!("{home}/.local/share/applications"));
    }
    dirs.push("/usr/local/share/applications".to_string());
    dirs.push("/usr/share/applications".to_string());
    dirs
}

/// The time for the taskbar, as Windows 95 showed it: `10:14 PM`.
fn clock_text() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    #[cfg(unix)]
    let (hour, minute) = {
        // SAFETY: localtime_r fills the zeroed struct it's given.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let t = now.try_into().unwrap_or(0);
        unsafe { libc::localtime_r(&t, &mut tm) };
        (tm.tm_hour as u64, tm.tm_min as u64)
    };
    #[cfg(not(unix))]
    let (hour, minute) = (now / 3600 % 24, now / 60 % 60);
    clock_format(hour, minute)
}

fn clock_format(hour: u64, minute: u64) -> String {
    let h12 = if hour.is_multiple_of(12) { 12 } else { hour % 12 };
    format!("{h12}:{minute:02} {}", if hour < 12 { "AM" } else { "PM" })
}

fn full_date_text() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    #[cfg(unix)]
    {
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let t = now.try_into().unwrap_or(0);
        unsafe { libc::localtime_r(&t, &mut tm) };
        let weekdays = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        let months = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
        let wday = weekdays.get(tm.tm_wday as usize).copied().unwrap_or("");
        let mon = months.get(tm.tm_mon as usize).copied().unwrap_or("");
        let day = tm.tm_mday;
        let year = 1900 + tm.tm_year;
        format!("{wday}, {mon} {day}, {year}")
    }
    #[cfg(not(unix))]
    {
        "Today".into()
    }
}

/// Which programs are using the microphone and the camera now: a sound
/// card's recording side that's running, and the programs holding one open
/// (/dev/snd/pcm...c), and any program holding a camera (/dev/video*) open.
/// Not the recording's owner the kernel gives: shared (ferro-audio's
/// dsnoop), that's whoever opened it first, which may have ended long ago.
fn devices_in_use() -> (Option<String>, Option<String>) {
    let running = glob_dirs("/proc/asound", "card", &["pcm"], "c")
        .into_iter()
        .flat_map(|pcm| glob_dirs(&pcm, "sub", &[], ""))
        .any(|sub| std::fs::read_to_string(format!("{sub}/status")).is_ok_and(|t| t.contains("state: RUNNING")));
    let mic = running.then(|| names(&holding(is_recording_device)).unwrap_or_else(|| "A program".into()));
    let cameras = std::fs::read_dir("/dev").map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("video"))).unwrap_or(false);
    let cam = if cameras { names(&holding(|t| t.starts_with("/dev/video"))) } else { None };
    (mic, cam)
}

/// A sound card's recording side: /dev/snd/pcmC0D6c.
fn is_recording_device(target: &str) -> bool {
    target.strip_prefix("/dev/snd/pcmC").is_some_and(|t| t.ends_with('c') && t.contains('D'))
}

/// The names of the programs (that can be seen: this person's) holding a
/// file `wanted` open, each once.
fn holding(wanted: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let pid = p.file_name().to_string_lossy().into_owned();
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let holds = std::fs::read_dir(p.path().join("fd"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|fd| std::fs::read_link(fd.path()).is_ok_and(|t| wanted(&t.to_string_lossy())));
        if holds {
            if let Some(name) = std::fs::read_to_string(p.path().join("comm")).ok().map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()) {
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// "arecord", "arecord and Sprig", "arecord, Sprig and 1 more".
fn names(list: &[String]) -> Option<String> {
    match list {
        [] => None,
        [one] => Some(one.clone()),
        [a, b] => Some(format!("{a} and {b}")),
        [a, b, rest @ ..] => Some(format!("{a}, {b} and {} more", rest.len())),
    }
}

/// The folders in `dir` named `prefix`... (then, inside each, those named
/// one of `then`... and ending `suffix`): /proc/asound's cards and their
/// recording sides.
fn glob_dirs(dir: &str, prefix: &str, then: &[&str], suffix: &str) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with(prefix) {
            continue;
        }
        let path = e.path().to_string_lossy().into_owned();
        if then.is_empty() {
            if name.ends_with(suffix) {
                out.push(path);
            }
        } else {
            for inner in then {
                out.extend(glob_dirs(&path, inner, &[], suffix));
            }
        }
    }
    out
}

/// Tells other programs (GTK, Qt, the browser) how big to make their text, as
/// dots to the inch: 96 is as ever. They go by it from their next start.
fn text_in_programs(percent: i32) {
    launch(&format!("echo 'Xft.dpi: {}' | xrdb -nocpp -merge -", 96 * percent / 100));
}

/// The system tray text: true memory footprint (in MB) and clock, as on Lite.
fn tray_text() -> String {
    let clock = clock_text();
    match ferro_sys::MemInfo::read() {
        Some(m) => {
            let mb = (m.footprint_kb() + 512) / 1024;
            format!("{mb} MB  {clock}")
        }
        None => clock,
    }
}

/// Starts a program by its command line, detached from the window manager.
/// The pointer's shapes over a frame, from X's cursor font: the arrow, then
/// left-right, up-down, and the four corners.
struct FrameCursors([u32; 7]);

impl FrameCursors {
    fn new(conn: &RustConnection) -> Res<Self> {
        let font = conn.generate_id()?;
        conn.open_font(font, b"cursor")?;
        // left_ptr, sb_h_double_arrow, sb_v_double_arrow, top_left_corner,
        // top_right_corner, bottom_left_corner, bottom_right_corner.
        let mut ids = [0u32; 7];
        for (id, glyph) in ids.iter_mut().zip([68u16, 108, 116, 134, 136, 12, 14]) {
            *id = conn.generate_id()?;
            conn.create_glyph_cursor(*id, font, font, glyph, glyph + 1, 0, 0, 0, 0xffff, 0xffff, 0xffff)?;
        }
        conn.close_font(font)?;
        Ok(FrameCursors(ids))
    }

    fn for_sides(l: bool, t: bool, r: bool, b: bool) -> usize {
        match (l, t, r, b) {
            (true, true, _, _) => 3,
            (_, true, true, _) => 4,
            (true, _, _, true) => 5,
            (_, _, true, true) => 6,
            (_, true, _, _) | (_, _, _, true) => 2,
            (true, _, _, _) | (_, _, true, _) => 1,
            _ => 0,
        }
    }
}

/// When the person last started something from the desktop, the taskbar, the
/// Start menu or a key (ms since 1970): a window that then asks to come
/// forward may, as it was asked for.
static LAST_LAUNCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn mark_launch() {
    LAST_LAUNCH.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
}

/// The Task Manager through the gate, which starts it so that it opens and
/// works when memory is full: nothing else (a shell, ferro-gpu) to load first.
fn launch_task_manager() -> bool {
    const GATE: &str = "/usr/local/bin/ferro-xgate";
    const TASK_MANAGER: &str = "/usr/local/bin/ferro-taskmgr";
    if ![GATE, TASK_MANAGER].iter().all(|p| std::path::Path::new(p).exists()) {
        return false;
    }
    let mut c = std::process::Command::new(GATE);
    c.args(["run", "--detach", TASK_MANAGER]).stdin(std::process::Stdio::null());
    c.spawn().is_ok()
}

fn launch(command: &str) {
    mark_launch();
    if command == "ferro-taskmgr" && launch_task_manager() {
        return;
    }
    // On the graphics card it's given (Display Properties, Graphics), when
    // the computer has more than one; ferro-gpu then runs it with /bin/sh.
    const GPU: &str = "/usr/local/bin/ferro-gpu";
    let mut cmd = if std::path::Path::new(GPU).exists() {
        let mut c = std::process::Command::new(GPU);
        c.args(["run", "--sh", command]);
        c
    } else {
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", command]);
        c
    };
    cmd.stdin(std::process::Stdio::null());
    // We ignore our finished children (no zombies); what we start mustn't
    // inherit that, or it can't wait for its own (a paste never comes back).
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let place = ferro_ui::steady::place(false);
        // SAFETY: only system calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                libc::signal(libc::SIGCHLD, libc::SIG_DFL);
                ferro_ui::steady::as_ordinary();
                place.take();
                Ok(())
            });
        }
    }
    if let Err(e) = cmd.spawn() {
        eprintln!("ferro-wm: {command}: {e}");
    }
}

fn restart_wm() -> ! {
    later::finish();
    let bin = std::ffi::CString::new("/usr/local/bin/ferro-wm").unwrap();
    let args = [bin.as_ptr(), std::ptr::null()];
    // Asks the gate from the person's share: that's where what the new one
    // starts will go.
    ferro_ui::steady::as_ordinary();
    unsafe {
        libc::execv(bin.as_ptr(), args.as_ptr());
    }
    std::process::exit(1);
}

/// Asked to start again by a signal: done by the main loop, within half a
/// second (the clock's tick wakes it).
static RELOAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn handle_reload(_: libc::c_int) {
    // What's still to be saved can't be waited for in here: the signal may
    // have come in the middle of that. Asked a second time, the main loop is
    // stuck: at once then, without it.
    if !RELOAD.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let bin = std::ffi::CString::new("/usr/local/bin/ferro-wm").unwrap();
    let args = [bin.as_ptr(), std::ptr::null()];
    // Asks the gate from the person's share: that's where what the new one
    // starts will go.
    ferro_ui::steady::as_ordinary();
    unsafe {
        libc::execv(bin.as_ptr(), args.as_ptr());
    }
    std::process::exit(1);
}

fn send_switches(s: ferro_sandbox::store::Switches) {
    #[cfg(unix)]
    {
        use std::io::Write;
        let b = |v: bool| if v { 1 } else { 0 };
        let line = format!("SWITCHES {} {} {} {} {}", b(s.network), b(s.microphone), b(s.camera), b(s.vpn), b(s.tor));
        if let Ok(mut stream) = std::os::unix::net::UnixStream::connect("/run/ferro/system.sock") {
            let _ = writeln!(stream, "{line}");
        }
    }
    #[cfg(not(unix))]
    {
        let _ = s;
    }
}

/// Key codes on the standard PC keyboard map every X server here uses.
const KEY_ESCAPE: u8 = 9;
const KEY_F4: u8 = 70;
const KEY_E: u8 = 26;
const KEY_D: u8 = 40;
const KEY_L: u8 = 46;
const KEY_SUPER_L: u8 = 133;
const KEY_SUPER_R: u8 = 134;
const KEY_RETURN: u8 = 36;
const KEY_F2: u8 = 68;
const KEY_F5: u8 = 71;
const KEY_DELETE: u8 = 119;
const KEY_END: u8 = 115;
const KEY_C: u8 = 54;
const KEY_X: u8 = 53;
const KEY_V: u8 = 55;
const KEY_A: u8 = 38;
const KEY_S: u8 = 39;
const KEY_PRINT: u8 = 107;
const KEY_N: u8 = 57;
const KEY_TAB: u8 = 23;
const KEY_ALT_L: u8 = 64;
const KEY_ALT_R: u8 = 108;
const KEY_UP: u8 = 111;
const KEY_LEFT: u8 = 113;
const KEY_RIGHT: u8 = 114;
const KEY_DOWN: u8 = 116;

/// The held-down keys as X11 numbers them.
const SHIFT: u16 = 1;
const CAPS_LOCK: u16 = 2;
const CONTROL: u16 = 4;
const ALT: u16 = 8;
const NUM_LOCK: u16 = 16;
const SUPER: u16 = 64; // Mod4

/// The keys that work whatever window has the typing: what they need held
/// down, the key, and what they do.
const SHORTCUTS: [(u16, u8, Shortcut); 25] = [
    (CONTROL | SHIFT, KEY_ESCAPE, Shortcut::TaskManager),
    (CONTROL, KEY_ESCAPE, Shortcut::StartMenu),
    (ALT, KEY_F4, Shortcut::CloseWindow),
    (0, KEY_SUPER_L, Shortcut::StartMenu),
    (0, KEY_SUPER_R, Shortcut::StartMenu),
    (SUPER, KEY_E, Shortcut::Files),
    (SUPER, KEY_D, Shortcut::ShowDesktop),
    (SUPER, KEY_L, Shortcut::LockScreen),
    (CONTROL | ALT, KEY_END, Shortcut::Panic),
    (0, KEY_PRINT, Shortcut::Snip),
    (SUPER | SHIFT, KEY_S, Shortcut::Snip),
    (SUPER, KEY_LEFT, Shortcut::Snap(Snap::Left)),
    (SUPER, KEY_RIGHT, Shortcut::Snap(Snap::Right)),
    (SUPER, KEY_UP, Shortcut::Snap(Snap::Up)),
    (SUPER, KEY_DOWN, Shortcut::Snap(Snap::Down)),
    (SUPER, KEY_V, Shortcut::ClipboardHistory),
    (SUPER, KEY_N, Shortcut::Notifications),
    (ALT, KEY_TAB, Shortcut::Switch(true)),
    (ALT | SHIFT, KEY_TAB, Shortcut::Switch(false)),
    // The desktops, as Windows 10 has them: Ctrl+Windows+arrows go from one
    // to the next, D makes another, F4 closes this one. With Shift the
    // window in front goes along.
    (CONTROL | SUPER, KEY_LEFT, Shortcut::Desktop(false)),
    (CONTROL | SUPER, KEY_RIGHT, Shortcut::Desktop(true)),
    (CONTROL | SUPER | SHIFT, KEY_LEFT, Shortcut::TakeToDesktop(false)),
    (CONTROL | SUPER | SHIFT, KEY_RIGHT, Shortcut::TakeToDesktop(true)),
    (CONTROL | SUPER, KEY_D, Shortcut::NewDesktop),
    (CONTROL | SUPER, KEY_F4, Shortcut::CloseDesktop),
];

/// Alt+Tab's box: its width, its rows' height, and how many it shows.
const SWITCH_W: i32 = 460;
const SWITCH_ROW: i32 = 28;
const SWITCH_ROWS: usize = 12;

/// Where Windows+arrow puts the window in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Snap {
    /// The left half of the screen.
    Left,
    Right,
    /// Maximized.
    Up,
    /// Back from maximized or a half; from its own size, minimized.
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shortcut {
    Snap(Snap),
    /// What was copied lately, to paste again (Windows+V).
    ClipboardHistory,
    /// The notifications shown lately (Windows+N).
    Notifications,
    /// Alt+Tab (forward) and Alt+Shift+Tab: from window to window.
    Switch(bool),
    /// To the next desktop (true) or the one before.
    Desktop(bool),
    /// The same, taking the window in front along.
    TakeToDesktop(bool),
    NewDesktop,
    CloseDesktop,
    TaskManager,
    StartMenu,
    CloseWindow,
    Files,
    ShowDesktop,
    LockScreen,
    /// The Snipping Tool: a box dragged over the screen, saved.
    Snip,
    /// Power off this instant: no saving, no clean shutdown. With the power
    /// gone the disk's keys go from memory and only the passphrase opens it.
    Panic,
}

/// Which shortcut a key press is, if any. Caps Lock and Num Lock being on
/// (they count as held keys) changes nothing.
/// The Print Screen and Insert keys' symbols.
const XK_PRINT: u32 = 0xff61;
const XK_INSERT: u32 = 0xff63;

/// Every key this keyboard has `keysym` on (keyboards differ in which).
fn keycodes_for(conn: &RustConnection, keysym: u32) -> Vec<u8> {
    let setup = conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let Ok(Ok(map)) = conn.get_keyboard_mapping(min, max - min + 1).map(|c| c.reply()) else { return Vec::new() };
    let per = usize::from(map.keysyms_per_keycode).max(1);
    map.keysyms.chunks(per).enumerate().filter(|(_, syms)| syms.contains(&keysym)).map(|(i, _)| min + i as u8).collect()
}

fn shortcut(state: u16, key: u8) -> Option<Shortcut> {
    let held = state & !(CAPS_LOCK | NUM_LOCK) & (SHIFT | CONTROL | ALT | SUPER);
    SHORTCUTS.iter().find(|(mods, k, _)| *k == key && *mods == held).map(|s| s.2)
}

/// No new USB devices until the password is typed (heavy/ferro-usb-lock);
/// check-password lets them in again.
pub const USB_LOCK: &str = "sudo -n /usr/local/sbin/ferro-usb-lock lock";
/// Notifications held while the screen saver (or the lock) is up: dunst
/// shows them over every window, the lock's too, where anyone at the
/// screen could read them. They're shown once it's gone. Paused already
/// (Do not disturb, in the notifications window): left paused.
pub const HUSH: &str = "hushed=$(dunstctl is-paused 2>/dev/null); dunstctl set-paused true 2>/dev/null";
/// And back, after.
pub const UNHUSH: &str = "[ \"$hushed\" = true ] || dunstctl set-paused false 2>/dev/null";
/// No sound while the screen is locked (heavy/ferro-quiet): what was
/// playing isn't heard by whoever is at the computer. Paused players stay
/// paused; the sound itself comes back once the password's been given.
pub const QUIET: &str = "quiet=$(/usr/local/bin/ferro-quiet on 2>/dev/null)";
/// And back, after.
pub const UNQUIET: &str = "/usr/local/bin/ferro-quiet off \"$quiet\" 2>/dev/null";
/// The password box over the locked screen, until it's the right one.
pub const LOGON: &str = "ferro-logon /usr/local/lib/ferro-heavy/check-password \"${XDG_RUNTIME_DIR:-/tmp}/ferro-lock-name\"";

const MIN_W: i32 = 112;
const MIN_H: i32 = frame::TOP + frame::BOTTOM + 1;

/// The window manager is started by the gate (ferro-xgate), which then knows this
/// process for it and lets it see the whole screen; started any other way it would be
/// looked at like any program. So unless the gate started it, it asks the
/// gate to. Where there's no gate, `ferro-xgate run` just starts it.
#[cfg(unix)]
fn through_the_gate() {
    use std::os::unix::process::CommandExt;
    const GATE: &str = "/usr/local/bin/ferro-xgate";
    const ME: &str = "/usr/local/bin/ferro-wm";
    if std::env::var_os("FERRO_XGATE_RUN").is_some() {
        // The programs it starts are started as any other: not theirs to inherit.
        std::env::remove_var("FERRO_XGATE_RUN");
    } else if std::path::Path::new(GATE).exists() && std::env::current_exe().is_ok_and(|e| e.as_os_str() == ME) {
        // (Comes back only if the gate's program couldn't be run.)
        let _ = std::process::Command::new(GATE).arg("run").arg(ME).args(std::env::args_os().skip(1)).exec();
    }
}

fn main() {
    #[cfg(unix)]
    through_the_gate();
    #[cfg(unix)]
    ferro_ui::steady::take_share();
    // ferro-xgate lets this see the whole screen; no other program may take
    // it over (debug it) to do so. Its /proc files then being root's say so.
    #[cfg(unix)]
    // SAFETY: only changes a flag of this process.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
    }
    // Windows still move, close and open when memory is full.
    #[cfg(unix)]
    ferro_ui::steady::stay_in_memory();
    let ended = run();
    // (The screen is gone: what was still to be saved is, all the same.)
    later::finish();
    if let Err(e) = ended {
        eprintln!("ferro-wm: {e}");
        std::process::exit(1);
    }
}

/// The wallpaper chosen, as big as the screen.
fn wallpaper(a: &Appearance, w: i32, h: i32) -> Option<Surface<'static>> {
    let img = ferro_gfx::DecodedImage::load_from_file(a.wallpaper.as_ref()?)?;
    let mut s = Surface::new(w as usize, h as usize);
    s.draw_image_scaled(Rect::new(0, 0, w, h), &img);
    Some(s)
}

fn run() -> Res<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = conn.setup().roots[screen_num].clone();
    let root = screen.root;
    let appearance = Appearance::load();
    // Only one window manager can ask for this: it fails if another runs.
    let mask = EventMask::SUBSTRUCTURE_REDIRECT
        | EventMask::SUBSTRUCTURE_NOTIFY
        | EventMask::STRUCTURE_NOTIFY
        | EventMask::PROPERTY_CHANGE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::KEY_PRESS;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask).background_pixel(appearance.desktop_color))?
        .check()
        .map_err(|_| "another window manager is running")?;
    conn.clear_area(false, root, 0, 0, 0, 0)?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, root, &CreateGCAux::new().graphics_exposures(0))?;
    let _ = conn.change_pointer_control(1, 1, 0, true, true);
    let atoms = Atoms::new(&conn)?;
    // Finished programs we started are forgotten, not kept as zombies.
    #[cfg(unix)]
    // SAFETY: installing signal handlers.
    unsafe {
        libc::signal(libc::SIGCHLD, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, handle_reload as *const () as libc::sighandler_t);
        libc::signal(libc::SIGUSR1, handle_reload as *const () as libc::sighandler_t);
        // Reloaded from inside that handler, this copy starts with the
        // signal still blocked: unblocked, or a second reload never comes.
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGHUP);
        libc::sigaddset(&mut set, libc::SIGUSR1);
        libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
    }
    let (screen_w, screen_h) = ferro_ui::screen_size(&conn, root)?;
    let bar_win = conn.generate_id()?;
    conn.create_window(
        screen.root_depth,
        bar_win,
        root,
        0,
        (screen_h - bar::HEIGHT) as i16,
        screen_w as u16,
        bar::HEIGHT as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(color::FACE)
            .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW),
    )?;
    conn.map_window(bar_win)?;
    let tick_atom = atoms.ferro_tick;
    std::thread::spawn(move || {
        let Ok((tick, _)) = x11rb::connect(None) else { return };
        let event = ClientMessageEvent::new(32, bar_win, tick_atom, [0; 5]);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if tick.send_event(false, bar_win, EventMask::NO_EVENT, event).is_err() || tick.flush().is_err() {
                return;
            }
        }
    });

    let keymap = ferro_ui::Keymap::load(&conn)?;
    let pinned_apps = bar::load_pinned();
    let icon_size = Appearance::load().icon_size;
    desktop::start_with(icon_size);
    let desktop_mgr = desktop::DesktopManager::new(screen_w, screen_h);
    let window_store = WindowStore::load();

    let desktop_bg = wallpaper(&appearance, screen_w, screen_h);
    let root_pixmap = conn.generate_id()?;
    conn.create_pixmap(screen.root_depth, root_pixmap, root, screen_w as u16, screen_h as u16)?;

    let desktop_win = conn.generate_id()?;
    conn.create_window(
        screen.root_depth,
        desktop_win,
        root,
        0,
        0,
        screen_w as u16,
        (screen_h - bar::HEIGHT) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new().override_redirect(1).background_pixel(appearance.desktop_color).event_mask(
            EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION | EventMask::LEAVE_WINDOW,
        ),
    )?;
    conn.change_property32(PropMode::REPLACE, desktop_win, atoms.net_wm_window_type, AtomEnum::ATOM, &[atoms.net_wm_window_type_desktop])?;
    conn.map_window(desktop_win)?;
    conn.configure_window(desktop_win, &ConfigureWindowAux::new().stack_mode(StackMode::BELOW))?;
    let xdnd = ferro_ui::xdnd::Atoms::new(&conn).map_err(|e| e.to_string())?;

    let cursors = FrameCursors::new(&conn)?;
    let tray = tray::Tray::new(&conn, root, screen_num, screen.root_visual)?;
    let mut wm = Wm {
        root,
        screen_w,
        screen_h,
        bar: bar_win,
        tray,
        tasks: Vec::new(),
        bar_stale: true,
        menu: None,
        submenu: None,
        nested_submenu: None,
        menu_pointer: (0, 0),
        app_cache: None,
        app_cache_time: None,
        desktop: desktop_mgr,
        window_store,
        pinned_apps,
        last_title_click: None,
        popups: popups::Popups::start(),
        popup_windows: Vec::new(),
        last_desktop_click: None,
        depth: screen.root_depth,
        visual: screen.root_visual,
        gc,
        atoms,
        windows: HashMap::new(),
        order: Vec::new(),
        active: None,
        drag: None,
        drag_icon: None,
        xdnd,
        held: Vec::new(),
        cursors,
        appearance,
        desktop_bg,
        desktop_win,
        root_pixmap,
        show_desktop_minimized: None,
        store: {
            let mut store = ferro_sandbox::store::Store::load(ferro_sandbox::store::DEFAULT_PATH);
            store.switches = store.switches.enforced();
            store
        },
        keymap,
        print_keys: Vec::new(),
        super_alone: false,
        search: None,
        rename_armed: None,
        rename_soon: None,
        closing: std::cell::RefCell::new(Vec::new()),
        desktop_changed: None,
        switcher: None,
        flash_tick: 0,
        tray_tooltip: None,
        bin_published: None,
        folders_published: String::new(),
        bin_count: desktop::count_trash_items(),
        last_tray_text: tray_text(),
        battery: battery::read(),
        in_use: (None, None),
        screen_seen_by: None,
        last_clock_text: clock_text(),
        desktops: workspaces::load(),
        current_desktop: 0,
        conn,
    };
    // The desktop reloading: back on the desktop that was shown.
    if let Some(d) = wm.cardinal(root, wm.atoms.net_current_desktop) {
        wm.current_desktop = d.min(wm.desktops - 1);
    }
    wm.announce()?;
    // The clipboard history (Windows+V), kept in its memory; one only.
    launch("ferro-clipboard --daemon");
    // A newer release offered when it's out (one watcher a session, not
    // another each time the desktop reloads).
    launch("command -v ferro-updates >/dev/null && exec flock -n \"${XDG_RUNTIME_DIR:-/tmp}/ferro-updates-$(id -u).lock\" ferro-updates --watch");
    // The startup sound, once a session: not again when the desktop reloads.
    launch("m=\"${XDG_RUNTIME_DIR:-/tmp}/ferro-started-$(id -u)\"; [ -e \"$m\" ] || { : >\"$m\"; ferro-sound startup; }");
    // The shortcuts come to us first, with or without the lock keys on.
    // Print Screen is wherever this keyboard has it (laptops differ).
    // And on Insert alone: many keyboards share one key for Insert and Print
    // Screen, sending Insert unless Fn is held. Shift+Insert and Ctrl+Insert
    // (paste and copy) still reach programs; only plain Insert snips.
    wm.print_keys = keycodes_for(&wm.conn, XK_PRINT);
    wm.print_keys.extend(keycodes_for(&wm.conn, XK_INSERT));
    let print = wm.print_keys.iter().map(|&k| (0, k));
    for (mods, key) in SHORTCUTS.iter().map(|(m, k, _)| (*m, *k)).chain(print) {
        for locks in [0, CAPS_LOCK, NUM_LOCK, CAPS_LOCK | NUM_LOCK] {
            let _ = wm.conn.grab_key(true, root, ModMask::from(mods | locks), key, GrabMode::ASYNC, GrabMode::ASYNC);
        }
    }
    // Windows that were there before us.
    let existing = wm.conn.query_tree(root)?.reply()?.children;
    for win in existing {
        let attrs = wm.conn.get_window_attributes(win)?.reply()?;
        // Tray icons the last desktop had (the screen got them back when
        // it ended): into the taskbar again, not framed as windows.
        if !attrs.override_redirect && wm.is_tray_icon(win) {
            wm.dock(win)?;
        } else if attrs.map_state == MapState::VIEWABLE && attrs.override_redirect {
            wm.popup_shown(win)?;
        } else if attrs.map_state == MapState::VIEWABLE && !attrs.override_redirect {
            wm.manage(win, true)?;
        }
    }
    wm.paint_desktop()?;
    wm.conn.flush()?;
    if wm.appearance.text_size != 100 {
        text_in_programs(wm.appearance.text_size);
    }
    // The screen saver (and the lock) when the computer's been left.
    idle::start();
    // Screens plugged in from now on.
    ferro_ui::screens::start();
    loop {
        if RELOAD.load(std::sync::atomic::Ordering::Relaxed) {
            restart_wm();
        }
        let event = wm.conn.wait_for_event()?;
        let mut events = Vec::with_capacity(16);
        events.push(event);
        while let Ok(Some(next)) = wm.conn.poll_for_event() {
            events.push(next);
        }

        let mut pending_motion: Option<MotionNotifyEvent> = None;
        for ev in events {
            if let Event::MotionNotify(m) = ev {
                pending_motion = Some(m);
            } else {
                if let Some(m) = pending_motion.take() {
                    if let Err(e) = wm.handle(Event::MotionNotify(m)) {
                        eprintln!("ferro-wm: {e}");
                    }
                }
                if let Err(e) = wm.handle(ev) {
                    eprintln!("ferro-wm: {e}");
                }
            }
        }
        if let Some(m) = pending_motion.take() {
            if let Err(e) = wm.handle(Event::MotionNotify(m)) {
                eprintln!("ferro-wm: {e}");
            }
        }
        // What came while a drop was handed to a program: nothing's lost.
        while !wm.held.is_empty() {
            for ev in std::mem::take(&mut wm.held) {
                if let Err(e) = wm.handle(ev) {
                    eprintln!("ferro-wm: {e}");
                }
            }
        }

        if std::mem::take(&mut wm.bar_stale) {
            wm.paint_bar()?;
        }
        wm.conn.flush()?;
    }
}

/// Fits a window (its frame) inside the screen above the taskbar: moved in
/// first, then made smaller if it still doesn't fit, so no part of it (an
/// app's sign-in button, say) ends up under the taskbar or off the screen.
fn fit_rect(x: i32, y: i32, w: i32, h: i32, screen_w: i32, work_h: i32) -> (i32, i32, i32, i32) {
    let w = w.min(screen_w).max(1);
    let h = h.min(work_h).max(1);
    let x = x.min(screen_w - w).max(0);
    let y = y.min(work_h - h).max(0);
    (x, y, w, h)
}

impl Wm {
    /// The screen's height above the taskbar: where windows live.
    fn work_h(&self) -> i32 {
        self.screen_h - bar::HEIGHT
    }

    /// Sends part of a drawn surface to a window, in pieces so no request
    /// outgrows what the server accepts.
    fn blit(&self, win: Window, s: &Surface, stride: i32, (x, y, w, h): (i32, i32, i32, i32)) -> Res<()> {
        self.blit_at(win, s, stride, (x, y), (x, y), (w, h))
    }

    /// Sends a portion `(src_x, src_y, w, h)` of surface `s` to position `(dst_x, dst_y)` on `win`.
    fn blit_at(&self, win: Window, s: &Surface, stride: i32, (src_x, src_y): (i32, i32), (dst_x, dst_y): (i32, i32), (w, h): (i32, i32)) -> Res<()> {
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        let px = s.pixels();
        let rows_per = (48 * 1024 / (w as usize * 4)).max(1) as i32;
        let mut row = 0;
        let mut data = Vec::with_capacity((w * rows_per * 4) as usize);
        while row < h {
            let n = rows_per.min(h - row);
            data.clear();
            for j in 0..n {
                let start = ((src_y + row + j) * stride + src_x) as usize;
                for p in &px[start..start + w as usize] {
                    data.extend_from_slice(&p.to_le_bytes());
                }
            }
            self.conn.put_image(ImageFormat::Z_PIXMAP, win, self.gc, w as u16, n as u16, dst_x as i16, (dst_y + row) as i16, 0, self.depth, &data)?;
            row += n;
        }
        Ok(())
    }

    fn paint_bar(&self) -> Res<()> {
        let is_flash_phase = (self.flash_tick % 2) == 1;
        // A button never goes blank: a window whose title we have as empty
        // is asked again (a read that failed once isn't kept forever), and
        // one that really has none shows its program's name.
        let names: Vec<(Window, String)> = self
            .tasks
            .iter()
            .filter_map(|f| self.windows.get(f))
            .filter(|m| m.title.trim().is_empty())
            .map(|m| {
                let fresh = self.title_of(m.client);
                (m.frame, if fresh.trim().is_empty() { m.class.clone() } else { fresh })
            })
            .collect();
        let tasks: Vec<Task> = self
            .shown_tasks()
            .iter()
            .filter_map(|f| self.windows.get(f))
            .map(|m| {
                let title = names.iter().find(|(f, _)| *f == m.frame).map_or(m.title.as_str(), |(_, t)| t.as_str());
                Task { title, icon: bar::task_icon(&m.class), active: self.active == Some(m.frame), flashing: m.urgent && is_flash_phase }
            })
            .collect();
        let mut s = Surface::new(self.screen_w as usize, bar::HEIGHT as usize);
        let in_use = (self.in_use.0.is_some(), self.in_use.1.is_some(), self.screen_seen_by.is_some());
        bar::draw(
            &mut s,
            self.bar_w(),
            &tasks,
            &self.pinned_apps,
            self.tray.apps(),
            self.desks(is_flash_phase),
            self.menu.is_some(),
            &self.last_tray_text,
            Some(&self.store.switches),
            in_use,
            self.battery,
        );
        self.blit(self.bar, &s, self.screen_w, (0, 0, self.screen_w, bar::HEIGHT))
    }

    /// How far the taskbar goes, but for the battery at its end.
    pub(crate) fn bar_w(&self) -> i32 {
        bar::rest_of(self.screen_w, self.battery.is_some())
    }

    /// Says what the pointer is on in the taskbar, just over it; none: away.
    fn show_tip(&mut self, tip: Option<(String, Rect)>) -> Res<()> {
        let now = self.tray_tooltip.as_ref();
        if now.map(|(t, r, _)| (t, r)) == tip.as_ref().map(|(t, r)| (t, r)) {
            return Ok(());
        }
        if let Some((_, _, old)) = self.tray_tooltip.take() {
            self.conn.destroy_window(old)?;
        }
        let Some((text, at)) = tip else { return Ok(()) };
        let s = bar::tip(&text, self.screen_w);
        let (w, h) = (s.width as i32, s.height as i32);
        let x = (at.x + at.w / 2 - w / 2).min(self.screen_w - w - 4).max(2);
        // The picture is the window's background: the display server draws
        // it, however often it's uncovered.
        let pic = self.conn.generate_id()?;
        self.conn.create_pixmap(self.depth, pic, self.root, w as u16, h as u16)?;
        self.blit(pic, &s, w, (0, 0, w, h))?;
        let win = self.conn.generate_id()?;
        self.conn.create_window(
            self.depth,
            win,
            self.root,
            x as i16,
            (self.work_h() - h - 2) as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new().override_redirect(1).background_pixmap(pic),
        )?;
        self.conn.free_pixmap(pic)?;
        self.conn.map_window(win)?;
        self.tray_tooltip = Some((text, at, win));
        Ok(())
    }

    /// Every half second (and straight after a delete): the Recycle Bin's count, whoever put
    /// things in it (the file manager, the image viewer, a program), and
    /// where its icon is, for the file manager to drop things on.
    fn keep_bin_current(&mut self) -> Res<()> {
        // And where the folder icons are: a file dropped from the file
        // manager on one goes into that folder, not onto the desktop.
        let folders: String = self
            .desktop
            .items
            .iter()
            .filter_map(|item| match &item.kind {
                // (A name with a line break in it would garble the list.)
                desktop::ItemKind::Folder(path) if !path.to_string_lossy().contains('\n') => {
                    let r = item.rect();
                    Some(format!("{} {} {} {} {}\n", r.x, r.y, r.w, r.h, path.display()))
                }
                _ => None,
            })
            .collect();
        if folders != self.folders_published {
            let utf8 = self.atoms.utf8_string;
            self.conn.change_property8(PropMode::REPLACE, self.root, self.atoms.ferro_desktop_folders, utf8, folders.as_bytes())?;
            self.folders_published = folders;
        }
        let Some((idx, rect)) = self.desktop.bin() else { return Ok(()) };
        if self.bin_published != Some(rect) {
            self.bin_published = Some(rect);
            let v = [rect.x as u32, rect.y as u32, rect.w as u32, rect.h as u32];
            self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms.ferro_recycle_bin, AtomEnum::CARDINAL, &v)?;
        }
        // Every tick (half a second): a folder listing, cheap enough that
        // the count follows a delete or Empty without a visible wait.
        let count = desktop::count_trash_items();
        if count != self.bin_count {
            self.bin_count = count;
            let before = self.desktop.items[idx].visual_rect();
            self.desktop.items[idx].label = desktop::bin_label(count);
            let after = self.desktop.items[idx].visual_rect();
            // Only the icon and its label are drawn again.
            let (x, y) = (before.x.min(after.x), before.y.min(after.y));
            let r = Rect::new(x, y, before.right().max(after.right()) - x, before.bottom().max(after.bottom()) - y);
            self.paint_desktop_rect(r)?;
        }
        Ok(())
    }

    fn reload_wallpaper(&mut self) {
        // The old one first, so both are never held.
        self.desktop_bg = None;
        self.desktop_bg = wallpaper(&self.appearance, self.screen_w, self.screen_h);
    }

    /// A picture to draw the desktop's `r` on, with its background there. As
    /// big as the screen, but only what's drawn on takes memory, for as long
    /// as it's being drawn.
    fn desktop_canvas(&self, r: Rect) -> Surface<'static> {
        let mut s = Surface::new(self.screen_w as usize, self.screen_h as usize);
        match &self.desktop_bg {
            Some(bg) => s.copy_from(bg, r),
            None => s.fill(r, self.appearance.desktop_color),
        }
        s
    }

    fn paint_full_desktop(&mut self) -> Res<()> {
        let (w, h) = (self.screen_w, self.screen_h);
        let mut canvas = self.desktop_canvas(Rect::new(0, 0, w, h));
        for (i, item) in self.desktop.items.iter().enumerate() {
            let selected = self.desktop.is_selected(i);
            let ren = self.desktop.renaming.as_ref().filter(|r| r.item_idx == i);
            let thumb = self.desktop.thumbnails.get(&item.id);
            desktop::draw_item(&mut canvas, item, selected, false, ren, thumb);
        }
        self.blit(self.root_pixmap, &canvas, w, (0, 0, w, h))?;
        let _ = self.conn.change_window_attributes(self.root, &ChangeWindowAttributesAux::new().background_pixmap(self.root_pixmap));
        let _ = self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms.xrootpmap_id, AtomEnum::PIXMAP, &[self.root_pixmap]);
        let _ = self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms.esetroot_pmap_id, AtomEnum::PIXMAP, &[self.root_pixmap]);

        if let Some(h_idx) = self.desktop.hovered {
            if self.drag.is_none() {
                if let Some(item) = self.desktop.items.get(h_idx) {
                    let selected = self.desktop.is_selected(h_idx);
                    let ren = self.desktop.renaming.as_ref().filter(|r| r.item_idx == h_idx);
                    let thumb = self.desktop.thumbnails.get(&item.id);
                    desktop::draw_item(&mut canvas, item, selected, true, ren, thumb);
                }
            }
        }
        if let Some(rb) = self.desktop.rubberband {
            desktop::focus_rect(&mut canvas, rb);
        }
        self.blit(self.desktop_win, &canvas, w, (0, 0, w, self.work_h()))?;
        Ok(())
    }

    fn paint_desktop_rect(&mut self, rect: Rect) -> Res<()> {
        let w = self.screen_w;
        let r = rect.intersect(&Rect::new(0, 0, w, self.work_h()));
        if r.w <= 0 || r.h <= 0 {
            return Ok(());
        }
        let mut canvas = self.desktop_canvas(r);
        for (i, item) in self.desktop.items.iter().enumerate() {
            if item.visual_rect().intersect(&r).w > 0 && item.visual_rect().intersect(&r).h > 0 {
                let selected = self.desktop.is_selected(i);
                let hovered = self.drag.is_none() && self.desktop.hovered == Some(i);
                let ren = self.desktop.renaming.as_ref().filter(|r| r.item_idx == i);
                let thumb = self.desktop.thumbnails.get(&item.id);
                desktop::draw_item(&mut canvas, item, selected, hovered, ren, thumb);
            }
        }
        if let Some(rb) = self.desktop.rubberband {
            if rb.intersect(&r).w > 0 && rb.intersect(&r).h > 0 {
                desktop::focus_rect(&mut canvas, rb);
            }
        }
        self.blit_at(self.desktop_win, &canvas, w, (r.x, r.y), (r.x, r.y), (r.w, r.h))?;
        Ok(())
    }

    fn border_strips(&self, r: Rect) -> [Rect; 4] {
        [
            Rect::new(r.x - 2, r.y - 2, r.w + 4, 4),
            Rect::new(r.x - 2, r.bottom() - 2, r.w + 4, 4),
            Rect::new(r.x - 2, r.y - 2, 4, r.h + 4),
            Rect::new(r.right() - 2, r.y - 2, 4, r.h + 4),
        ]
    }

    fn paint_desktop(&mut self) -> Res<()> {
        let (w, h) = (self.screen_w, self.screen_h);
        self.desktop.refresh(w, h);
        self.paint_full_desktop()
    }

    fn paint_desktop_surface(&mut self) -> Res<()> {
        self.paint_full_desktop()
    }

    fn send_configure_notify(&self, client: Window, x: i32, y: i32, w: i32, h: i32) -> Res<()> {
        let note = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT,
            sequence: 0,
            event: client,
            window: client,
            above_sibling: NONE,
            x: x as i16,
            y: y as i16,
            width: w as u16,
            height: h as u16,
            border_width: 0,
            override_redirect: false,
        };
        let _ = self.conn.send_event(false, client, EventMask::STRUCTURE_NOTIFY, note);
        let mut note_root = note;
        note_root.event = self.root;
        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, note_root);
        Ok(())
    }

    fn place_move(&mut self, frame_win: Window, x: i32, y: i32) -> Res<()> {
        let (client, fullscreen, w, h) = {
            let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
            (m.x, m.y) = (x, y);
            (m.client, m.fullscreen, m.w, m.h)
        };
        self.conn.configure_window(frame_win, &ConfigureWindowAux::new().x(x).y(y))?;
        let (cx, cy, cw, ch) = if fullscreen { (0, 0, w, h) } else { (frame::LEFT, frame::TOP, frame::inner(w, h).0, frame::inner(w, h).1) };
        self.send_configure_notify(client, x + cx, y + cy, cw, ch)?;
        Ok(())
    }

    fn get_apps(&mut self) -> &[apps::App] {
        let now = std::time::Instant::now();
        let stale = match self.app_cache_time {
            Some(t) => now.duration_since(t).as_secs() > 30,
            None => true,
        };
        if stale || self.app_cache.is_none() {
            self.app_cache = Some(apps::visible(apps::installed(&app_dirs()), &apps::hidden()));
            self.app_cache_time = Some(now);
        }
        self.app_cache.as_deref().unwrap_or(&[])
    }

    fn paint_menu(&self) -> Res<()> {
        let Some(menu) = &self.menu else { return Ok(()) };
        let items = menu.items();
        let mut s = Surface::new(menu.layout.width as usize, menu.layout.height as usize);
        bar::draw_menu_with_layout(&mut s, &items, menu.hover, menu.with_band, &menu.layout);
        self.blit(menu.window, &s, menu.layout.width, (0, 0, menu.layout.width, menu.layout.height))
    }

    fn paint_submenu(&self) -> Res<()> {
        let Some(sub) = &self.submenu else { return Ok(()) };
        let items = sub.items();
        let mut s = Surface::new(sub.layout.width as usize, sub.layout.height as usize);
        bar::draw_menu_with_layout(&mut s, &items, sub.hover, false, &sub.layout);
        self.blit(sub.window, &s, sub.layout.width, (0, 0, sub.layout.width, sub.layout.height))
    }

    fn paint_nested_submenu(&self) -> Res<()> {
        let Some(nested) = &self.nested_submenu else { return Ok(()) };
        let items = nested.items();
        let mut s = Surface::new(nested.layout.width as usize, nested.layout.height as usize);
        bar::draw_menu_with_layout(&mut s, &items, nested.hover, false, &nested.layout);
        self.blit(nested.window, &s, nested.layout.width, (0, 0, nested.layout.width, nested.layout.height))
    }

    /// Opens the classic Windows 95 / Lite Start menu: Programs, Documents, Settings,
    /// Help, Run, Log Off, Shut Down.
    fn open_menu(&mut self) -> Res<()> {
        let choices = vec![
            Choice::Submenu(SubmenuKind::Programs),
            Choice::Action {
                label: "Documents",
                command: "sh -c 'mkdir -p \"$HOME/Documents\" && ferro-files \"$HOME/Documents\"'".into(),
                icon: Some(icons::FILE),
            },
            Choice::Action { label: "My Computer", command: "ferro-files \"My Computer\"".into(), icon: Some(icons::COMPUTER) },
            Choice::Submenu(SubmenuKind::Settings),
            Choice::Action {
                label: "Help",
                // FerroOS's help text, in a window it can be scrolled in.
                command: "ferro-programs --view Help /usr/local/share/ferro/help.txt".into(),
                icon: Some(icons::HELP),
            },
            Choice::Action { label: "Run...", command: "sh -c 'ferro-terminal || lxterminal'".into(), icon: Some(icons::TERMINAL) },
            Choice::SearchLine("Type to search".into()),
            Choice::Separator,
            Choice::LogOff,
            Choice::Restart,
            Choice::ShutDown,
        ];
        self.spawn_menu(0, None, choices, true, bar::START_MENU_W, None)
    }

    /// A key while the Start menu is open: letters search, as on Windows.
    /// True if it was the search's.
    fn search_key(&mut self, e: &KeyPressEvent) -> Res<bool> {
        let is_start = self.menu.as_ref().is_some_and(|m| m.with_band && m.kind.is_none()) && self.submenu.is_none();
        if !is_start || u16::from(e.state) & (CONTROL | ALT | SUPER) != 0 {
            return Ok(false);
        }
        let mut query = self.search.clone().unwrap_or_default();
        match self.keymap.typed(e) {
            // Space only once something's typed (before, it picks the item).
            ferro_ui::Key::Char(' ') if query.is_empty() => return Ok(false),
            ferro_ui::Key::Char(c) if !c.is_control() && query.chars().count() < 40 => query.push(c),
            ferro_ui::Key::Backspace if self.search.is_some() => {
                query.pop();
                if query.is_empty() {
                    self.open_menu()?;
                    return Ok(true);
                }
            }
            ferro_ui::Key::Enter if self.search.is_some() && self.menu.as_ref().is_some_and(|m| m.hover.is_none()) => {
                let first = self.menu.as_ref().and_then(|m| {
                    m.choices.iter().find_map(|c| match c {
                        Choice::Found { command, .. } => Some(command.clone()),
                        _ => None,
                    })
                });
                self.close_menu()?;
                if let Some(command) = first {
                    launch(&command);
                }
                return Ok(true);
            }
            _ => return Ok(false),
        }
        self.show_search(query)?;
        Ok(true)
    }

    /// The Start menu as what matches `query`: programs, then settings, then
    /// files and folders in the home folder.
    fn show_search(&mut self, query: String) -> Res<()> {
        let q = query.to_lowercase();
        let mut found: Vec<(u8, Choice)> = Vec::new();
        for app in self.get_apps() {
            if let Some(r) = search::rank(&app.name, &q) {
                found.push((r, Choice::Run(app.clone())));
            }
        }
        let mut found_settings: Vec<(u8, Choice)> = search::SETTINGS
            .iter()
            .filter_map(|(name, cmd)| {
                search::rank(name, &q)
                    .map(|r| (r, Choice::Found { label: (*name).to_string(), command: (*cmd).to_string(), icon: icons::COMPUTER, path: None }))
            })
            .collect();
        found.sort_by_key(|f| f.0);
        found.truncate(6);
        found_settings.sort_by_key(|f| f.0);
        found_settings.dedup_by(|a, b| matches!((&a.1, &b.1), (Choice::Found { command: x, .. }, Choice::Found { command: y, .. }) if x == y));
        found_settings.truncate(3);
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        let room = 12usize.saturating_sub(found.len() + found_settings.len());
        let files = search::files(&home, &q, room).into_iter().map(|(name, path, dir)| {
            let quoted = ferro_associations::shell_quote(&path.to_string_lossy());
            let command = if dir { format!("ferro-files {quoted}") } else { ferro_associations::resolve_command_for_path(&path) };
            Choice::Found { label: name, command, icon: if dir { icons::FOLDER } else { icons::FILE }, path: Some(path) }
        });
        let mut choices = vec![Choice::SearchLine(format!("{query}_")), Choice::Separator];
        choices.extend(found.into_iter().chain(found_settings).map(|f| f.1));
        choices.extend(files);
        if choices.len() == 2 {
            choices.push(Choice::SearchLine("Nothing found".into()));
        }
        self.spawn_menu(0, None, choices, true, bar::START_MENU_W, None)?;
        self.search = Some(query);
        Ok(())
    }

    fn open_submenu(&mut self, kind: SubmenuKind, parent_item_idx: usize) -> Res<()> {
        let (menu_x, menu_w, menu_y, top) = {
            let Some(menu) = &self.menu else { return Ok(()) };
            let items = menu.items();
            let mut top = 3;
            for item in items.iter().take(parent_item_idx) {
                top += bar::item_height(item, menu.with_band);
            }
            (menu.x, menu.width, menu.y, top)
        };
        let sub_choices = match kind {
            SubmenuKind::View => vec![
                Choice::ToggleAutoArrange(self.desktop.auto_arrange),
                Choice::ToggleAlignToGrid(self.desktop.align_to_grid),
            ],
            SubmenuKind::SortBy => vec![
                Choice::ArrangeIconsByName,
                Choice::ArrangeIconsByType,
            ],
            SubmenuKind::New => vec![
                Choice::NewOnDesktop(true),
                Choice::NewOnDesktop(false),
                Choice::Action {
                    label: "Terminal Shortcut",
                    command: "sh -c 's=\"$HOME/Desktop/Terminal.desktop\"; printf \"[Desktop Entry]\\nName=Terminal\\nExec=ferro-terminal\\nType=Application\\n\" > \"$s\" && chmod 700 \"$s\"'".into(),
                    icon: Some(icons::TERMINAL),
                },
            ],
            SubmenuKind::Programs => {
                let progs = self.get_apps().to_vec();
                let mut choices = Vec::new();
                for &cat in apps::CATEGORIES {
                    if progs.iter().any(|a| a.category == cat) {
                        choices.push(Choice::Submenu(SubmenuKind::Category(cat.to_string())));
                    }
                }
                if !choices.is_empty() {
                    choices.push(Choice::Separator);
                }
                choices.push(Choice::Action {
                    label: "Command Prompt",
                    command: "sh -c 'ferro-terminal || lxterminal || xterm'".into(),
                    icon: Some(icons::TERMINAL),
                });
                choices.push(Choice::Action { label: "Files", command: "ferro-files".into(), icon: Some(icons::FOLDER) });
                choices.push(Choice::Action { label: "Task Manager", command: "ferro-taskmgr".into(), icon: Some(icons::TASKMGR) });
                choices
            }
            SubmenuKind::Settings => vec![
                Choice::Action { label: "Control Panel", command: "ferro-settings".into(), icon: Some(icons::COMPUTER) },
                Choice::Action { label: "Network & Internet...", command: "ferro-network".into(), icon: Some(icons::NETWORK) },
                Choice::Action { label: "Appearance & Display...", command: "ferro-appearance".into(), icon: Some(icons::COMPUTER) },
                Choice::Action { label: "File Associations...", command: "ferro-associations".into(), icon: Some(icons::FILE) },
                Choice::Action { label: "Date & Time...", command: "ferro-datetime".into(), icon: Some(icons::CLOCK) },
                Choice::Action { label: "Volume Control...", command: "ferro-volume".into(), icon: Some(icons::SPEAKER) },
                Choice::Action { label: "Task Manager", command: "ferro-taskmgr".into(), icon: Some(icons::TASKMGR) },
                Choice::Action { label: "Encrypt a Drive...", command: "ferro-drives".into(), icon: Some(icons::DRIVE) },
                Choice::Action {
                    label: "Add Programs & Drivers...",
                    command: "ferro-programs".into(),
                    icon: Some(icons::DRIVE),
                },
            ],
            SubmenuKind::Category(_) => return Ok(()),
        };
        let dummy = Menu {
            window: 0,
            x: 0,
            y: 0,
            choices: sub_choices.clone(),
            hover: None,
            with_band: false,
            width: 0,
            layout: bar::MenuLayout::default(),
            kind: Some(kind.clone()),
        };
        let items = dummy.items();
        let layout = bar::menu_layout(&items, false, Some(self.work_h() - 20));
        let sub_w = layout.width;
        let sub_h = layout.height;
        let sub_x = (menu_x + menu_w - 2).clamp(0, (self.screen_w - sub_w).max(0));
        let sub_y = (menu_y + top).clamp(10, (self.work_h() - sub_h).max(0));

        self.close_submenu()?;
        let window = self.conn.generate_id()?;
        self.conn.create_window(
            self.depth,
            window,
            self.root,
            sub_x as i16,
            sub_y as i16,
            sub_w as u16,
            sub_h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new().override_redirect(1).background_pixel(color::FACE).event_mask(EventMask::EXPOSURE),
        )?;
        self.conn.map_window(window)?;
        self.conn.configure_window(window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;

        let submenu =
            Menu { window, x: sub_x, y: sub_y, choices: sub_choices, hover: None, with_band: false, width: sub_w, layout, kind: Some(kind) };
        self.submenu = Some(submenu);
        self.paint_submenu()?;
        Ok(())
    }

    fn open_nested_submenu(&mut self, kind: SubmenuKind, parent_item_idx: usize) -> Res<()> {
        let (parent_x, parent_w, parent_y, top) = {
            let Some(parent) = &self.submenu else { return Ok(()) };
            let items = parent.items();
            let top = if parent.layout.cols > 1 {
                let row = parent_item_idx % parent.layout.items_per_col;
                3 + row as i32 * bar::CONTEXT_ITEM_H
            } else {
                let mut t = 3;
                for item in items.iter().take(parent_item_idx) {
                    t += bar::item_height(item, false);
                }
                t
            };
            (parent.x, parent.width, parent.y, top)
        };

        let nested_choices = match &kind {
            SubmenuKind::Category(cat) => {
                let progs = self.get_apps().to_vec();
                let choices: Vec<Choice> = progs.into_iter().filter(|a| &a.category == cat).map(Choice::Run).collect();
                if choices.is_empty() {
                    return Ok(());
                }
                choices
            }
            _ => return Ok(()),
        };

        let nested_items: Vec<Item<'_>> = nested_choices
            .iter()
            .map(|c| match c {
                Choice::Run(app) => {
                    let icon = if app.terminal {
                        Some(icons::TERMINAL)
                    } else if app.exec.contains("file") || app.name.contains("File") {
                        Some(icons::FOLDER)
                    } else {
                        Some(icons::FILE)
                    };
                    Item::entry(&app.name, icon, false)
                }
                Choice::Action { label, icon, .. } => Item::entry(label, *icon, false),
                Choice::Separator => Item::Separator,
                _ => Item::Separator,
            })
            .collect();

        let layout = bar::menu_layout(&nested_items, false, Some(self.work_h() - 20));
        let nested_w = layout.width;
        let nested_h = layout.height;

        let right_x = parent_x + parent_w - 2;
        let nested_x = if right_x + nested_w <= self.screen_w { right_x } else { (parent_x - nested_w + 2).max(0) };
        let nested_y = (parent_y + top).clamp(10, (self.work_h() - nested_h).max(0));

        self.close_nested_submenu()?;
        let window = self.conn.generate_id()?;
        self.conn.create_window(
            self.depth,
            window,
            self.root,
            nested_x as i16,
            nested_y as i16,
            nested_w as u16,
            nested_h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new().override_redirect(1).background_pixel(color::FACE).event_mask(EventMask::EXPOSURE),
        )?;
        self.conn.map_window(window)?;
        self.conn.configure_window(window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;

        let nested_menu = Menu {
            window,
            x: nested_x,
            y: nested_y,
            choices: nested_choices,
            hover: None,
            with_band: false,
            width: nested_w,
            layout,
            kind: Some(kind),
        };
        self.nested_submenu = Some(nested_menu);
        self.paint_nested_submenu()?;
        Ok(())
    }

    fn open_desktop_menu(&mut self, x: i32, y: i32, hit: Option<usize>) -> Res<()> {
        let choices = match hit {
            Some(idx) => {
                let item = &self.desktop.items[idx];
                match &item.kind {
                    desktop::ItemKind::Files => vec![
                        Choice::Action { label: "Open", command: "ferro-files".into(), icon: Some(icons::FOLDER) },
                        Choice::Separator,
                        Choice::DesktopProperties(idx),
                    ],
                    desktop::ItemKind::RecycleBin => vec![
                        Choice::Action {
                            label: "Open",
                            command: "sh -c 'mkdir -p \"$HOME/.local/share/Trash\" && ferro-files \"$HOME/.local/share/Trash\"'".into(),
                            icon: Some(icons::RECYCLE),
                        },
                        Choice::Action { label: "Empty Recycle Bin", command: "ferro-files --empty-recycle-bin".into(), icon: None },
                        Choice::Separator,
                        Choice::DesktopProperties(idx),
                    ],
                    desktop::ItemKind::Shortcut { exec, .. } => vec![
                        Choice::Action { label: "Open", command: exec.clone(), icon: Some(item.icon) },
                        Choice::CutDesktopSelection,
                        Choice::CopyDesktopSelection,
                        Choice::RenameDesktopItem(idx),
                        Choice::Separator,
                        Choice::DeleteDesktopItem(idx),
                        Choice::Separator,
                        Choice::DesktopProperties(idx),
                    ],
                    desktop::ItemKind::Folder(path) => vec![
                        Choice::Action {
                            label: "Open",
                            command: format!("ferro-files {}", ferro_associations::shell_quote(&path.to_string_lossy())),
                            icon: Some(icons::FOLDER),
                        },
                        Choice::CutDesktopSelection,
                        Choice::CopyDesktopSelection,
                        Choice::RenameDesktopItem(idx),
                        Choice::Separator,
                        Choice::DeleteDesktopItem(idx),
                        Choice::Separator,
                        Choice::DesktopProperties(idx),
                    ],
                    desktop::ItemKind::File(path) => vec![
                        Choice::Action { label: "Open", command: ferro_associations::resolve_command_for_path(path), icon: Some(icons::FILE) },
                        Choice::CutDesktopSelection,
                        Choice::CopyDesktopSelection,
                        Choice::RenameDesktopItem(idx),
                        Choice::Separator,
                        Choice::DeleteDesktopItem(idx),
                        Choice::Separator,
                        Choice::DesktopProperties(idx),
                    ],
                }
            }
            None => {
                let mut items = vec![Choice::Submenu(SubmenuKind::View), Choice::Submenu(SubmenuKind::SortBy), Choice::RefreshDesktop];
                if desktop::has_clipboard() {
                    items.push(Choice::PasteToDesktop);
                }
                items.extend([
                    Choice::Separator,
                    Choice::Submenu(SubmenuKind::New),
                    Choice::Separator,
                    Choice::Action {
                        label: "Open in Terminal",
                        command: "sh -c 'mkdir -p \"$HOME/Desktop\" && cd \"$HOME/Desktop\" && (ferro-terminal || lxterminal || xterm)'".into(),
                        icon: Some(icons::TERMINAL),
                    },
                    Choice::Action { label: "Task Manager", command: "ferro-taskmgr".into(), icon: Some(icons::TASKMGR) },
                    Choice::RestartDesktop,
                    Choice::Separator,
                    Choice::Action { label: "Properties", command: "ferro-appearance".into(), icon: Some(icons::COMPUTER) },
                ]);
                items
            }
        };
        self.spawn_menu(x, Some(y), choices, false, bar::CONTEXT_MENU_W, None)
    }

    /// A window that isn't the desktop's to frame came up. If it's the
    /// notifications' (dunst's), right clicks on it come here: dunst can
    /// only close what's clicked, where people expect a menu. It takes every
    /// button on its window for itself before showing it, so they're taken
    /// a step above, on the screen, and only while it's up; those meant for
    /// anything else are passed on (`popup_press`).
    fn popup_shown(&mut self, window: Window) -> Res<()> {
        // (Gone again already is nothing to mind.)
        let class = self.conn.get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 64)?.reply();
        if !class.is_ok_and(|c| c.value.split(|&b| b == 0).nth(1) == Some(b"Dunst")) || self.popup_windows.contains(&window) {
            return Ok(());
        }
        self.popup_windows.push(window);
        self.conn.grab_button(
            false,
            self.root,
            EventMask::BUTTON_PRESS,
            GrabMode::SYNC,
            GrabMode::ASYNC,
            NONE,
            NONE,
            ButtonIndex::M3,
            ModMask::ANY,
        )?;
        Ok(())
    }

    fn popup_gone(&mut self, window: Window) -> Res<()> {
        self.popup_windows.retain(|&w| w != window);
        if self.popup_windows.is_empty() {
            self.conn.ungrab_button(ButtonIndex::M3, self.root, ModMask::ANY)?;
        }
        Ok(())
    }

    /// A right click while a pop-up is up: whether it's dealt with, its menu
    /// opened or the click passed on to the window it's meant for. (One on
    /// the desktop itself, or with a menu open, goes on as any other.)
    fn popup_press(&mut self, e: ButtonPressEvent) -> Res<bool> {
        let on_popup = self.popup_windows.contains(&e.child);
        let pass = self.menu.is_none() && e.child != NONE && !on_popup;
        self.conn.allow_events(if pass { Allow::REPLAY_POINTER } else { Allow::ASYNC_POINTER }, e.time)?;
        if pass {
            return Ok(true);
        }
        if self.menu.is_some() || !on_popup {
            return Ok(false);
        }
        let Ok(at) = self.conn.get_geometry(e.child)?.reply() else { return Ok(true) };
        self.open_popup_menu(ButtonPressEvent { event: e.child, child: NONE, event_x: e.root_x - at.x, event_y: e.root_y - at.y, ..e })?;
        Ok(true)
    }

    /// The menu of a notification popped up in the corner: no more from
    /// that program, where to have them again, or close it.
    fn open_popup_menu(&mut self, e: ButtonPressEvent) -> Res<()> {
        let mut choices: Vec<Choice> = self
            .popups
            .apps()
            .into_iter()
            .map(|(app, ids)| Choice::Found {
                label: format!("Turn off pop-ups from {}", ferro_gfx::ellipsize(app.trim(), 28)),
                // No more of them, and the ones there now go.
                command: format!("ferro-notifications --off {}", ferro_associations::shell_quote(&app))
                    + &ids.iter().map(|id| format!("; dunstctl close {id}")).collect::<String>(),
                icon: icons::GLYPH_CLOSE,
                path: None,
            })
            .collect();
        if !choices.is_empty() {
            choices.push(Choice::Separator);
        }
        choices.extend([
            Choice::Action { label: "Choose which programs pop up...", command: "ferro-notifications --apps".into(), icon: None },
            Choice::Separator,
            Choice::ClosePopup { window: e.event, x: e.event_x, y: e.event_y },
        ]);
        self.spawn_menu(i32::from(e.root_x), Some(i32::from(e.root_y)), choices, false, bar::CONTEXT_MENU_W, None)
    }

    /// Closes one: dunst does that itself on a right click let go over it,
    /// so it's told of the one that was made.
    fn close_popup(&mut self, window: Window, x: i16, y: i16) -> Res<()> {
        let release = ButtonReleaseEvent {
            response_type: BUTTON_RELEASE_EVENT,
            detail: 3,
            sequence: 0,
            time: CURRENT_TIME,
            root: self.root,
            event: window,
            child: NONE,
            root_x: x,
            root_y: y,
            event_x: x,
            event_y: y,
            state: KeyButMask::BUTTON3,
            same_screen: true,
        };
        self.conn.send_event(false, window, EventMask::BUTTON_RELEASE, release)?;
        Ok(())
    }

    fn spawn_menu(&mut self, x: i32, y: Option<i32>, choices: Vec<Choice>, with_band: bool, width: i32, kind: Option<SubmenuKind>) -> Res<()> {
        self.close_menu()?;
        let window = self.conn.generate_id()?;
        let dummy = Menu {
            window,
            x: 0,
            y: 0,
            choices: choices.clone(),
            hover: None,
            with_band,
            width,
            layout: bar::MenuLayout::default(),
            kind: kind.clone(),
        };
        let items = dummy.items();
        let mut layout = bar::menu_layout(&items, with_band, Some(self.work_h() - 20));
        let h = layout.height;
        let w = layout.width.max(width).max(if with_band || layout.cols > 1 { 0 } else { bar::menu_width(&items) });
        if layout.cols == 1 {
            layout.width = w;
        }
        let pos_y = y.unwrap_or((self.work_h() - h).max(0)).clamp(0, (self.work_h() - h).max(0));
        let pos_x = x.clamp(0, (self.screen_w - w).max(0));
        let menu = Menu { window, x: pos_x, y: pos_y, choices, hover: None, with_band, width: w, layout, kind };
        self.conn.create_window(
            self.depth,
            window,
            self.root,
            pos_x as i16,
            pos_y as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new().override_redirect(1).background_pixel(color::FACE).event_mask(EventMask::EXPOSURE),
        )?;
        self.conn.map_window(window)?;
        self.conn.configure_window(window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        let mask = EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION;
        self.conn.grab_pointer(false, window, mask, GrabMode::ASYNC, GrabMode::ASYNC, NONE, NONE, CURRENT_TIME)?;
        // The keyboard too, so the arrow keys, Enter and Esc work the menu.
        let _ = self.conn.grab_keyboard(false, self.root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
        self.menu = Some(menu);
        self.bar_stale = true;
        self.paint_menu()?;
        Ok(())
    }

    fn close_nested_submenu(&mut self) -> Res<()> {
        if let Some(nested) = self.nested_submenu.take() {
            let _ = self.conn.destroy_window(nested.window);
        }
        Ok(())
    }

    fn close_submenu(&mut self) -> Res<()> {
        self.close_nested_submenu()?;
        if let Some(sub) = self.submenu.take() {
            let _ = self.conn.destroy_window(sub.window);
        }
        Ok(())
    }

    /// Whether the pointer, moving from where it last was to (rx, ry), is
    /// heading for the open `flyout` of `parent`: inside the triangle from
    /// its last position to the flyout's near edge. Menus everywhere do this
    /// so a diagonal move across other items doesn't close the flyout.
    fn heading_into(&self, flyout: Option<&Menu>, parent: Option<&Menu>, rx: i32, ry: i32) -> bool {
        let (Some(f), Some(p)) = (flyout, parent) else { return false };
        let (px, py) = self.menu_pointer;
        // The flyout's edge nearest its parent.
        let edge = if f.x >= p.x + p.width / 2 { f.x } else { f.x + f.width };
        if (rx - px).abs() + (ry - py).abs() == 0 || (edge - px).signum() != (rx - px).signum() {
            return false;
        }
        let (ax, ay, bx, by) = (edge, f.y - 4, edge, f.y + f.layout.height + 4);
        let side = |x1: i32, y1: i32, x2: i32, y2: i32| i64::from(x2 - x1) * i64::from(ry - y1) - i64::from(y2 - y1) * i64::from(rx - x1);
        let (d1, d2, d3) = (side(px, py, ax, ay), side(ax, ay, bx, by), side(bx, by, px, py));
        let neg = d1 < 0 || d2 < 0 || d3 < 0;
        let pos = d1 > 0 || d2 > 0 || d3 > 0;
        !(neg && pos)
    }

    /// A key while a menu is open: Up and Down move, Right or Enter opens
    /// a flyout or starts what's chosen, Left goes back out of a flyout,
    /// Escape closes. `false` for keys it leaves to the shortcuts.
    fn menu_key(&mut self, keycode: u8) -> Res<bool> {
        const UP: u8 = 111;
        const DOWN: u8 = 116;
        const LEFT: u8 = 113;
        const RIGHT: u8 = 114;
        const RETURN: u8 = 36;
        const KP_ENTER: u8 = 104;
        const ESCAPE: u8 = 9;
        const SPACE: u8 = 65;
        if !matches!(keycode, UP | DOWN | LEFT | RIGHT | RETURN | KP_ENTER | ESCAPE | SPACE) {
            return Ok(false);
        }
        // The level being worked: the deepest open menu with a selection.
        let level = if self.nested_submenu.as_ref().is_some_and(|m| m.hover.is_some()) {
            2
        } else if self.submenu.as_ref().is_some_and(|m| m.hover.is_some()) {
            1
        } else {
            0
        };
        match keycode {
            UP | DOWN => {
                let Some(m) = self.menu_level(level) else { return Ok(true) };
                m.hover = bar::menu_step(&m.items(), m.hover, keycode == DOWN);
                match level {
                    2 => self.paint_nested_submenu()?,
                    1 => {
                        self.close_nested_submenu()?;
                        self.paint_submenu()?;
                    }
                    _ => {
                        self.close_submenu()?;
                        self.paint_menu()?;
                    }
                }
            }
            ESCAPE | LEFT => match level {
                2 => {
                    self.close_nested_submenu()?;
                    self.paint_submenu()?;
                }
                1 => {
                    self.close_submenu()?;
                    self.paint_menu()?;
                }
                _ if keycode == ESCAPE => self.close_menu()?,
                _ => {}
            },
            RIGHT | RETURN | KP_ENTER | SPACE => {
                let Some(m) = self.menu_level(level) else { return Ok(true) };
                let Some(idx) = m.hover else {
                    // Nothing chosen yet: start at the top.
                    m.hover = bar::menu_step(&m.items(), None, true);
                    return self.repaint_level(level).map(|()| true);
                };
                let is_flyout = matches!(m.choices[idx], Choice::Submenu(_));
                if keycode == RIGHT && !is_flyout {
                    return Ok(true);
                }
                let Some((cx, cy)) = bar::menu_item_center(&m.items(), idx, m.with_band, &m.layout) else { return Ok(true) };
                let (ax, ay) = (m.x + cx, m.y + cy);
                if is_flyout {
                    // Open it, and go into it.
                    if let Choice::Submenu(kind) = m.choices[idx].clone() {
                        if level == 0 {
                            self.open_submenu(kind, idx)?;
                        } else {
                            self.open_nested_submenu(kind, idx)?;
                        }
                    }
                    if let Some(child) = self.menu_level(level + 1) {
                        child.hover = bar::menu_step(&child.items(), None, true);
                    }
                    self.repaint_level(level + 1)?;
                } else {
                    // What a click on it does.
                    self.menu_click(ax, ay, 1)?;
                }
            }
            _ => {}
        }
        Ok(true)
    }

    /// The open menu at `level`: 0 the menu, 1 its flyout, 2 the flyout's.
    fn menu_level(&mut self, level: usize) -> Option<&mut Menu> {
        match level {
            2 => self.nested_submenu.as_mut(),
            1 => self.submenu.as_mut(),
            _ => self.menu.as_mut(),
        }
    }

    fn repaint_level(&mut self, level: usize) -> Res<()> {
        match level {
            2 => self.paint_nested_submenu(),
            1 => self.paint_submenu(),
            _ => self.paint_menu(),
        }
    }

    fn close_menu(&mut self) -> Res<()> {
        self.search = None;
        self.close_submenu()?;
        if let Some(menu) = self.menu.take() {
            let _ = self.conn.ungrab_pointer(CURRENT_TIME);
            let _ = self.conn.ungrab_keyboard(CURRENT_TIME);
            let _ = self.conn.destroy_window(menu.window);
            self.bar_stale = true;
        }
        Ok(())
    }

    /// A click while a menu is open.
    fn menu_click(&mut self, rx: i32, ry: i32, detail: u8) -> Res<()> {
        mark_launch();
        let Some(menu) = &self.menu else { return Ok(()) };

        // 1. Check click in nested submenu if open
        if let Some(nested) = &self.nested_submenu {
            if (nested.x..nested.x + nested.width).contains(&rx) && (nested.y..nested.y + nested.layout.height).contains(&ry) {
                let chosen = bar::menu_hit_with_layout(&nested.items(), rx - nested.x, ry - nested.y, false, &nested.layout);
                if let Some(i) = chosen {
                    if detail == 3 {
                        let ch = nested.choices[i].clone();
                        return self.open_app_context_menu(rx, ry, ch);
                    }
                    let command = match &nested.choices[i] {
                        Choice::Run(app) if app.terminal => Some(in_terminal(&app.exec)),
                        Choice::Run(app) => Some(app.exec.clone()),
                        Choice::Action { command, .. } => Some(command.clone()),
                        _ => None,
                    };
                    self.close_menu()?;
                    if let Some(command) = command {
                        launch(&command);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        self.paint_desktop()?;
                    }
                    return Ok(());
                }
            }
        }

        // 2. Check click in submenu if open
        if let Some(sub) = &self.submenu {
            if (sub.x..sub.x + sub.width).contains(&rx) && (sub.y..sub.y + sub.layout.height).contains(&ry) {
                let chosen = bar::menu_hit_with_layout(&sub.items(), rx - sub.x, ry - sub.y, false, &sub.layout);
                if let Some(i) = chosen {
                    if detail == 3 {
                        let ch = sub.choices[i].clone();
                        return self.open_app_context_menu(rx, ry, ch);
                    }
                    if let Choice::Submenu(kind) = &sub.choices[i] {
                        let k = kind.clone();
                        self.open_nested_submenu(k, i)?;
                        return Ok(());
                    }
                    match &sub.choices[i] {
                        Choice::ToggleAutoArrange(_) => {
                            self.desktop.auto_arrange = !self.desktop.auto_arrange;
                            if self.desktop.auto_arrange {
                                self.desktop.realign_grid(self.screen_h);
                            }
                            self.desktop.save_positions();
                            self.close_menu()?;
                            self.paint_full_desktop()?;
                            return Ok(());
                        }
                        Choice::ToggleAlignToGrid(_) => {
                            self.desktop.align_to_grid = !self.desktop.align_to_grid;
                            if self.desktop.align_to_grid {
                                self.desktop.realign_grid(self.screen_h);
                            }
                            self.desktop.save_positions();
                            self.close_menu()?;
                            self.paint_full_desktop()?;
                            return Ok(());
                        }
                        Choice::ArrangeIconsByName => {
                            self.desktop.arrange_by_name(self.screen_w, self.screen_h);
                            self.close_menu()?;
                            self.paint_full_desktop()?;
                            return Ok(());
                        }
                        Choice::ArrangeIconsByType => {
                            self.desktop.arrange_by_type(self.screen_w, self.screen_h);
                            self.close_menu()?;
                            self.paint_full_desktop()?;
                            return Ok(());
                        }
                        Choice::AlignToGrid => {
                            self.desktop.align_to_grid(self.screen_w, self.screen_h);
                            self.close_menu()?;
                            self.paint_full_desktop()?;
                            return Ok(());
                        }
                        Choice::RefreshDesktop => {
                            self.close_menu()?;
                            self.paint_desktop()?;
                            return Ok(());
                        }
                        Choice::NewOnDesktop(folder) => {
                            // Where the menu was opened: where it goes.
                            let (folder, at) = (*folder, (menu.x + 36, menu.y + 20));
                            self.close_menu()?;
                            if let Some(name) = desktop::make_new(folder) {
                                self.desktop.place_at(std::slice::from_ref(&name), at.0, at.1);
                                self.desktop.refresh_pending(self.screen_w, self.screen_h);
                                if let Some(idx) = self.desktop.items.iter().position(|it| it.id == name) {
                                    self.desktop.start_rename(idx);
                                }
                                self.paint_full_desktop()?;
                            }
                            return Ok(());
                        }
                        _ => {}
                    }
                    let command = match &sub.choices[i] {
                        Choice::Run(app) if app.terminal => Some(in_terminal(&app.exec)),
                        Choice::Run(app) => Some(app.exec.clone()),
                        Choice::Action { command, .. } => Some(command.clone()),
                        _ => None,
                    };
                    self.close_menu()?;
                    if let Some(command) = command {
                        launch(&command);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        self.paint_desktop()?;
                    }
                    return Ok(());
                }
            }
        }

        // 3. Check click in main menu
        let menu_h = menu.layout.height;
        if (menu.x..menu.x + menu.width).contains(&rx) && (menu.y..menu.y + menu_h).contains(&ry) {
            let chosen = bar::menu_hit_with_layout(&menu.items(), rx - menu.x, ry - menu.y, menu.with_band, &menu.layout);
            if chosen.is_some_and(|i| matches!(menu.choices[i], Choice::LogOff)) {
                later::finish();
                std::process::exit(0);
            }
            if let Some(i) = chosen {
                if detail == 3 {
                    match &menu.choices[i] {
                        Choice::Run(_) | Choice::Action { .. } => {
                            let ch = menu.choices[i].clone();
                            return self.open_app_context_menu(rx, ry, ch);
                        }
                        // A file or folder the search found: open it, or its folder.
                        Choice::Found { command, path: Some(path), .. } => {
                            let place = ferro_associations::shell_quote(&path.to_string_lossy());
                            let choices = vec![
                                Choice::Action { label: "Open", command: command.clone(), icon: None },
                                Choice::Action { label: "Open file location", command: format!("ferro-files {place}"), icon: Some(icons::FOLDER) },
                            ];
                            return self.spawn_menu(rx, Some(ry), choices, false, bar::CONTEXT_MENU_W, None);
                        }
                        _ => {}
                    }
                }
                if let Choice::ClosePopup { window, x, y } = menu.choices[i] {
                    self.close_menu()?;
                    return self.close_popup(window, x, y);
                }
                if let Choice::RefreshDesktop = menu.choices[i] {
                    self.close_menu()?;
                    self.paint_desktop()?;
                    return Ok(());
                }
                if let Choice::ToggleAutoArrange(_) = menu.choices[i] {
                    self.desktop.auto_arrange = !self.desktop.auto_arrange;
                    if self.desktop.auto_arrange {
                        self.desktop.realign_grid(self.screen_h);
                    }
                    self.desktop.save_positions();
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
                if let Choice::ToggleAlignToGrid(_) = menu.choices[i] {
                    self.desktop.align_to_grid = !self.desktop.align_to_grid;
                    if self.desktop.align_to_grid {
                        self.desktop.realign_grid(self.screen_h);
                    }
                    self.desktop.save_positions();
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
                if matches!(menu.choices[i], Choice::HideFromStart(_) | Choice::ShowHidden(_)) {
                    match &menu.choices[i] {
                        Choice::HideFromStart(file) => apps::hide(file),
                        _ => apps::show_all_hidden(),
                    }
                    // Built again, without (or with) them, next time it opens.
                    self.app_cache = None;
                    self.close_menu()?;
                    self.paint_desktop()?;
                    return Ok(());
                }
                if let Choice::CreateDesktopShortcut { name, exec } = &menu.choices[i] {
                    let desk_dir = std::env::var("HOME")
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(|_| std::path::PathBuf::from("/home/ferro"))
                        .join("Desktop");
                    let _ = std::fs::create_dir_all(&desk_dir);
                    let path = desk_dir.join(format!("{name}.desktop"));
                    let content = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon=system-run\n");
                    // Marked as a program, or the desktop shows it as a plain
                    // file (as it does any .desktop that came from elsewhere).
                    if std::fs::write(&path, content).is_ok() {
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::PermissionsExt;
                            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
                        }
                    }
                    self.close_menu()?;
                    self.paint_desktop()?;
                    return Ok(());
                }
                if let Choice::PinTaskbar { name, exec } = &menu.choices[i] {
                    let icon = bar::pinned_icon(exec);
                    self.pinned_apps.push(bar::PinnedApp { name: name.clone(), exec: exec.clone(), icon });
                    bar::save_pinned(&self.pinned_apps);
                    self.bar_stale = true;
                    self.close_menu()?;
                    return Ok(());
                }
                if let Choice::UnpinTaskbar(idx) = menu.choices[i] {
                    if idx < self.pinned_apps.len() {
                        self.pinned_apps.remove(idx);
                        bar::save_pinned(&self.pinned_apps);
                        self.bar_stale = true;
                    }
                    self.close_menu()?;
                    return Ok(());
                }
                if let Choice::WindowRestore(f) = menu.choices[i] {
                    self.close_menu()?;
                    self.restore(f)?;
                    return Ok(());
                }
                if let Choice::WindowMinimize(f) = menu.choices[i] {
                    self.close_menu()?;
                    self.minimize(f)?;
                    return Ok(());
                }
                if let Choice::WindowMaximize(f) = menu.choices[i] {
                    self.close_menu()?;
                    self.toggle_maximize(f)?;
                    return Ok(());
                }
                if let Choice::WindowClose(f) = menu.choices[i] {
                    self.close_menu()?;
                    self.close(f)?;
                    return Ok(());
                }
                if let Choice::ToggleShowDesktop = menu.choices[i] {
                    self.close_menu()?;
                    self.toggle_show_desktop()?;
                    return Ok(());
                }
                if let Choice::MoveToDesktop { frame, desk, .. } = menu.choices[i] {
                    self.close_menu()?;
                    self.move_to_desktop(frame, desk, false)?;
                    return Ok(());
                }
                if let Choice::NewDesktop = menu.choices[i] {
                    self.close_menu()?;
                    self.add_desktop()?;
                    return Ok(());
                }
                if let Choice::CloseDesktop(d) = menu.choices[i] {
                    self.close_menu()?;
                    self.remove_desktop(d)?;
                    return Ok(());
                }
                if let Choice::Submenu(kind) = &menu.choices[i] {
                    let k = kind.clone();
                    self.open_submenu(k, i)?;
                    return Ok(());
                }
                if let Choice::CutDesktopSelection = menu.choices[i] {
                    self.desktop.cut_selected();
                    self.close_menu()?;
                    return Ok(());
                }
                if let Choice::CopyDesktopSelection = menu.choices[i] {
                    self.desktop.copy_selected();
                    self.close_menu()?;
                    return Ok(());
                }
                if let Choice::PasteToDesktop = menu.choices[i] {
                    desktop::paste_clipboard_to_desktop();
                    self.desktop.refresh(self.screen_w, self.screen_h);
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
                if let Choice::DeleteDesktopItem(idx) = menu.choices[i] {
                    if self.desktop.selected_items.contains(&idx) {
                        self.desktop.delete_selected();
                    } else {
                        self.desktop.delete_item(idx);
                    }
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    self.keep_bin_current()?;
                    return Ok(());
                }
                if let Choice::RestartDesktop = menu.choices[i] {
                    self.close_menu()?;
                    restart_wm();
                }
                if let Choice::EditName(op) = menu.choices[i] {
                    if let Some(ren) = &mut self.desktop.renaming {
                        match op {
                            EditOp::Undo => ren.edit.undo(),
                            EditOp::Cut => ren.edit.cut(),
                            EditOp::Copy => ren.edit.copy(),
                            EditOp::Paste => ren.edit.paste(),
                            EditOp::Delete => ren.edit.delete(),
                            EditOp::SelectAll => ren.edit.select_all(),
                        }
                    }
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
                if let Choice::RenameDesktopItem(idx) = menu.choices[i] {
                    self.desktop.start_rename(idx);
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
                if let Choice::DesktopProperties(idx) = menu.choices[i] {
                    // Several selected, this one among them: one sheet for them all.
                    let many = self.desktop.selected_paths();
                    let this = self.desktop.items.get(idx).and_then(|it| match &it.kind {
                        desktop::ItemKind::Folder(p) | desktop::ItemKind::File(p) => Some(p.clone()),
                        _ => None,
                    });
                    if many.len() > 1 && this.is_some_and(|p| many.contains(&p)) {
                        let quoted: Vec<String> = many.iter().map(|p| ferro_associations::shell_quote(&p.to_string_lossy())).collect();
                        launch(&format!("ferro-properties -- {}", quoted.join(" ")));
                        self.close_menu()?;
                        return Ok(());
                    }
                    if let Some(item) = self.desktop.items.get(idx) {
                        let home = std::env::var("HOME").map(std::path::PathBuf::from).unwrap_or_else(|_| std::path::PathBuf::from("/home/ferro"));
                        let path = match &item.kind {
                            desktop::ItemKind::Folder(p) | desktop::ItemKind::File(p) => Some(p.clone()),
                            desktop::ItemKind::RecycleBin => Some(home.join(".local/share/Trash")),
                            desktop::ItemKind::Files => Some(home.clone()),
                            desktop::ItemKind::Shortcut { .. } => Some(home.join("Desktop").join(&item.id)),
                        };
                        if let Some(p) = path {
                            launch(&format!("ferro-properties {}", ferro_associations::shell_quote(&p.to_string_lossy())));
                        }
                    }
                    self.close_menu()?;
                    return Ok(());
                }
                if let Choice::ArrangeIconsByName = menu.choices[i] {
                    self.desktop.arrange_by_name(self.screen_w, self.screen_h);
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
                if let Choice::ArrangeIconsByType = menu.choices[i] {
                    self.desktop.arrange_by_type(self.screen_w, self.screen_h);
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
                if let Choice::AlignToGrid = menu.choices[i] {
                    self.desktop.align_to_grid(self.screen_w, self.screen_h);
                    self.close_menu()?;
                    self.paint_full_desktop()?;
                    return Ok(());
                }
            }
            if chosen.is_some_and(|i| matches!(menu.choices[i], Choice::SearchLine(_))) {
                return Ok(());
            }
            let command = chosen.and_then(|i| match &menu.choices[i] {
                Choice::Run(app) if app.terminal => Some(in_terminal(&app.exec)),
                Choice::Run(app) => Some(app.exec.clone()),
                Choice::Action { command, .. } | Choice::Found { command, .. } => Some(command.clone()),
                Choice::ShutDown => {
                    Some("systemctl poweroff || sudo -n systemctl poweroff || sudo -n shutdown -h now || sudo -n poweroff".to_owned())
                }
                Choice::Restart => Some("systemctl reboot || sudo -n systemctl reboot || sudo -n shutdown -r now || sudo -n reboot".to_owned()),
                _ => None,
            });
            self.close_menu()?;
            if let Some(command) = command {
                launch(&command);
            }
            self.paint_desktop()?;
            return Ok(());
        }

        // 4. Clicked outside all menus
        self.close_menu()?;
        Ok(())
    }

    fn open_app_context_menu(&mut self, x: i32, y: i32, choice: Choice) -> Res<()> {
        let (name, exec, file) = match &choice {
            Choice::Run(app) => (app.name.clone(), app.exec.clone(), Some(app.file.clone())),
            Choice::Action { label, command, .. } => (label.to_string(), command.clone(), None),
            _ => return Ok(()),
        };

        let mut choices = vec![
            Choice::Action { label: "Open", command: exec.clone(), icon: Some(icons::FERRO) },
            Choice::PinTaskbar { name: name.clone(), exec: exec.clone() },
            Choice::CreateDesktopShortcut { name: name.clone(), exec: exec.clone() },
        ];

        if let Some(file) = file.as_ref().filter(|f| !f.is_empty()) {
            choices.push(Choice::HideFromStart(file.clone()));
        }
        // What's hidden comes back from here: any program's menu says how many.
        let hidden = apps::hidden().len();
        if hidden > 0 {
            choices.push(Choice::ShowHidden(format!("Show Hidden ({hidden})")));
        }
        if let Some(file) = file.filter(|f| !f.is_empty()) {
            choices.push(Choice::Separator);
            // By the program's own .desktop file, so what's removed is what
            // was clicked, not whatever package has a similar name.
            let q_file = ferro_associations::shell_quote(&file);
            let uninst_cmd = format!("ferro-programs --run Uninstall -- /usr/local/bin/ferro-uninstall {q_file}");
            choices.push(Choice::Action { label: "Uninstall...", command: uninst_cmd, icon: Some(icons::RECYCLE) });
            choices.push(Choice::Action { label: "Properties", command: format!("ferro-program-props {q_file}"), icon: Some(icons::FILE) });
        }

        self.spawn_menu(x, Some(y), choices, false, bar::CONTEXT_MENU_W, None)
    }

    #[allow(dead_code)]
    fn toggle_switch(&mut self, i: usize) -> Res<()> {
        match i {
            0 => {
                let on = !self.store.switches.network;
                // Back on asks for the password; refused, it stays off.
                let asking = on.then_some("Switching the network on");
                if !ferro_ui::admin::run("/usr/local/sbin/ferro-switch-hardware", &["net", if on { "on" } else { "off" }], asking) {
                    return Ok(());
                }
                self.store.switches.network = on;
            }
            1 => {
                let on = !self.store.switches.microphone;
                // Back on asks for the password; refused, it stays off.
                let asking = on.then_some("Switching the microphone on");
                if !ferro_ui::admin::run("/usr/local/sbin/ferro-switch-hardware", &["mic", if on { "on" } else { "off" }], asking) {
                    return Ok(());
                }
                self.store.switches.microphone = on;
            }
            2 => {
                let on = !self.store.switches.camera;
                // Back on asks for the password; refused, it stays off.
                let asking = on.then_some("Switching the camera on");
                if !ferro_ui::admin::run("/usr/local/sbin/ferro-switch-hardware", &["cam", if on { "on" } else { "off" }], asking) {
                    return Ok(());
                }
                self.store.switches.camera = on;
            }
            _ => return Ok(()),
        }
        let _ = self.store.save();
        send_switches(self.store.switches);
        self.paint_bar()?;
        Ok(())
    }

    fn bar_click(&mut self, x: i32, y: i32, detail: u8) -> Res<()> {
        mark_launch();
        let shown = self.shown_tasks();
        match bar::hit(self.bar_w(), shown.len(), self.pinned_apps.len(), self.tray.apps(), self.desks(false), x, y) {
            BarPart::Start => self.open_menu()?,
            BarPart::Desk(i) => match detail {
                // The wheel goes from desktop to desktop.
                4 => self.step_desktop(false, false)?,
                5 => self.step_desktop(true, false)?,
                3 => {
                    let mut choices = Vec::new();
                    if self.desktops < workspaces::MOST {
                        choices.push(Choice::NewDesktop);
                    }
                    choices.push(Choice::CloseDesktop(i as u32));
                    let menu_x = x.clamp(0, (self.screen_w - 180).max(0));
                    self.spawn_menu(menu_x, None, choices, false, 180, None)?;
                }
                _ => self.switch_desktop(i as u32)?,
            },
            BarPart::Pinned(i) => {
                if detail == 3 {
                    if let Some(app) = self.pinned_apps.get(i) {
                        let choices = vec![
                            Choice::Action { label: "Open", command: app.exec.clone(), icon: Some(app.icon) },
                            Choice::Separator,
                            Choice::UnpinTaskbar(i),
                        ];
                        let menu_x = bar::pinned_rect(i).x.clamp(0, (self.screen_w - 180).max(0));
                        self.spawn_menu(menu_x, None, choices, false, 180, None)?;
                    }
                } else if let Some(exec) = self.pinned_apps.get(i).map(|a| a.exec.clone()) {
                    // Like a running program's button: its window comes up, or
                    // goes down if it's already in front; opened only if it isn't.
                    match self.pinned_window(&exec) {
                        Some(f) if self.windows.get(&f).is_some_and(|m| m.minimized) => self.restore(f)?,
                        Some(f) if self.active == Some(f) => self.minimize(f)?,
                        Some(f) => self.activate(f)?,
                        None => launch(&exec),
                    }
                }
            }
            // Over the tray, as Windows has them: the network panel and the
            // volume slider (the full windows are a click further).
            BarPart::TrayIcon(0) => {
                let r = bar::tray_icon_rect(self.bar_w(), 0);
                launch(&format!("ferro-flyout network {}", r.x + r.w / 2));
            }
            BarPart::TrayIcon(1) if detail == 1 => {
                let r = bar::tray_icon_rect(self.bar_w(), 1);
                launch(&format!("ferro-flyout volume {}", r.x + r.w / 2));
            }
            BarPart::TrayIcon(1) => match detail {
                3 => launch("amixer -q sset Master toggle || pactl set-sink-mute @DEFAULT_SINK@ toggle"),
                4 => launch("amixer -q sset Master 5%+ || pactl set-sink-volume @DEFAULT_SINK@ +5%"),
                5 => launch("amixer -q sset Master 5%- || pactl set-sink-volume @DEFAULT_SINK@ -5%"),
                _ => launch("ferro-volume"),
            },
            BarPart::TrayIcon(_) => {}
            BarPart::TrayMore => {
                // The tip said what the click was going to do: it's done.
                self.show_tip(None)?;
                self.tray_more()?;
            }
            BarPart::TrayClock => {
                if detail == 3 {
                    let choices = vec![
                        Choice::Action { label: "Date and Time...", command: "ferro-datetime".into(), icon: Some(icons::CLOCK) },
                        Choice::Action { label: "Task Manager", command: "ferro-taskmgr".into(), icon: Some(icons::TASKMGR) },
                    ];
                    let menu_x = x.clamp(0, (self.screen_w - 180).max(0));
                    self.spawn_menu(menu_x, None, choices, false, 180, None)?;
                } else {
                    launch("ferro-datetime");
                }
            }
            BarPart::TrayRam | BarPart::Tray => {
                if detail == 3 {
                    let choices = vec![
                        Choice::Action { label: "Task Manager", command: "ferro-taskmgr".into(), icon: Some(icons::TASKMGR) },
                        Choice::Action { label: "Date and Time...", command: "ferro-datetime".into(), icon: Some(icons::CLOCK) },
                    ];
                    let menu_x = x.clamp(0, (self.screen_w - 180).max(0));
                    self.spawn_menu(menu_x, None, choices, false, 180, None)?;
                } else {
                    launch("ferro-taskmgr");
                }
            }
            BarPart::Task(i) => {
                let f = shown[i];
                if detail == 3 {
                    let Some(m) = self.windows.get(&f) else { return Ok(()) };
                    let class = m.class.clone();
                    let title = m.title.clone();
                    let minimized = m.minimized;
                    let class_lower = class.to_lowercase();
                    let (client, pid) = (m.client, m.pid);
                    // A file manager window pins the folder it shows, not a program.
                    let (app_name, app_exec) = if let Some(dir) = self.window_folder(client) {
                        let name = dir.file_name().map_or_else(|| dir.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned());
                        (name, format!("ferro-files {}", ferro_associations::shell_quote(&dir.to_string_lossy())))
                    } else if let Some(app) = self.get_apps().iter().find(|a| {
                        !class_lower.is_empty()
                            && (a.name.to_lowercase() == class_lower
                                || a.exec.to_lowercase().starts_with(&class_lower)
                                || a.exec.to_lowercase().contains(&class_lower))
                    }) {
                        (app.name.clone(), app.exec.clone())
                    } else {
                        let clean_name = if class.is_empty() { title } else { class.clone() };
                        // No class to go by: the program the window's process runs, if
                        // that can be told; never some other program in its place.
                        let bin = if class.is_empty() {
                            pid.and_then(|p| std::fs::read_link(format!("/proc/{p}/exe")).ok())
                                .map(|exe| ferro_associations::shell_quote(&exe.to_string_lossy()))
                                .unwrap_or_default()
                        } else {
                            class.to_lowercase()
                        };
                        (clean_name, bin)
                    };

                    let pinned_idx = self.pinned_apps.iter().position(|p| p.exec == app_exec || (!app_name.is_empty() && p.name == app_name));

                    let mut choices = vec![
                        if minimized { Choice::WindowRestore(f) } else { Choice::WindowMinimize(f) },
                        Choice::WindowMaximize(f),
                        Choice::Separator,
                    ];
                    if self.desktops > 1 {
                        let on = self.windows.get(&f).map_or(0, |m| m.desktop);
                        for d in (0..self.desktops).filter(|&d| d != on) {
                            choices.push(Choice::MoveToDesktop { frame: f, desk: d, label: format!("Move to Desktop {}", d + 1) });
                        }
                        choices.push(if on == workspaces::ALL {
                            Choice::MoveToDesktop { frame: f, desk: self.current_desktop, label: "Show on this desktop only".into() }
                        } else {
                            Choice::MoveToDesktop { frame: f, desk: workspaces::ALL, label: "Show on all desktops".into() }
                        });
                        choices.push(Choice::Separator);
                    }

                    if let Some(pidx) = pinned_idx {
                        choices.push(Choice::UnpinTaskbar(pidx));
                    } else if !app_exec.is_empty() {
                        choices.push(Choice::PinTaskbar { name: app_name, exec: app_exec });
                    }

                    choices.push(Choice::Separator);
                    choices.push(Choice::WindowClose(f));

                    let menu_x = x.clamp(0, (self.screen_w - 180).max(0));
                    self.spawn_menu(menu_x, None, choices, false, 180, None)?;
                } else if detail == 1 {
                    let Some(m) = self.windows.get(&f) else { return Ok(()) };
                    // (Or a dialog of it has the keyboard, for it.)
                    let minimized = m.minimized;
                    let was_active = self.active.is_some_and(|a| a == f || self.dialogs_of(f).contains(&a));
                    if minimized {
                        self.restore(f)?;
                    } else if !was_active {
                        self.activate(f)?;
                    }
                    self.drag = Some(Drag::TaskBar { task: i, start_x: x, moved: false, was_active });
                    let mask = EventMask::BUTTON_RELEASE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION;
                    let _ = self.conn.grab_pointer(false, self.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, CURRENT_TIME);
                }
            }
            BarPart::Nothing => {
                if detail == 3 {
                    let mut choices = vec![
                        Choice::Action { label: "Task Manager", command: "ferro-taskmgr".into(), icon: Some(icons::TASKMGR) },
                        Choice::ToggleShowDesktop,
                    ];
                    if self.desktops < workspaces::MOST {
                        choices.push(Choice::NewDesktop);
                    }
                    choices.extend([
                        Choice::Separator,
                        Choice::Action { label: "Volume Control...", command: "ferro-volume".into(), icon: Some(icons::SPEAKER) },
                        Choice::Action { label: "Display Settings...", command: "ferro-appearance".into(), icon: Some(icons::COMPUTER) },
                        Choice::Action { label: "Network Connections...", command: "ferro-network".into(), icon: Some(icons::NETWORK) },
                        Choice::Action { label: "Date and Time...", command: "ferro-datetime".into(), icon: Some(icons::CLOCK) },
                    ]);
                    let menu_x = x.clamp(0, (self.screen_w - 180).max(0));
                    self.spawn_menu(menu_x, None, choices, false, 180, None)?;
                }
            }
        }
        Ok(())
    }

    /// Tells programs what this window manager understands.
    fn announce(&self) -> Res<()> {
        let a = &self.atoms;
        let supported = [
            a.net_wm_name,
            a.net_wm_state,
            a.net_wm_state_fullscreen,
            a.net_wm_state_sticky,
            a.net_wm_state_demands_attention,
            a.net_active_window,
            a.net_client_list,
            a.net_wm_window_type,
            a.net_wm_window_type_dock,
            a.net_wm_window_type_desktop,
            a.net_wm_window_type_dialog,
            a.net_wm_window_type_menu,
            a.net_wm_window_type_popup_menu,
            a.net_wm_window_type_dropdown_menu,
            a.net_wm_window_type_tooltip,
            a.net_wm_window_type_notification,
            a.net_wm_window_type_combo,
            a.net_wm_window_type_dnd,
            a.net_wm_window_type_utility,
            a.net_wm_window_type_splash,
            a.net_number_of_desktops,
            a.net_current_desktop,
            a.net_desktop_names,
            a.net_desktop_geometry,
            a.net_desktop_viewport,
            a.net_wm_desktop,
        ];
        self.conn.change_property32(PropMode::REPLACE, self.root, a.net_supported, AtomEnum::ATOM, &supported)?;
        self.publish_desktops()
    }

    /// Tells pagers and programs how many desktops there are, their names,
    /// and which is shown. All the same size as the screen, none scrolled.
    fn publish_desktops(&self) -> Res<()> {
        let (a, root, n) = (&self.atoms, self.root, self.desktops);
        self.conn.change_property32(PropMode::REPLACE, root, a.net_number_of_desktops, AtomEnum::CARDINAL, &[n])?;
        self.conn.change_property32(
            PropMode::REPLACE,
            root,
            a.net_desktop_geometry,
            AtomEnum::CARDINAL,
            &[self.screen_w as u32, self.screen_h as u32],
        )?;
        self.conn.change_property32(PropMode::REPLACE, root, a.net_desktop_viewport, AtomEnum::CARDINAL, &vec![0; 2 * n as usize])?;
        self.conn.change_property8(PropMode::REPLACE, root, a.net_desktop_names, a.utf8_string, &workspaces::names(n))?;
        self.conn.change_property32(PropMode::REPLACE, root, a.net_current_desktop, AtomEnum::CARDINAL, &[self.current_desktop])?;
        Ok(())
    }

    /// A number a window keeps in a property (its process, its desktop).
    fn cardinal(&self, win: Window, prop: Atom) -> Option<u32> {
        self.conn.get_property(false, win, prop, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?.value32()?.next()
    }

    /// The window's state as programs read it: full screen, on every desktop.
    fn publish_state(&self, frame_win: Window) -> Res<()> {
        let Some(m) = self.windows.get(&frame_win) else { return Ok(()) };
        let mut state = Vec::new();
        if m.fullscreen {
            state.push(self.atoms.net_wm_state_fullscreen);
        }
        if m.desktop == workspaces::ALL {
            state.push(self.atoms.net_wm_state_sticky);
        }
        // The program's own word that this one is to be answered first.
        if self.is_modal(m.client) {
            state.push(self.atoms.net_wm_state_modal);
        }
        self.conn.change_property32(PropMode::REPLACE, m.client, self.atoms.net_wm_state, AtomEnum::ATOM, &state)?;
        Ok(())
    }

    /// Whether a window on `desk` is on the desktop shown.
    fn here(&self, desk: u32) -> bool {
        desk == workspaces::ALL || desk == self.current_desktop
    }

    /// The taskbar's buttons: those of the windows on the desktop shown.
    fn shown_tasks(&self) -> Vec<Window> {
        self.tasks.iter().copied().filter(|f| self.windows.get(f).is_some_and(|m| self.here(m.desktop))).collect()
    }

    /// The desktops for the taskbar; the ones with a window asking for
    /// attention lit while `flash` is.
    fn desks(&self, flash: bool) -> Desks {
        let urgent = if flash { self.windows.values().filter(|m| m.urgent && m.desktop < 32).fold(0, |bits, m| bits | 1 << m.desktop) } else { 0 };
        Desks { count: self.desktops as usize, current: self.current_desktop as usize, urgent }
    }

    /// Shows desktop `desk`.
    fn switch_desktop(&mut self, desk: u32) -> Res<()> {
        self.renumber(self.desktops, desk, |d| d)
    }

    /// Ctrl+Windows+arrow: to the desktop next to this one (not round from
    /// the last to the first, as on Windows), the window in front too if
    /// `take` says.
    fn step_desktop(&mut self, next: bool, take: bool) -> Res<()> {
        let to = if next { self.current_desktop + 1 } else { self.current_desktop.wrapping_sub(1) };
        if to >= self.desktops {
            return Ok(());
        }
        match self.active.filter(|_| take) {
            Some(f) if self.windows.get(&f).is_some_and(|m| m.desktop != workspaces::ALL) => self.move_to_desktop(f, to, true),
            _ => self.switch_desktop(to),
        }
    }

    /// One desktop more, after the others, and shown (Ctrl+Windows+D).
    fn add_desktop(&mut self) -> Res<()> {
        if self.desktops >= workspaces::MOST {
            return Ok(());
        }
        let n = self.desktops;
        self.renumber(n + 1, n, |d| d)
    }

    /// Closes desktop `desk`; its windows go to the one on its left.
    fn remove_desktop(&mut self, desk: u32) -> Res<()> {
        if self.desktops <= 1 || desk >= self.desktops {
            return Ok(());
        }
        let current = workspaces::after_removal(self.current_desktop, desk);
        self.renumber(self.desktops - 1, current, |d| workspaces::after_removal(d, desk))
    }

    /// Makes it `count` desktops, desktop `current` the one shown, each
    /// window moved to desktop `to(its desktop)` (those on all of them stay
    /// so). What's no longer on the desktop shown goes from the screen and
    /// what now is comes on; the keyboard goes to the front window there.
    fn renumber(&mut self, count: u32, current: u32, to: impl Fn(u32) -> u32) -> Res<()> {
        let count = count.clamp(1, workspaces::MOST);
        let current = current.min(count - 1);
        let old = self.current_desktop;
        let (mut show, mut hide) = (Vec::new(), Vec::new());
        for (&f, m) in &mut self.windows {
            let was = m.desktop == workspaces::ALL || m.desktop == old;
            if m.desktop != workspaces::ALL {
                let d = to(m.desktop).min(count - 1);
                if d != m.desktop {
                    m.desktop = d;
                    self.conn.change_property32(PropMode::REPLACE, m.client, self.atoms.net_wm_desktop, AtomEnum::CARDINAL, &[d])?;
                }
            }
            let now = m.desktop == workspaces::ALL || m.desktop == current;
            if !m.minimized && now && !was {
                show.push(f);
            } else if !m.minimized && was && !now {
                hide.push(f);
            }
        }
        // The new desktop's windows first, then the old one's away: what's
        // under them never shows through in between.
        for &f in &show {
            self.conn.map_window(f)?;
        }
        for &f in &hide {
            self.conn.unmap_window(f)?;
        }
        self.current_desktop = current;
        if old != current {
            // Windows+D's undo was for the desktop it was pressed on.
            self.show_desktop_minimized = None;
        }
        if count != self.desktops {
            self.desktops = count;
            workspaces::save(count);
        }
        self.publish_desktops()?;
        if self.active.is_none_or(|a| hide.contains(&a)) {
            self.active = None;
            self.focus_top()?;
        }
        self.bar_stale = true;
        Ok(())
    }

    /// Puts a window on desktop `desk` (or on all, `workspaces::ALL`), and
    /// with `follow` shows that desktop with it in front.
    fn move_to_desktop(&mut self, frame_win: Window, desk: u32, follow: bool) -> Res<()> {
        let desk = if desk == workspaces::ALL { desk } else { desk.min(self.desktops - 1) };
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        let was = m.desktop == workspaces::ALL || m.desktop == self.current_desktop;
        m.desktop = desk;
        let (client, minimized) = (m.client, m.minimized);
        self.conn.change_property32(PropMode::REPLACE, client, self.atoms.net_wm_desktop, AtomEnum::CARDINAL, &[desk])?;
        self.publish_state(frame_win)?;
        self.bar_stale = true;
        // Its dialogs go where it goes.
        for d in self.dialogs_of(frame_win) {
            if self.windows.get(&d).is_some_and(|m| m.desktop != desk) {
                self.move_to_desktop(d, desk, false)?;
            }
        }
        if follow && desk != workspaces::ALL {
            self.switch_desktop(desk)?;
            return self.restore(frame_win);
        }
        let now = self.here(desk);
        if !minimized && now && !was {
            self.conn.map_window(frame_win)?;
        } else if !minimized && was && !now {
            self.conn.unmap_window(frame_win)?;
            if self.active == Some(frame_win) {
                self.active = None;
                self.focus_top()?;
            }
        }
        Ok(())
    }

    /// The keyboard to the front window shown, or to the desktop if none.
    fn focus_top(&mut self) -> Res<()> {
        match self.top_shown() {
            Some(next) => self.activate(next),
            None => {
                self.conn.set_input_focus(InputFocus::POINTER_ROOT, self.root, CURRENT_TIME)?;
                self.conn.delete_property(self.root, self.atoms.net_active_window)?;
                Ok(())
            }
        }
    }

    fn by_client(&self, client: Window) -> Option<Window> {
        self.windows.values().find(|m| m.client == client).map(|m| m.frame)
    }

    fn title_of(&self, client: Window) -> String {
        let read = |prop: Atom, kind: Atom| -> Option<String> {
            let r = self.conn.get_property(false, client, prop, kind, 0, 256).ok()?.reply().ok()?;
            (!r.value.is_empty()).then(|| String::from_utf8_lossy(&r.value).into_owned())
        };
        read(self.atoms.net_wm_name, self.atoms.utf8_string).or_else(|| read(AtomEnum::WM_NAME.into(), AtomEnum::ANY.into())).unwrap_or_default()
    }

    fn class_of(&self, client: Window) -> String {
        if let Ok(prop) = self.conn.get_property(false, client, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 128) {
            if let Ok(reply) = prop.reply() {
                if let Ok(s) = String::from_utf8(reply.value) {
                    if let Some(first) = s.split('\0').next() {
                        return first.to_string();
                    }
                }
            }
        }
        String::new()
    }

    /// The window a dialog says it belongs to.
    fn transient_for(&self, client: Window) -> Option<Window> {
        let r = self.conn.get_property(false, client, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::ANY, 0, 1).ok()?.reply().ok()?;
        let parent = r.value32().and_then(|mut v| v.next());
        parent.filter(|&p| p != NONE && p != client)
    }

    /// Whether its program takes nothing else until this one is answered.
    fn is_modal(&self, client: Window) -> bool {
        self.atom_list(client, self.atoms.net_wm_state).contains(&self.atoms.net_wm_state_modal)
    }

    /// Every dialog of a window, and theirs (Settings, and the folder picker
    /// it opened), each after the one it belongs to.
    fn dialogs_of(&self, frame_win: Window) -> Vec<Window> {
        let links: Vec<_> = self.order.iter().filter_map(|f| self.windows.get(f)).map(|m| (m.frame, m.client, m.parent)).collect();
        family(&links, frame_win)
    }

    /// Whether nothing of ours is over a window (but the taskbar, which has
    /// to be, unless the window has the whole screen).
    fn in_front(&self, frame_win: Window, fullscreen: bool) -> bool {
        let Some(tree) = self.conn.query_tree(self.root).ok().and_then(|c| c.reply().ok()) else { return false };
        let at = |w: Window| tree.children.iter().position(|&c| c == w);
        let (Some(me), Some(bar)) = (at(frame_win), at(self.bar)) else { return false };
        (fullscreen || bar > me) && !tree.children[me + 1..].iter().any(|w| self.windows.contains_key(w))
    }

    fn atom_list(&self, win: Window, prop: Atom) -> Vec<Atom> {
        self.conn
            .get_property(false, win, prop, AtomEnum::ATOM, 0, 32)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    /// Puts a frame around `client`.
    fn manage(&mut self, client: Window, already_mapped: bool) -> Res<()> {
        if self.by_client(client).is_some() || self.windows.contains_key(&client) {
            return Ok(());
        }
        if let Ok(cookie) = self.conn.get_window_attributes(client) {
            if let Ok(attrs) = cookie.reply() {
                if attrs.override_redirect {
                    self.conn.map_window(client)?;
                    return Ok(());
                }
            }
        }
        // Taskbars, desktops, and popup menus / dropdowns / tooltips / notifications: no frame.
        let kinds = self.atom_list(client, self.atoms.net_wm_window_type);
        if kinds.contains(&self.atoms.net_wm_window_type_dock)
            || kinds.contains(&self.atoms.net_wm_window_type_desktop)
            || kinds.contains(&self.atoms.net_wm_window_type_popup_menu)
            || kinds.contains(&self.atoms.net_wm_window_type_dropdown_menu)
            || kinds.contains(&self.atoms.net_wm_window_type_menu)
            || kinds.contains(&self.atoms.net_wm_window_type_tooltip)
            || kinds.contains(&self.atoms.net_wm_window_type_notification)
            || kinds.contains(&self.atoms.net_wm_window_type_combo)
            || kinds.contains(&self.atoms.net_wm_window_type_dnd)
        {
            self.conn.map_window(client)?;
            return Ok(());
        }

        let transient_for = self.transient_for(client);
        // Its desktop: a dialog its window's; a window there before us (the
        // desktop reloading) the one it says; one that asks to be on all of
        // them (the gate's Screen access question) on all; any other the one shown.
        let desktop = transient_for
            .and_then(|p| self.by_client(p))
            .and_then(|f| self.windows.get(&f))
            .map(|p| p.desktop)
            .or_else(|| self.cardinal(client, self.atoms.net_wm_desktop).filter(|&d| already_mapped || d == workspaces::ALL))
            .filter(|&d| d == workspaces::ALL || d < self.desktops)
            .unwrap_or(self.current_desktop);
        let is_dialog = transient_for.is_some()
            || kinds.contains(&self.atoms.net_wm_window_type_dialog)
            || kinds.contains(&self.atoms.net_wm_window_type_utility)
            || kinds.contains(&self.atoms.net_wm_window_type_splash);

        let class = self.class_of(client);
        let geo = self.conn.get_geometry(client)?.reply()?;
        let hints = x11rb::properties::WmSizeHints::get_normal_hints(&self.conn, client).ok().and_then(|c| c.reply().ok()).flatten();
        let fixed = hints.is_some_and(|h| h.min_size.is_some() && h.min_size == h.max_size);
        // (Never more than there's room for: a program may say anything.)
        let least = hints.and_then(|h| h.min_size).map_or((MIN_W, MIN_H), |(w, h)| {
            let (w, h) = frame::outer(w.clamp(1, 16384), h.clamp(1, 16384));
            (w.min(self.screen_w).max(MIN_W), h.min(self.work_h()).max(MIN_H))
        });

        let ((w, h), (x, y)) = if !is_dialog {
            let (saved_x, saved_y, saved_w, saved_h) = self.window_store.get(&class).unwrap_or((0, 0, 0, 0));
            self.window_store.touch(&class);
            // One size only: that one, whatever size it was left at before.
            let (w, h) = if saved_w >= 100 && saved_h >= 100 && !fixed {
                (saved_w.max(least.0), saved_h.max(least.1))
            } else {
                frame::outer(i32::from(geo.width), i32::from(geo.height))
            };
            let (x, y) = if saved_w >= 100 && saved_h >= 100 {
                (saved_x, saved_y)
            } else {
                let n = self.windows.len() as i32 % 8;
                let (mut x, mut y) = (i32::from(geo.x), i32::from(geo.y));
                if x <= 0 && y <= 0 {
                    (x, y) = (32 + n * 24, 32 + n * 24);
                }
                (x, y)
            };
            ((w, h), (x, y))
        } else {
            let (w, h) = frame::outer(i32::from(geo.width).max(100), i32::from(geo.height).max(80));
            let (mut x, mut y) = (i32::from(geo.x), i32::from(geo.y));
            if let Some(parent_client) = transient_for {
                if let Some(parent_frame) = self.by_client(parent_client) {
                    if let Some(parent) = self.windows.get(&parent_frame) {
                        x = parent.x + (parent.w - w) / 2;
                        y = parent.y + (parent.h - h) / 2;
                    }
                }
            } else if x <= 0 && y <= 0 {
                x = (self.screen_w - w) / 2;
                y = (self.work_h() - h) / 2;
            }
            ((w, h), (x, y))
        };
        // A second window of the same program (two folders) doesn't open
        // exactly over the first: each steps down and right, as Windows does.
        let (mut x, mut y) = (x, y);
        if !is_dialog {
            for _ in 0..8 {
                if !self.windows.values().any(|m| m.class == class && m.x == x && m.y == y) {
                    break;
                }
                (x, y) = (x + 24, y + 24);
            }
        }
        let (x, y, w, h) = fit_rect(x, y, w, h, self.screen_w, self.work_h());

        let frame_win = self.conn.generate_id()?;
        let events = EventMask::SUBSTRUCTURE_REDIRECT
            | EventMask::SUBSTRUCTURE_NOTIFY
            | EventMask::EXPOSURE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::BUTTON_MOTION
            | EventMask::POINTER_MOTION
            | EventMask::LEAVE_WINDOW;
        self.conn.create_window(
            self.depth,
            frame_win,
            self.root,
            x as i16,
            y as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new().override_redirect(1).background_pixel(color::FACE).event_mask(events),
        )?;
        // If we die, the program's window goes back to the screen, not with us.
        self.conn.change_save_set(SetMode::INSERT, client)?;
        let (cx, cy, cw, ch) = (frame::LEFT, frame::TOP, frame::inner(w, h).0, frame::inner(w, h).1);
        self.conn.configure_window(client, &ConfigureWindowAux::new().x(cx).y(cy).width(cw as u32).height(ch as u32).border_width(0))?;
        self.conn.reparent_window(client, frame_win, cx as i16, cy as i16)?;
        self.conn.change_window_attributes(
            client,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
        )?;
        // A click inside the program brings its window forward; the click
        // then goes on to the program. Left, middle and right, as on
        // Windows: a right-click menu then opens in the window in use (the
        // screen gate lets only that take the keyboard). The wheel passes
        // straight through.
        for button in [ButtonIndex::M1, ButtonIndex::M2, ButtonIndex::M3] {
            self.conn.grab_button(false, client, EventMask::BUTTON_PRESS, GrabMode::SYNC, GrabMode::ASYNC, NONE, NONE, button, ModMask::ANY)?;
        }
        self.conn.map_window(client)?;
        if self.here(desktop) {
            self.conn.map_window(frame_win)?;
        }
        self.conn.change_property32(PropMode::REPLACE, client, self.atoms.wm_state, self.atoms.wm_state, &[1, NONE])?;
        self.conn.change_property32(PropMode::REPLACE, client, self.atoms.net_wm_desktop, AtomEnum::CARDINAL, &[desktop])?;

        // Inform the client of its root position per ICCCM 4.1.5
        self.send_configure_notify(client, x + cx, y + cy, cw, ch)?;

        let title = self.title_of(client);
        let pid = self.cardinal(client, self.atoms.net_wm_pid);
        let managed = Managed {
            client,
            frame: frame_win,
            pid,
            class,
            x,
            y,
            w,
            h,
            title,
            restore: None,
            maximized: false,
            fullscreen: false,
            minimized: false,
            with_parent: false,
            is_dialog,
            parent: transient_for,
            fixed,
            least,
            // Reparenting a window that's already shown unmaps it once.
            ignore_unmaps: u32::from(already_mapped),
            urgent: false,
            cursor: 0,
            desktop,
        };
        self.windows.insert(frame_win, managed);
        self.order.push(frame_win);
        self.tasks.push(frame_win);
        self.publish_clients()?;
        if self.atom_list(client, self.atoms.net_wm_state).contains(&self.atoms.net_wm_state_fullscreen) {
            self.set_fullscreen(frame_win, true)?;
        }
        if !self.here(desktop) {
            // On another desktop: there when that one is shown.
            self.bar_stale = true;
            return Ok(());
        }
        self.activate(frame_win)
    }

    fn publish_clients(&self) -> Res<()> {
        let clients: Vec<Window> = self.order.iter().filter_map(|f| self.windows.get(f)).map(|m| m.client).collect();
        self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms.net_client_list, AtomEnum::WINDOW, &clients)?;
        Ok(())
    }

    /// Forgets a window whose program closed it (or went away).
    fn unmanage(&mut self, frame_win: Window, client_gone: bool) -> Res<()> {
        let Some(m) = self.windows.remove(&frame_win) else { return Ok(()) };
        self.order.retain(|f| *f != frame_win);
        self.tasks.retain(|f| *f != frame_win);
        self.bar_stale = true;
        if !client_gone {
            let _ = self.conn.reparent_window(m.client, self.root, m.x as i16, m.y as i16);
            let _ = self.conn.change_save_set(SetMode::DELETE, m.client);
            let _ = self.conn.delete_property(m.client, self.atoms.net_wm_desktop);
        }
        self.conn.destroy_window(frame_win)?;
        self.publish_clients()?;
        if self.active == Some(frame_win) {
            self.active = None;
            match self.top_shown() {
                Some(next) => self.activate(next)?,
                None => {
                    self.conn.set_input_focus(InputFocus::POINTER_ROOT, self.root, CURRENT_TIME)?;
                    self.conn.delete_property(self.root, self.atoms.net_active_window)?;
                }
            }
        }
        if m.class.contains("ferro-rename") || m.title == "Rename" {
            self.desktop.refresh(self.screen_w, self.screen_h);
            self.paint_full_desktop()?;
        }
        Ok(())
    }

    /// The window in front of the others on the screen (not minimized): the
    /// one to have the keyboard when the one that had it goes.
    fn top_shown(&self) -> Option<Window> {
        let shown = |f: &Window| self.windows.get(f).is_some_and(|m| !m.minimized && self.here(m.desktop));
        // The screen's own order, bottom to top; what's remembered if that fails.
        match self.conn.query_tree(self.root).ok().and_then(|c| c.reply().ok()) {
            Some(tree) => tree.children.iter().rev().copied().find(shown),
            None => self.order.iter().rev().copied().find(shown),
        }
    }

    /// Puts a window's dialogs (see `dialogs_of`) over it, in order. One put
    /// away with it, or that its program waits on, is shown again: left away,
    /// the program would take no clicks with nothing there to say why. The
    /// last of those it waits on, to have the keyboard.
    fn raise_dialogs(&mut self, dialogs: &[Window]) -> Res<Option<(Window, Window)>> {
        let mut waits_on = None;
        for &d in dialogs {
            let Some(m) = self.windows.get(&d) else { continue };
            if !self.here(m.desktop) {
                continue;
            }
            let (client, minimized, with_parent) = (m.client, m.minimized, m.with_parent);
            let modal = self.is_modal(client);
            if minimized {
                if !modal && !with_parent {
                    continue;
                }
                self.show_again(d)?;
            }
            self.order.retain(|f| *f != d);
            self.order.push(d);
            self.conn.configure_window(d, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
            if modal {
                waits_on = Some((d, client));
            }
        }
        Ok(waits_on)
    }

    /// Brings a window to the front and gives it the keyboard.
    fn activate(&mut self, frame_win: Window) -> Res<()> {
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        m.urgent = false;
        let (client, fullscreen) = (m.client, m.fullscreen);
        self.order.retain(|f| *f != frame_win);
        self.order.push(frame_win);
        let dialogs = self.dialogs_of(frame_win);
        // Already in front: left as it is. Raised again, it would cover the
        // menu or pop-up its program has open over it, which then holds the
        // mouse from behind where it can't be seen.
        if !dialogs.is_empty() || !self.in_front(frame_win, fullscreen) {
            self.conn.configure_window(frame_win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        }
        // Its dialogs stay in front of it, as on Windows, and one that has to
        // be answered first (modal) gets the keyboard: clicking the window
        // brings its question back instead of hiding it behind.
        let (mut frame_win, mut client) = (frame_win, client);
        if let Some(modal) = self.raise_dialogs(&dialogs)? {
            (frame_win, client) = modal;
        }
        // The taskbar stays on top of everything but a full-screen program.
        if !fullscreen && !self.in_front(frame_win, false) {
            self.conn.configure_window(self.bar, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        }
        self.bar_stale = true;
        self.conn.set_input_focus(InputFocus::POINTER_ROOT, client, CURRENT_TIME)?;
        self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms.net_active_window, AtomEnum::WINDOW, &[client])?;
        let before = self.active.replace(frame_win);
        if before != Some(frame_win) {
            if let Some(b) = before {
                self.paint(b, None)?;
            }
            self.paint(frame_win, None)?;
        }
        Ok(())
    }

    /// Draws a window's frame: the four strips around the program's area.
    fn paint(&self, frame_win: Window, pressed: Option<Part>) -> Res<()> {
        let Some(m) = self.windows.get(&frame_win) else { return Ok(()) };
        if m.fullscreen || m.minimized {
            return Ok(());
        }
        let (w, h) = (m.w, m.h);
        let mut s = Surface::new(w as usize, h as usize);
        frame::draw(
            &mut s,
            w,
            h,
            &Look {
                title: &m.title,
                active: self.active == Some(frame_win),
                maximized: m.maximized,
                fixed: m.fixed,
                pressed,
                dark_mode: self.appearance.dark_mode,
                title_color: self.appearance.title_color,
                border_color: self.appearance.border_color,
            },
        );
        let middle = h - frame::TOP - frame::BOTTOM;
        for strip in [
            (0, 0, w, frame::TOP),
            (0, h - frame::BOTTOM, w, frame::BOTTOM),
            (0, frame::TOP, frame::LEFT, middle),
            (w - frame::RIGHT, frame::TOP, frame::RIGHT, middle),
        ] {
            self.blit(frame_win, &s, w, strip)?;
        }
        Ok(())
    }

    /// The four bars of a resize's outline (not shown yet).
    fn outline_new(&self) -> Res<[Window; 4]> {
        let mut bars = [x11rb::NONE; 4];
        for bar in &mut bars {
            *bar = self.conn.generate_id()?;
            self.conn.create_window(
                self.depth,
                *bar,
                self.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new().override_redirect(1).background_pixel(color::SHADOW),
            )?;
        }
        Ok(bars)
    }

    /// The outline round `(x, y, w, h)`, above everything.
    fn outline_show(&self, bars: &[Window; 4], (x, y, w, h): (i32, i32, i32, i32)) -> Res<()> {
        const T: i32 = 3;
        let sides = [(x, y, w, T), (x, y + h - T, w, T), (x, y, T, h), (x + w - T, y, T, h)];
        for (&bar, (bx, by, bw, bh)) in bars.iter().zip(sides) {
            let aux = ConfigureWindowAux::new().x(bx).y(by).width(bw.max(1) as u32).height(bh.max(1) as u32).stack_mode(StackMode::ABOVE);
            self.conn.configure_window(bar, &aux)?;
            self.conn.map_window(bar)?;
        }
        self.conn.flush()?;
        Ok(())
    }

    /// Moves and sizes a frame, and the program's window inside it.
    fn place(&mut self, frame_win: Window, x: i32, y: i32, w: i32, h: i32) -> Res<()> {
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        let (w, h) = if m.fullscreen { (w, h) } else { (w.max(m.least.0), h.max(m.least.1)) };
        let resized = (w, h) != (m.w, m.h);
        (m.x, m.y, m.w, m.h) = (x, y, w, h);
        let (client, fullscreen) = (m.client, m.fullscreen);
        self.conn.configure_window(frame_win, &ConfigureWindowAux::new().x(x).y(y).width(w as u32).height(h as u32))?;
        let (cx, cy, cw, ch) = if fullscreen { (0, 0, w, h) } else { (frame::LEFT, frame::TOP, frame::inner(w, h).0, frame::inner(w, h).1) };
        self.conn.configure_window(client, &ConfigureWindowAux::new().x(cx).y(cy).width(cw as u32).height(ch as u32))?;
        // Programs learn where they are on screen from this, since inside
        // the frame they never seem to move.
        self.send_configure_notify(client, x + cx, y + cy, cw, ch)?;
        if resized {
            self.paint(frame_win, None)?;
        }
        Ok(())
    }

    /// The screen's size changed (another monitor, or another resolution):
    /// the desktop and the taskbar to its new edges, and every window with
    /// them, so none is left where there's no screen any more.
    fn resize_screen(&mut self, w: i32, h: i32) -> Res<()> {
        if (w, h) == (self.screen_w, self.screen_h) || w < 1 || h <= bar::HEIGHT {
            return Ok(());
        }
        self.close_menu()?;
        (self.screen_w, self.screen_h) = (w, h);
        let work_h = self.work_h();
        let to = |y: i32, h: i32| ConfigureWindowAux::new().x(0).y(y).width(w as u32).height(h as u32);
        self.conn.configure_window(self.bar, &to(work_h, bar::HEIGHT))?;
        self.conn.configure_window(self.desktop_win, &to(0, work_h))?;
        self.reload_wallpaper();
        let old = std::mem::replace(&mut self.root_pixmap, self.conn.generate_id()?);
        self.conn.create_pixmap(self.depth, self.root_pixmap, self.root, w as u16, h as u16)?;
        self.publish_desktops()?;
        self.paint_desktop()?;
        self.conn.free_pixmap(old)?;
        for f in self.windows.keys().copied().collect::<Vec<_>>() {
            let Some(m) = self.windows.get_mut(&f) else { continue };
            m.restore = m.restore.map(|(rx, ry, rw, rh)| fit_rect(rx, ry, rw, rh, w, work_h));
            let to = if m.fullscreen {
                (0, 0, w, h)
            } else if m.maximized {
                (0, 0, w, work_h)
            } else {
                let (x, y, fw, fh) = fit_rect(m.x, m.y, m.w, m.h, w, work_h);
                // One that can't be sized is only moved.
                if m.fixed {
                    (x, y, m.w, m.h)
                } else {
                    (x, y, fw, fh)
                }
            };
            if to != (m.x, m.y, m.w, m.h) {
                self.place(f, to.0, to.1, to.2, to.3)?;
            }
        }
        self.bar_stale = true;
        Ok(())
    }

    /// Alt+Tab: the desktop's windows, most recently used first (minimized ones too),
    /// in a box in the middle of the screen, the next one picked. Tab again
    /// moves on; letting Alt go goes to it.
    fn switch_start(&mut self, forward: bool) -> Res<()> {
        let list: Vec<Window> = self.order.iter().rev().copied().filter(|f| self.windows.get(f).is_some_and(|m| self.here(m.desktop))).collect();
        if list.is_empty() {
            return Ok(());
        }
        let sel = if list.len() == 1 {
            0
        } else if forward {
            1
        } else {
            list.len() - 1
        };
        // Alt's let-go comes here, wherever the pointer is.
        let grab = self.conn.grab_keyboard(false, self.root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?;
        if grab.status != GrabStatus::SUCCESS {
            // Alt is already up (a quick tap): straight there.
            return self.restore(list[sel]);
        }
        let (w, h) = (SWITCH_W, 16 + list.len().min(SWITCH_ROWS) as i32 * SWITCH_ROW);
        let win = self.conn.generate_id()?;
        self.conn.create_window(
            self.depth,
            win,
            self.root,
            ((self.screen_w - w) / 2) as i16,
            ((self.work_h() - h) / 2) as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new().override_redirect(1).background_pixel(color::FACE).event_mask(EventMask::EXPOSURE),
        )?;
        self.conn.map_window(win)?;
        self.conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        self.switcher = Some((win, list, sel));
        // A quick tap: Alt may already be up, its let-go gone elsewhere.
        let keys = self.conn.query_keymap()?.reply()?.keys;
        let down = |k: u8| keys[usize::from(k / 8)] & (1 << (k % 8)) != 0;
        if !down(KEY_ALT_L) && !down(KEY_ALT_R) {
            return self.switch_done(true);
        }
        self.paint_switcher()
    }

    fn switch_step(&mut self, forward: bool) -> Res<()> {
        if let Some((_, list, sel)) = &mut self.switcher {
            let n = list.len();
            *sel = if forward { (*sel + 1) % n } else { (*sel + n - 1) % n };
        }
        self.paint_switcher()
    }

    /// Alt let go (to the window picked) or Escape (nowhere).
    fn switch_done(&mut self, go: bool) -> Res<()> {
        let Some((win, list, sel)) = self.switcher.take() else { return Ok(()) };
        self.conn.destroy_window(win)?;
        self.conn.ungrab_keyboard(CURRENT_TIME)?;
        match list.get(sel) {
            Some(&f) if go => self.restore(f),
            _ => Ok(()),
        }
    }

    fn paint_switcher(&self) -> Res<()> {
        let Some((win, list, sel)) = &self.switcher else { return Ok(()) };
        let (w, rows) = (SWITCH_W, list.len().min(SWITCH_ROWS));
        let h = 16 + rows as i32 * SWITCH_ROW;
        let mut s = Surface::new(w as usize, h as usize);
        s.fill(Rect::new(0, 0, w, h), color::FACE);
        s.bevel(Rect::new(0, 0, w, h), ferro_gfx::Bevel::Window);
        // The picked one in sight in a long list.
        let first = (*sel + 1).saturating_sub(rows);
        let room = ((w - 50) / ferro_gfx::GLYPH_W) as usize;
        for (k, f) in list.iter().enumerate().skip(first).take(rows) {
            let Some(m) = self.windows.get(f) else { continue };
            let r = Rect::new(8, 8 + (k - first) as i32 * SWITCH_ROW, w - 16, SWITCH_ROW);
            let fg = if k == *sel {
                s.fill(r, color::NAVY);
                color::WHITE
            } else {
                color::BLACK
            };
            s.sprite(r.x + 6, r.y + (SWITCH_ROW - 16) / 2, icons::FERRO, 1);
            let title = if m.minimized { format!("{} (minimized)", m.title) } else { m.title.clone() };
            s.text(r.x + 30, r.y + (SWITCH_ROW - ferro_gfx::GLYPH_H) / 2, &ferro_gfx::ellipsize(&title, room), fg);
        }
        self.blit(*win, &s, w, (0, 0, w, h))
    }

    /// Windows+arrow: the window to a half of the screen, maximized, back,
    /// or minimized.
    fn snap(&mut self, frame_win: Window, to: Snap) -> Res<()> {
        let (sw, wh) = (self.screen_w, self.work_h());
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        if m.fullscreen || (m.fixed && to != Snap::Down) {
            return Ok(());
        }
        let half = sw / 2;
        let (left, right) = ((0, 0, half, wh), (half, 0, sw - half, wh));
        let snapped = !m.maximized && m.restore.is_some();
        let place = match to {
            Snap::Up if m.maximized => return Ok(()),
            Snap::Up => return self.toggle_maximize(frame_win),
            Snap::Down if m.maximized => return self.toggle_maximize(frame_win),
            Snap::Down if snapped => m.restore.take().unwrap_or((32, 32, 640, 480)),
            Snap::Down => return self.minimize(frame_win),
            // From the other half: back to its own size first, as Windows does.
            Snap::Left if snapped && (m.x, m.y, m.w, m.h) == right => m.restore.take().unwrap_or(left),
            Snap::Right if snapped && (m.x, m.y, m.w, m.h) == left => m.restore.take().unwrap_or(right),
            Snap::Left | Snap::Right => {
                if m.restore.is_none() {
                    m.restore = Some((m.x, m.y, m.w, m.h));
                }
                if to == Snap::Left {
                    left
                } else {
                    right
                }
            }
        };
        m.maximized = false;
        self.place(frame_win, place.0, place.1, place.2, place.3)?;
        self.paint(frame_win, None)
    }

    fn toggle_maximize(&mut self, frame_win: Window) -> Res<()> {
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        if m.fullscreen || m.fixed {
            return Ok(());
        }
        let to = if m.maximized {
            m.maximized = false;
            m.restore.take().unwrap_or((32, 32, 640, 480))
        } else {
            m.maximized = true;
            m.restore = Some((m.x, m.y, m.w, m.h));
            (0, 0, self.screen_w, self.screen_h - bar::HEIGHT)
        };
        self.place(frame_win, to.0, to.1, to.2, to.3)?;
        self.paint(frame_win, None)
    }

    /// The whole screen, no frame: what games ask for.
    fn set_fullscreen(&mut self, frame_win: Window, on: bool) -> Res<()> {
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        if m.fullscreen == on {
            return Ok(());
        }
        let to = if on {
            if !m.maximized {
                m.restore = Some((m.x, m.y, m.w, m.h));
            }
            m.fullscreen = true;
            (0, 0, self.screen_w, self.screen_h)
        } else {
            m.fullscreen = false;
            m.maximized = false;
            m.restore.take().unwrap_or((32, 32, 640, 480))
        };
        self.publish_state(frame_win)?;
        self.place(frame_win, to.0, to.1, to.2, to.3)?;
        // Over the taskbar while it has the whole screen, under it after.
        let top = if on { frame_win } else { self.bar };
        self.conn.configure_window(top, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        if on {
            // Not over its own dialogs, though.
            let dialogs = self.dialogs_of(frame_win);
            self.raise_dialogs(&dialogs)?;
        }
        self.paint(frame_win, None)
    }

    /// Puts a window away, its dialogs with it. A dialog its program waits on
    /// takes its window along: on its own it would leave that one stuck.
    fn minimize(&mut self, frame_win: Window) -> Res<()> {
        let mut top = frame_win;
        for _ in 0..16 {
            let Some(m) = self.windows.get(&top) else { return Ok(()) };
            match m.parent.filter(|_| self.is_modal(m.client)).and_then(|p| self.by_client(p)) {
                Some(owner) => top = owner,
                None => break,
            }
        }
        let mut away = vec![top];
        away.extend(self.dialogs_of(top));
        for &f in &away {
            let Some(m) = self.windows.get_mut(&f) else { continue };
            if m.minimized {
                continue;
            }
            m.minimized = true;
            m.with_parent = f != top;
            let client = m.client;
            self.conn.unmap_window(f)?;
            self.conn.change_property32(PropMode::REPLACE, client, self.atoms.wm_state, self.atoms.wm_state, &[3, NONE])?;
        }
        self.bar_stale = true;
        if self.active.is_some_and(|a| away.contains(&a)) {
            self.active = None;
            self.focus_top()?;
        }
        Ok(())
    }

    /// On the screen again, no longer minimized (where it is among the
    /// others is `activate`'s to say).
    fn show_again(&mut self, frame_win: Window) -> Res<()> {
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        m.minimized = false;
        m.with_parent = false;
        let client = m.client;
        self.conn.map_window(frame_win)?;
        self.conn.change_property32(PropMode::REPLACE, client, self.atoms.wm_state, self.atoms.wm_state, &[1, NONE])?;
        Ok(())
    }

    /// The folder a file manager window is showing (it says so in a property).
    /// The topmost window (its frame) at `(x, y)` on the screen, if any.
    fn frame_at(&self, x: i32, y: i32) -> Option<Window> {
        self.order.iter().rev().copied().find(|f| {
            self.windows.get(f).is_some_and(|m| !m.minimized && self.here(m.desktop) && x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h)
        })
    }

    fn window_folder(&self, client: Window) -> Option<std::path::PathBuf> {
        let reply = self.conn.get_property(false, client, self.atoms.ferro_current_dir, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
        let dir = std::path::PathBuf::from(String::from_utf8(reply.value).ok()?);
        dir.is_dir().then_some(dir)
    }

    /// A window already open for a pin: the folder's own file manager window
    /// for a pinned folder, else one of the pinned program's (by its class).
    fn pinned_window(&self, exec: &str) -> Option<Window> {
        let newest_first = self.order.iter().rev().copied();
        if let Some(folder) = bar::pinned_folder(exec) {
            return newest_first
                .into_iter()
                .find(|f| self.windows.get(f).is_some_and(|m| self.window_folder(m.client).as_deref() == Some(folder.as_path())));
        }
        let program = exec.split_whitespace().next().map(|p| p.trim_matches('\'').rsplit('/').next().unwrap_or(p).to_lowercase())?;
        newest_first.into_iter().find(|f| self.windows.get(f).is_some_and(|m| !m.class.is_empty() && m.class.to_lowercase() == program))
    }

    fn restore(&mut self, frame_win: Window) -> Res<()> {
        // On another desktop: that one's shown, as Windows does.
        if let Some(desk) = self.windows.get(&frame_win).map(|m| m.desktop).filter(|&d| !self.here(d)) {
            self.switch_desktop(desk)?;
        }
        self.show_again(frame_win)?;
        self.activate(frame_win)
    }

    /// The pointer at `(x, y)` on a frame: an arrow that says what pressing
    /// there does, both ways on an edge or a corner, as on Windows.
    fn frame_cursor(&mut self, frame_win: Window, x: i32, y: i32) -> Res<()> {
        let Some(m) = self.windows.get_mut(&frame_win) else { return Ok(()) };
        let which = match frame::hit(m.w, m.h, x, y, !m.maximized && !m.fullscreen && !m.fixed) {
            Part::Resize(l, t, r, b) => FrameCursors::for_sides(l, t, r, b),
            _ => 0,
        };
        if which != m.cursor {
            m.cursor = which;
            self.conn.change_window_attributes(frame_win, &ChangeWindowAttributesAux::new().cursor(self.cursors.0[which]))?;
        }
        Ok(())
    }

    /// A program asked for its window to come to the front. As on Windows, it
    /// may when that's what the person is doing: the program already has the
    /// front window, the window is minimized, nothing is in front, or they
    /// just started something. Otherwise it would jump over what they're
    /// using (as after a window above it closes), or take them to another
    /// desktop: its taskbar button (or its desktop's) flashes.
    fn asked_forward(&mut self, f: Window) -> Res<()> {
        let Some(m) = self.windows.get(&f) else { return Ok(()) };
        let same_program = |a: Window| a == f || (m.pid.is_some() && self.windows.get(&a).is_some_and(|o| o.pid == m.pid));
        let just_started = now_ms().saturating_sub(LAST_LAUNCH.load(std::sync::atomic::Ordering::Relaxed)) < 2000;
        // From another desktop it never pulls the person over there: that
        // desktop's button flashes instead.
        if self.here(m.desktop) && (m.minimized || just_started || self.active.is_none_or(same_program)) {
            return self.restore(f);
        }
        eprintln!("ferro-wm: kept '{}' behind (it asked to come forward); its taskbar button flashes", m.title);
        if let Some(m) = self.windows.get_mut(&f) {
            if !m.urgent {
                m.urgent = true;
                self.bar_stale = true;
            }
        }
        Ok(())
    }

    /// A moment after a program was asked to close: if its windows are
    /// gone but the process lingers (Electron's helpers do), it and its
    /// children are ended. If a window of it is still there, it's asking
    /// something ("Save changes?") and is left alone: ending it then lost
    /// what the person was about to save.
    fn reap_closed(&self) {
        let now = std::time::Instant::now();
        let due: Vec<u32> = {
            let mut closing = self.closing.borrow_mut();
            let (due, wait): (Vec<_>, Vec<_>) =
                closing.drain(..).partition(|&(_, at)| now.duration_since(at) >= std::time::Duration::from_millis(1200));
            *closing = wait;
            due.into_iter().map(|(p, _)| p).collect()
        };
        for p in due {
            if self.windows.values().any(|w| w.pid == Some(p)) {
                continue;
            }
            std::thread::spawn(move || {
                let proc_path = format!("/proc/{p}");
                if !std::path::Path::new(&proc_path).exists() {
                    return;
                }

                // Recursively collect all descendant process IDs
                let mut to_kill = vec![p];
                if let Ok(entries) = std::fs::read_dir("/proc") {
                    let mut ppid_map: Vec<(u32, u32)> = Vec::new();
                    for entry in entries.flatten() {
                        if let Ok(name) = entry.file_name().into_string() {
                            if let Ok(parsed_pid) = name.parse::<u32>() {
                                if let Ok(stat) = std::fs::read_to_string(format!("/proc/{parsed_pid}/stat")) {
                                    if let Some(idx) = stat.rfind(')') {
                                        let rest = &stat[idx + 1..];
                                        let parts: Vec<&str> = rest.split_whitespace().collect();
                                        if parts.len() >= 2 {
                                            if let Ok(ppid) = parts[1].parse::<u32>() {
                                                ppid_map.push((parsed_pid, ppid));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let mut i = 0;
                    while i < to_kill.len() {
                        let parent = to_kill[i];
                        for &(child, parent_id) in &ppid_map {
                            if parent_id == parent && !to_kill.contains(&child) {
                                to_kill.push(child);
                            }
                        }
                        i += 1;
                    }
                }

                // Polite SIGTERM from leaf processes to root
                for &target_pid in to_kill.iter().rev() {
                    unsafe {
                        libc::kill(target_pid as i32, libc::SIGTERM);
                    }
                }

                std::thread::sleep(std::time::Duration::from_millis(600));

                // Force SIGKILL on anything still lingering
                for &target_pid in to_kill.iter().rev() {
                    if std::path::Path::new(&format!("/proc/{target_pid}")).exists() {
                        unsafe {
                            libc::kill(target_pid as i32, libc::SIGKILL);
                        }
                    }
                }
                // (What it had in memory is wiped as it's freed: the kernel's
                // init_on_free, harden.sh.)
            });
        }
    }

    /// Asks the program to close its window, as its own Close would; a
    /// program that doesn't know how is disconnected. A moment later
    /// `reap_closed` ends what's left of it if its windows are gone
    /// (Electron apps' helper processes linger).
    fn close(&self, frame_win: Window) -> Res<()> {
        let Some(m) = self.windows.get(&frame_win) else { return Ok(()) };
        let pid = m.pid;
        if self.atom_list(m.client, self.atoms.wm_protocols).contains(&self.atoms.wm_delete_window) {
            let msg = ClientMessageEvent::new(32, m.client, self.atoms.wm_protocols, [self.atoms.wm_delete_window, CURRENT_TIME, 0, 0, 0]);
            self.conn.send_event(false, m.client, EventMask::NO_EVENT, msg)?;
        } else {
            self.conn.kill_client(m.client)?;
        }
        self.conn.flush()?;

        if let Some(p) = pid {
            let other_has_pid = self.windows.iter().any(|(&f, win)| f != frame_win && win.pid == Some(p));
            if !other_has_pid {
                self.closing.borrow_mut().push((p, std::time::Instant::now()));
            }
        }
        Ok(())
    }

    fn handle(&mut self, event: Event) -> Res<()> {
        if let Some((w, h)) = ferro_ui::screen_resized(&event, self.root) {
            return self.resize_screen(w, h);
        }
        match event {
            Event::MapRequest(e) => match self.by_client(e.window) {
                Some(f) => self.restore(f)?,
                None => self.manage(e.window, false)?,
            },
            Event::ConfigureRequest(e) => self.configure_request(e)?,
            Event::MapNotify(e) if e.override_redirect => self.popup_shown(e.window)?,
            Event::UnmapNotify(e) if self.popup_windows.contains(&e.window) => self.popup_gone(e.window)?,
            Event::DestroyNotify(e) if self.popup_windows.contains(&e.window) => self.popup_gone(e.window)?,
            // A tray icon's own: its program hid or ended it.
            Event::UnmapNotify(e) if e.event == e.window && self.tray.has(e.window) => self.tray_unmapped(e.window)?,
            Event::DestroyNotify(e) if self.tray.has(e.window) => self.undock(e.window, false)?,
            Event::ReparentNotify(e) if e.parent != self.bar && self.tray.has(e.window) => self.undock(e.window, false)?,
            Event::PropertyNotify(e) if e.atom == self.tray.atoms.xembed_info && self.tray.has(e.window) => self.tray_info_changed(e.window)?,
            Event::UnmapNotify(e) => {
                if let Some(f) = self.by_client(e.window) {
                    let m = self.windows.get_mut(&f).unwrap();
                    if m.ignore_unmaps > 0 {
                        m.ignore_unmaps -= 1;
                    } else if !m.minimized {
                        self.unmanage(f, false)?;
                    }
                }
            }
            Event::DestroyNotify(e) => {
                if let Some(f) = self.by_client(e.window) {
                    self.unmanage(f, true)?;
                }
            }
            Event::LeaveNotify(e) => {
                // Off the frame (into the program, or away): the plain arrow
                // again, which the program's window would otherwise inherit.
                if let Some(m) = self.windows.get_mut(&e.event) {
                    if m.cursor != 0 {
                        m.cursor = 0;
                        self.conn.change_window_attributes(e.event, &ChangeWindowAttributesAux::new().cursor(self.cursors.0[0]))?;
                    }
                }
                if e.event == self.bar {
                    self.show_tip(None)?;
                }
                // Off the desktop (onto a window, or the taskbar): no icon is
                // under the pointer any more.
                if e.event == self.desktop_win && e.detail != NotifyDetail::INFERIOR {
                    if let Some(old) = self.desktop.hovered.take() {
                        if let Some(it) = self.desktop.items.get(old) {
                            let r = it.visual_rect();
                            self.paint_desktop_rect(r)?;
                        }
                    }
                }
            }
            Event::Expose(e) => {
                if e.window == self.bar {
                    if e.count == 0 {
                        self.bar_stale = true;
                    }
                } else if self.menu.as_ref().is_some_and(|m| m.window == e.window) {
                    if e.count == 0 {
                        self.paint_menu()?;
                    }
                } else if self.submenu.as_ref().is_some_and(|s| s.window == e.window) {
                    if e.count == 0 {
                        self.paint_submenu()?;
                    }
                } else if self.nested_submenu.as_ref().is_some_and(|s| s.window == e.window) {
                    if e.count == 0 {
                        self.paint_nested_submenu()?;
                    }
                } else if e.window == self.desktop_win {
                    // Every piece uncovered, not just the last: windows going
                    // (another desktop shown) uncover several at once.
                    let r = Rect::new(i32::from(e.x), i32::from(e.y), i32::from(e.width), i32::from(e.height));
                    self.paint_desktop_rect(r)?;
                } else if e.count == 0 {
                    self.paint(e.window, None)?;
                }
            }
            Event::PropertyNotify(e) => {
                if e.atom == self.atoms.net_wm_name || e.atom == Atom::from(AtomEnum::WM_NAME) {
                    if let Some(f) = self.by_client(e.window) {
                        // An empty read (the program swapping its title, or a
                        // reply that didn't come) leaves the title it had.
                        let title = self.title_of(e.window);
                        if !title.trim().is_empty() {
                            self.windows.get_mut(&f).unwrap().title = title;
                        }
                        self.bar_stale = true;
                        self.paint(f, None)?;
                    }
                } else if e.atom == Atom::from(AtomEnum::WM_TRANSIENT_FOR) {
                    // Some programs say whose dialog it is only once it's shown.
                    let parent = self.transient_for(e.window);
                    if let Some(f) = self.by_client(e.window) {
                        let m = self.windows.get_mut(&f).unwrap();
                        if m.parent != parent {
                            m.parent = parent;
                            let owner = parent.and_then(|p| self.by_client(p));
                            if let Some(a) = self.active.filter(|&a| a == f || Some(a) == owner) {
                                self.activate(a)?;
                            }
                        }
                    }
                } else if e.atom == self.atoms.ferro_switches {
                    if let Ok(cookie) = self.conn.get_property(false, self.root, self.atoms.ferro_switches, AtomEnum::CARDINAL, 0, 5) {
                        if let Ok(reply) = cookie.reply() {
                            if let Some(mut iter) = reply.value32() {
                                if let (Some(net), Some(mic), Some(cam), Some(vpn), Some(tor)) =
                                    (iter.next(), iter.next(), iter.next(), iter.next(), iter.next())
                                {
                                    self.store.switches.network = net != 0;
                                    self.store.switches.microphone = mic != 0;
                                    self.store.switches.camera = cam != 0;
                                    self.store.switches.vpn = vpn != 0;
                                    self.store.switches.tor = tor != 0;
                                }
                            }
                        }
                    }
                    if let Ok(home) = std::env::var("HOME") {
                        let conf = std::path::PathBuf::from(home).join(".config").join("ferro").join("switches.conf");
                        if let Ok(text) = std::fs::read_to_string(conf) {
                            for line in text.lines() {
                                if let Some((k, v)) = line.split_once('=') {
                                    let b = v.trim() == "true" || v.trim() == "1" || v.trim() == "on";
                                    match k.trim() {
                                        "network" => self.store.switches.network = b,
                                        "microphone" => self.store.switches.microphone = b,
                                        "camera" => self.store.switches.camera = b,
                                        "vpn" => self.store.switches.vpn = b,
                                        "tor" => self.store.switches.tor = b,
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    // Whatever was said: the microphone, camera and network as enforced.
                    self.store.switches = self.store.switches.enforced();
                    self.bar_stale = true;
                } else if e.atom == self.atoms.ferro_screen {
                    self.screen_seen_by = self
                        .conn
                        .get_property(false, self.root, self.atoms.ferro_screen, AtomEnum::ANY, 0, 1024)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map(|r| String::from_utf8_lossy(&r.value).replace('\n', ", "))
                        .filter(|s| !s.is_empty());
                    self.bar_stale = true;
                } else if e.atom == self.atoms.ferro_appearance {
                    let mut got_prop = false;
                    if let Ok(cookie) = self.conn.get_property(false, self.root, self.atoms.ferro_appearance, AtomEnum::CARDINAL, 0, 2) {
                        if let Ok(reply) = cookie.reply() {
                            if let Some(mut iter) = reply.value32() {
                                if let Some(col) = iter.next() {
                                    self.appearance.desktop_color = col;
                                    got_prop = true;
                                }
                                if let Some(dark) = iter.next() {
                                    self.appearance.dark_mode = dark != 0;
                                    got_prop = true;
                                }
                            }
                        }
                    }
                    if !got_prop {
                        self.appearance = Appearance::load();
                    } else {
                        let app = Appearance::load();
                        self.appearance.wallpaper = app.wallpaper;
                        self.appearance.logon_wallpaper = app.logon_wallpaper;
                        self.appearance.title_color = app.title_color;
                        self.appearance.border_color = app.border_color;
                        if app.text_size != self.appearance.text_size {
                            text_in_programs(app.text_size);
                        }
                        (self.appearance.icon_size, self.appearance.text_size) = (app.icon_size, app.text_size);
                    }
                    self.desktop.set_icon_size(self.appearance.icon_size, self.screen_w, self.screen_h);
                    self.reload_wallpaper();
                    self.paint_desktop()?;
                    let frames: Vec<Window> = self.windows.keys().copied().collect();
                    for f in frames {
                        let _ = self.paint(f, None);
                    }
                    self.bar_stale = true;
                } else if e.atom == self.atoms.wm_hints {
                    if let Some(f) = self.by_client(e.window) {
                        if let Ok(reply) = self.conn.get_property(false, e.window, self.atoms.wm_hints, AtomEnum::WM_HINTS, 0, 9)?.reply() {
                            if let Some(mut data) = reply.value32() {
                                if let Some(flags) = data.next() {
                                    let urgent = (flags & (1 << 8)) != 0;
                                    if let Some(m) = self.windows.get_mut(&f) {
                                        if self.active != Some(f) && m.urgent != urgent {
                                            m.urgent = urgent;
                                            self.bar_stale = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Event::ClientMessage(e) => self.client_message(e)?,
            // Alt let go: to the window picked in Alt+Tab's list.
            Event::KeyRelease(e) if (e.detail == KEY_ALT_L || e.detail == KEY_ALT_R) && self.switcher.is_some() => self.switch_done(true)?,
            Event::KeyPress(e) if self.switcher.is_some() => match e.detail {
                KEY_TAB => self.switch_step(u16::from(e.state) & SHIFT == 0)?,
                KEY_ESCAPE => self.switch_done(false)?,
                _ => {}
            },
            Event::KeyRelease(e) if e.detail == KEY_SUPER_L || e.detail == KEY_SUPER_R => {
                if std::mem::take(&mut self.super_alone) {
                    if self.menu.is_some() {
                        self.close_menu()?;
                    } else {
                        self.open_menu()?;
                    }
                }
            }
            // The Windows key alone opens the Start menu when let go; with
            // another key it's that shortcut.
            Event::KeyPress(e) if e.detail == KEY_SUPER_L || e.detail == KEY_SUPER_R => self.super_alone = true,
            Event::KeyPress(e) if self.menu.is_some() && self.search_key(&e)? => {}
            Event::KeyPress(e) if self.menu.is_some() && self.menu_key(e.detail)? => {}
            Event::KeyPress(e)
                if std::mem::take(&mut self.super_alone) && u16::from(e.state) & SUPER != 0 && shortcut(u16::from(e.state), e.detail).is_none() => {}
            Event::KeyPress(e) => match shortcut(u16::from(e.state), e.detail).or_else(|| {
                let held = u16::from(e.state) & (SHIFT | CONTROL | ALT | SUPER);
                (held == 0 && self.print_keys.contains(&e.detail)).then_some(Shortcut::Snip)
            }) {
                Some(Shortcut::Snap(to)) => match self.active {
                    Some(f) => self.snap(f, to)?,
                    // Nothing in front: Windows+Up brings back the window
                    // minimized last (Windows+Down's undo).
                    None if to == Snap::Up => {
                        if let Some(f) =
                            self.order.iter().rev().copied().find(|f| self.windows.get(f).is_some_and(|m| m.minimized && self.here(m.desktop)))
                        {
                            self.restore(f)?;
                        }
                    }
                    None => {}
                },
                Some(Shortcut::Switch(forward)) => self.switch_start(forward)?,
                Some(Shortcut::Desktop(next)) => self.step_desktop(next, false)?,
                Some(Shortcut::TakeToDesktop(next)) => self.step_desktop(next, true)?,
                Some(Shortcut::NewDesktop) => self.add_desktop()?,
                Some(Shortcut::CloseDesktop) => self.remove_desktop(self.current_desktop)?,
                Some(Shortcut::ClipboardHistory) => launch("ferro-clipboard --pick"),
                Some(Shortcut::Notifications) => launch("ferro-notifications"),
                Some(Shortcut::TaskManager) => launch("ferro-taskmgr"),
                Some(Shortcut::StartMenu) if self.menu.is_some() => self.close_menu()?,
                Some(Shortcut::StartMenu) => self.open_menu()?,
                Some(Shortcut::Files) => launch("ferro-files"),
                Some(Shortcut::Snip) => launch("ferro-snip"),
                Some(Shortcut::ShowDesktop) => self.toggle_show_desktop()?,
                Some(Shortcut::Panic) => launch("sudo -n /sbin/poweroff -ff || systemctl poweroff --force || systemctl poweroff -i"),
                Some(Shortcut::LockScreen) => {
                    // No new USB devices until the password is typed
                    // (heavy/ferro-usb-lock); check-password lets them in again.
                    launch(&format!("{HUSH}; {QUIET}; {USB_LOCK}; ferro-screensaver --lock || until {LOGON}; do sleep 1; done; {UNQUIET}; {UNHUSH}"))
                }
                Some(Shortcut::CloseWindow) => {
                    if let Some(frame_win) = self.active {
                        self.close(frame_win)?;
                    }
                }
                None => {
                    if let Some(ren) = &mut self.desktop.renaming {
                        let ctrl = u16::from(e.state) & KeyButMask::CONTROL.bits() != 0;
                        let shift = u16::from(e.state) & KeyButMask::SHIFT.bits() != 0;
                        match ren.edit.key(self.keymap.typed(&e), ctrl, shift) {
                            ferro_ui::Edit::Done => {
                                self.desktop.commit_rename();
                                self.paint_full_desktop()?;
                            }
                            ferro_ui::Edit::Cancel => {
                                self.desktop.cancel_rename();
                                self.paint_full_desktop()?;
                            }
                            ferro_ui::Edit::Changed => self.paint_full_desktop()?,
                            ferro_ui::Edit::Ignored => {}
                        }
                    } else if self.active.is_none() || e.event == self.root {
                        let ctrl = u16::from(e.state) & KeyButMask::CONTROL.bits() != 0;
                        if e.detail == KEY_DELETE {
                            if self.desktop.delete_selected() {
                                self.desktop.refresh(self.screen_w, self.screen_h);
                                self.paint_desktop_surface()?;
                                self.keep_bin_current()?;
                            }
                        } else if ctrl && e.detail == KEY_C {
                            self.desktop.copy_selected();
                        } else if ctrl && e.detail == KEY_X {
                            self.desktop.cut_selected();
                        } else if ctrl && e.detail == KEY_V {
                            if desktop::paste_clipboard_to_desktop().is_some() {
                                self.desktop.refresh(self.screen_w, self.screen_h);
                                self.paint_desktop_surface()?;
                            }
                        } else if ctrl && e.detail == KEY_A {
                            self.desktop.select_all();
                            self.paint_desktop_surface()?;
                        } else if e.detail == KEY_F5 {
                            self.desktop.refresh(self.screen_w, self.screen_h);
                            self.paint_desktop_surface()?;
                        } else if e.detail == KEY_RETURN {
                            if let Some(sel) = self.desktop.selected {
                                if let Some(item) = self.desktop.items.get(sel) {
                                    launch(&item.exec_command());
                                }
                            }
                        } else if e.detail == KEY_F2 {
                            if let Some(sel) = self.desktop.selected {
                                self.desktop.start_rename(sel);
                                self.paint_full_desktop()?;
                            }
                        }
                    }
                }
            },
            Event::ButtonPress(e) => self.button_press(e)?,
            Event::MotionNotify(e) => self.motion(e)?,
            Event::ButtonRelease(e) => self.button_release(e)?,
            _ => {}
        }
        Ok(())
    }

    fn configure_request(&mut self, e: ConfigureRequestEvent) -> Res<()> {
        let Some(f) = self.by_client(e.window) else {
            // Not ours (yet): let it have what it asks for.
            let aux = ConfigureWindowAux::from_configure_request(&e);
            self.conn.configure_window(e.window, &aux)?;
            return Ok(());
        };
        if e.value_mask.contains(ConfigWindow::STACK_MODE) && e.stack_mode == StackMode::ABOVE {
            self.asked_forward(f)?;
        }
        let m = &self.windows[&f];
        if m.fullscreen || m.maximized {
            // It stays where it is; tell it so.
            return self.place(f, m.x, m.y, m.w, m.h);
        }
        let (mut w, mut h) = (m.w, m.h);
        if e.value_mask.contains(ConfigWindow::WIDTH) {
            w = i32::from(e.width) + frame::LEFT + frame::RIGHT;
        }
        if e.value_mask.contains(ConfigWindow::HEIGHT) {
            h = i32::from(e.height) + frame::TOP + frame::BOTTOM;
        }
        // Retain m.x and m.y for managed windows: do not allow client to reset window manager position
        let (x, y, w, h) = fit_rect(m.x, m.y, w, h, self.screen_w, self.work_h());
        self.place(f, x, y, w, h)
    }

    fn client_message(&mut self, e: ClientMessageEvent) -> Res<()> {
        if e.window == self.tray.win && e.type_ == self.tray.atoms.opcode {
            return self.tray_message(&e);
        }
        if e.type_ == self.atoms.ferro_place {
            // The file manager dropped these on the desktop at (x, y): they go
            // there once they've arrived (copying may take a moment).
            let reply = self.conn.get_property(true, self.root, self.atoms.ferro_place, AtomEnum::ANY, 0, 65536)?.reply()?;
            let names: Vec<String> = String::from_utf8_lossy(&reply.value).lines().filter(|l| !l.is_empty()).map(str::to_owned).collect();
            let d = e.data.as_data32();
            self.desktop.place_at(&names, d[0] as i32, d[1] as i32);
            if self.desktop.refresh_pending(self.screen_w, self.screen_h) {
                self.paint_full_desktop()?;
            }
            return Ok(());
        }
        if e.type_ == self.atoms.ferro_info {
            // The Image Viewer and the Video Player may start nothing: they
            // ask, and only the Info window, only for a file, is opened.
            let reply = self.conn.get_property(true, self.root, self.atoms.ferro_info, AtomEnum::ANY, 0, 4096)?.reply()?;
            let path = std::path::PathBuf::from(String::from_utf8_lossy(&reply.value).into_owned());
            if path.is_file() {
                launch(&format!("ferro-info {}", ferro_associations::shell_quote(&path.to_string_lossy())));
            }
            return Ok(());
        }
        if e.type_ == self.atoms.ferro_refresh {
            // Programs may have come or gone, or moved Start menu folder.
            self.app_cache = None;
            self.desktop.refresh(self.screen_w, self.screen_h);
            self.paint_full_desktop()?;
            return Ok(());
        }
        if e.type_ == self.atoms.ferro_tick {
            self.flash_tick = self.flash_tick.wrapping_add(1);
            self.reap_closed();
            // A file come or gone in the Desktop folder (a download, a save
            // from a program): shown now. Not while a name is being typed.
            let changed = std::fs::metadata(desktop::desktop_dir()).and_then(|m| m.modified()).ok();
            if changed != self.desktop_changed {
                let first = self.desktop_changed.is_none();
                self.desktop_changed = changed;
                if !first && self.desktop.renaming.is_none() && self.drag.is_none() {
                    self.desktop.refresh(self.screen_w, self.screen_h);
                    self.paint_full_desktop()?;
                }
            }
            if let Some((i, at)) = self.rename_soon {
                if std::time::Instant::now() >= at {
                    self.rename_soon = None;
                    if self.desktop.renaming.is_none() && self.desktop.selected == Some(i) {
                        self.desktop.start_rename(i);
                        self.paint_full_desktop()?;
                    }
                }
            }
            self.keep_bin_current()?;
            // Files dropped from the file manager that have arrived since.
            if self.desktop.refresh_pending(self.screen_w, self.screen_h) {
                self.paint_full_desktop()?;
            }
            // Thumbnails made aside since the last tick (pictures, videos).
            if self.desktop.take_thumbnails() {
                self.paint_full_desktop()?;
            }
            let has_urgent = self.windows.values().any(|m| m.urgent && self.active != Some(m.frame));

            // Only check memory footprint every 20 ticks (10 seconds) or when clock minute changes
            let cur_clock = clock_text();
            let clock_changed = cur_clock != self.last_clock_text;
            let check_mem = self.flash_tick.is_multiple_of(20);

            if self.flash_tick.is_multiple_of(4) {
                // The switches as the flyout or Network & Privacy last set them.
                let switches = ferro_sandbox::store::Store::load(ferro_sandbox::store::DEFAULT_PATH).switches;
                if switches != self.store.switches {
                    self.store.switches = switches;
                    self.bar_stale = true;
                }
                let now = devices_in_use();
                if now != self.in_use {
                    self.in_use = now;
                    self.bar_stale = true;
                }
            }
            // Five seconds, so a charger pulled out is seen soon.
            if self.flash_tick.is_multiple_of(10) {
                let now = battery::read();
                if now != self.battery {
                    let moved = now.is_some() != self.battery.is_some();
                    self.battery = now;
                    self.bar_stale = true;
                    if moved {
                        self.tray_layout()?;
                    }
                }
            }
            if has_urgent || clock_changed || check_mem {
                if clock_changed {
                    self.last_clock_text = cur_clock;
                }
                let cur_tray = tray_text();
                if cur_tray != self.last_tray_text || has_urgent {
                    self.last_tray_text = cur_tray;
                    self.bar_stale = true;
                }
            }
            return Ok(());
        }
        if e.type_ == self.atoms.net_current_desktop {
            // A pager: show that desktop.
            return self.switch_desktop(e.data.as_data32()[0]);
        }
        if e.type_ == self.atoms.net_number_of_desktops {
            let n = e.data.as_data32()[0];
            return self.renumber(n, self.current_desktop, |d| d);
        }
        if e.type_ == self.atoms.net_active_window {
            let data = e.data.as_data32();
            if let Some(f) = self.by_client(e.window) {
                // 2: from a taskbar or the like, for the person.
                if data[0] == 2 {
                    self.restore(f)?;
                } else {
                    self.asked_forward(f)?;
                }
            }
            return Ok(());
        }
        let Some(f) = self.by_client(e.window) else { return Ok(()) };
        let data = e.data.as_data32();
        if e.type_ == self.atoms.net_wm_desktop {
            // A program or a pager moving a window to another desktop.
            let desk = data[0];
            if desk == workspaces::ALL || desk < self.desktops {
                self.move_to_desktop(f, desk, false)?;
            }
            return Ok(());
        }
        if e.type_ == self.atoms.net_wm_state && (data[1] == self.atoms.net_wm_state_sticky || data[2] == self.atoms.net_wm_state_sticky) {
            // 0 = off (back to the desktop shown), 1 = on every desktop, 2 = the other one.
            let now = self.windows[&f].desktop == workspaces::ALL;
            let on = match data[0] {
                0 => false,
                1 => true,
                _ => !now,
            };
            if on != now {
                self.move_to_desktop(f, if on { workspaces::ALL } else { self.current_desktop }, false)?;
            }
        }
        if e.type_ == self.atoms.net_wm_state && (data[1] == self.atoms.net_wm_state_fullscreen || data[2] == self.atoms.net_wm_state_fullscreen) {
            // 0 = off, 1 = on, 2 = the other one.
            let now = self.windows[&f].fullscreen;
            let on = match data[0] {
                0 => false,
                1 => true,
                _ => !now,
            };
            self.set_fullscreen(f, on)?;
        } else if e.type_ == self.atoms.net_wm_state
            && (data[1] == self.atoms.net_wm_state_demands_attention || data[2] == self.atoms.net_wm_state_demands_attention)
        {
            let on = match data[0] {
                0 => false,
                1 => true,
                _ => !self.windows.get(&f).map(|m| m.urgent).unwrap_or(false),
            };
            if let Some(m) = self.windows.get_mut(&f) {
                if self.active != Some(f) && m.urgent != on {
                    m.urgent = on;
                    self.bar_stale = true;
                }
            }
        }
        Ok(())
    }

    fn button_press(&mut self, e: ButtonPressEvent) -> Res<()> {
        if e.event == self.root && e.detail == 3 && !self.popup_windows.is_empty() && self.popup_press(e)? {
            return Ok(());
        }
        if self.menu.is_some() {
            return self.menu_click(i32::from(e.root_x), i32::from(e.root_y), e.detail);
        }
        if e.event == self.bar {
            return self.bar_click(i32::from(e.event_x), i32::from(e.event_y), e.detail);
        }
        if e.event == self.root || e.event == self.desktop_win {
            return self.root_click(e);
        }
        // A click inside a program: forward it once its window is in front.
        if let Some(f) = self.by_client(e.event) {
            self.activate(f)?;
            self.conn.allow_events(Allow::REPLAY_POINTER, e.time)?;
            return Ok(());
        }
        let f = e.event;
        let (w, h, x, y, maximized, restore, fixed) = match self.windows.get(&f) {
            Some(m) => (m.w, m.h, m.x, m.y, m.maximized, m.restore, m.fixed),
            None => return Ok(()),
        };
        self.activate(f)?;
        if e.detail != 1 {
            return Ok(());
        }
        let (px, py) = (i32::from(e.event_x), i32::from(e.event_y));
        let part = frame::hit(w, h, px, py, !maximized && !fixed);
        if matches!(part, Part::Close | Part::Maximize | Part::Minimize) {
            // The button's let go is the desktop's: with the window gone (or
            // moved) from under the pointer it would land on the one behind.
            let mask = EventMask::BUTTON_RELEASE | EventMask::BUTTON_PRESS;
            let _ = self.conn.grab_pointer(false, self.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, e.time);
        }
        match part {
            Part::Close => return self.close(f),
            Part::Maximize => return self.toggle_maximize(f),
            Part::Minimize => return self.minimize(f),
            Part::Title => {
                let now = std::time::Instant::now();
                let is_double_click = match self.last_title_click {
                    Some((prev_time, prev_f)) => prev_f == f && now.duration_since(prev_time).as_millis() < 400,
                    None => false,
                };
                self.last_title_click = Some((now, f));
                if is_double_click {
                    self.toggle_maximize(f)?;
                    return Ok(());
                }

                let (mut cur_x, mut cur_y) = (x, y);
                if maximized {
                    if let Some((_, _, rw, rh)) = restore {
                        if let Some(m) = self.windows.get_mut(&f) {
                            m.maximized = false;
                            m.restore = None;
                        }
                        cur_x = (i32::from(e.root_x) - rw / 2).clamp(0, (self.screen_w - rw).max(0));
                        cur_y = 0;
                        self.place(f, cur_x, cur_y, rw, rh)?;
                        self.paint(f, None)?;
                    }
                }
                self.drag = Some(Drag::Move { frame: f, dx: i32::from(e.root_x) - cur_x, dy: i32::from(e.root_y) - cur_y });
                let mask = EventMask::BUTTON_RELEASE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION;
                let _ = self.conn.grab_pointer(false, self.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, CURRENT_TIME);
            }
            Part::Resize(l, t, r, b) => {
                let outline = self.outline_new()?;
                self.outline_show(&outline, (x, y, w, h))?;
                let (start, origin) = ((i32::from(e.root_x), i32::from(e.root_y)), (x, y, w, h));
                self.drag = Some(Drag::Resize { frame: f, sides: (l, t, r, b), start, origin, now: origin, outline });
                let mask = EventMask::BUTTON_RELEASE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION;
                let _ = self.conn.grab_pointer(false, self.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, CURRENT_TIME);
            }
            _ => {}
        }
        Ok(())
    }

    /// A click on the name being typed on the desktop, if it's there:
    /// placing the cursor, selecting, or the Cut / Copy / Paste menu.
    fn rename_click(&mut self, e: &ButtonPressEvent) -> Res<bool> {
        let (x, y) = (i32::from(e.root_x), i32::from(e.root_y));
        let sw = self.screen_w;
        let Some(ren) = &mut self.desktop.renaming else { return Ok(false) };
        let Some(item) = self.desktop.items.get(ren.item_idx) else { return Ok(false) };
        let area = desktop::rename_rect(item, ren.edit.text(), sw);
        if !area.contains(x, y) {
            return Ok(false);
        }
        match e.detail {
            1 => {
                if e.time.wrapping_sub(ren.last_click) < 400 {
                    ren.edit.select_word(area.inset(1), x);
                    ren.last_click = 0;
                } else {
                    ren.edit.click(area.inset(1), x, u16::from(e.state) & KeyButMask::SHIFT.bits() != 0);
                    ren.dragging = true;
                    ren.last_click = e.time;
                }
                self.paint_full_desktop()?;
            }
            3 => {
                let (a, b) = ren.edit.selection();
                let mut choices = Vec::new();
                if ren.edit.can_undo() {
                    choices.push(Choice::EditName(EditOp::Undo));
                }
                if a != b {
                    choices.extend([Choice::EditName(EditOp::Cut), Choice::EditName(EditOp::Copy)]);
                }
                choices.push(Choice::EditName(EditOp::Paste));
                if a != b {
                    choices.push(Choice::EditName(EditOp::Delete));
                }
                choices.extend([Choice::Separator, Choice::EditName(EditOp::SelectAll)]);
                self.spawn_menu(x, Some(y), choices, false, bar::CONTEXT_MENU_W, None)?;
            }
            _ => {}
        }
        Ok(true)
    }

    fn root_click(&mut self, e: ButtonPressEvent) -> Res<()> {
        mark_launch();
        if self.rename_click(&e)? {
            return Ok(());
        }
        // A second click: a double click (opening), not a rename.
        self.rename_soon = None;
        self.rename_armed = None;
        if self.desktop.renaming.is_some() {
            self.desktop.commit_rename();
            self.paint_full_desktop()?;
        }
        let (x, y) = (i32::from(e.root_x), i32::from(e.root_y));
        let hit = self.desktop.hit(x, y);
        if let Some(prev) = self.active.take() {
            let _ = self.conn.set_input_focus(InputFocus::POINTER_ROOT, self.root, CURRENT_TIME);
            let _ = self.conn.delete_property(self.root, self.atoms.net_active_window);
            let _ = self.paint(prev, None);
            self.bar_stale = true;
        }
        let ctrl = u16::from(e.state) & KeyButMask::CONTROL.bits() != 0;
        if let Some(old_h) = self.desktop.hovered.take() {
            if let Some(it) = self.desktop.items.get(old_h) {
                let _ = self.paint_desktop_rect(it.visual_rect());
            }
        }
        if e.detail == 1 {
            let now = std::time::Instant::now();
            let is_double_click = match self.last_desktop_click {
                Some((prev_time, prev_hit)) => hit.is_some() && hit == Some(prev_hit) && now.duration_since(prev_time).as_millis() < 650,
                None => false,
            };

            if is_double_click {
                self.last_desktop_click = None;
                if let Some(idx) = hit {
                    if let Some(item) = self.desktop.items.get(idx) {
                        let cmd = item.exec_command();
                        // A folder already open in a window of its own: that
                        // window comes up, as on Windows. Only that folder's
                        // window: a program's whose title happens to have
                        // the same name has nothing to do with it.
                        let open_folder = matches!(item.kind, desktop::ItemKind::Folder(_)).then(|| self.pinned_window(&cmd)).flatten();
                        match open_folder {
                            Some(f) if self.windows.get(&f).is_some_and(|m| m.minimized) => self.restore(f)?,
                            Some(f) => self.activate(f)?,
                            None => launch(&cmd),
                        }
                    }
                }
                self.desktop.clear_selection();
                self.drag = None;
                self.paint_full_desktop()?;
                return Ok(());
            }
            self.last_desktop_click = hit.map(|idx| (now, idx));
            let shift = u16::from(e.state) & KeyButMask::SHIFT.bits() != 0;
            let only = self.desktop.selected_items.len() <= 1;
            self.rename_armed = hit.filter(|&i| only && self.desktop.selected == Some(i) && !ctrl && !shift);
            let old_sel = self.desktop.selected_items.clone();
            if let Some(idx) = hit {
                if ctrl {
                    if self.desktop.selected_items.contains(&idx) {
                        self.desktop.selected_items.remove(&idx);
                        if self.desktop.selected == Some(idx) {
                            self.desktop.selected = self.desktop.selected_items.iter().copied().next();
                        }
                    } else {
                        self.desktop.selected_items.insert(idx);
                        self.desktop.selected = Some(idx);
                    }
                } else if !self.desktop.is_selected(idx) {
                    self.desktop.set_single_selected(Some(idx));
                } else {
                    self.desktop.selected = Some(idx);
                }
                let item = &self.desktop.items[idx];
                let mut others = Vec::new();
                if self.desktop.selected_items.contains(&idx) {
                    for &other_idx in &self.desktop.selected_items {
                        if other_idx != idx {
                            if let (Some(cur), Some(oth)) = (self.desktop.items.get(idx), self.desktop.items.get(other_idx)) {
                                others.push((other_idx, oth.x - cur.x, oth.y - cur.y));
                            }
                        }
                    }
                }
                self.drag = Some(Drag::Desktop { item: idx, start: (x, y), origin: (item.x, item.y), moved: false, others });
                let mask = EventMask::BUTTON_RELEASE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION;
                let _ =
                    self.conn.grab_pointer(false, self.desktop_win, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, CURRENT_TIME);
                let to_paint: Vec<Rect> = self
                    .desktop
                    .items
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| old_sel.contains(i) != self.desktop.selected_items.contains(i))
                    .map(|(_, it)| it.visual_rect())
                    .collect();
                for r in to_paint {
                    self.paint_desktop_rect(r)?;
                }
            } else {
                self.desktop.clear_selection();
                self.drag = Some(Drag::DesktopSelect { start_x: x, start_y: y, cur_x: x, cur_y: y });
                let mask = EventMask::BUTTON_RELEASE | EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION;
                let _ =
                    self.conn.grab_pointer(false, self.desktop_win, mask, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, x11rb::NONE, CURRENT_TIME);
                let to_paint: Vec<Rect> =
                    self.desktop.items.iter().enumerate().filter(|(i, _)| old_sel.contains(i)).map(|(_, it)| it.visual_rect()).collect();
                for r in to_paint {
                    self.paint_desktop_rect(r)?;
                }
            }
        } else if e.detail == 3 {
            let old_sel = self.desktop.selected_items.clone();
            if let Some(idx) = hit {
                if !self.desktop.is_selected(idx) {
                    self.desktop.set_single_selected(Some(idx));
                }
            } else {
                self.desktop.clear_selection();
            }
            let to_paint: Vec<Rect> = self
                .desktop
                .items
                .iter()
                .enumerate()
                .filter(|(i, _)| old_sel.contains(i) != self.desktop.selected_items.contains(i))
                .map(|(_, it)| it.visual_rect())
                .collect();
            for r in to_paint {
                self.paint_desktop_rect(r)?;
            }
            self.open_desktop_menu(x, y, hit)?;
        }
        Ok(())
    }

    fn motion(&mut self, e: MotionNotifyEvent) -> Res<()> {
        let (rx, ry) = (i32::from(e.root_x), i32::from(e.root_y));
        if let Some(ren) = self.desktop.renaming.as_mut().filter(|r| r.dragging) {
            if let Some(item) = self.desktop.items.get(ren.item_idx) {
                let area = desktop::rename_rect(item, ren.edit.text(), self.screen_w);
                ren.edit.drag(area.inset(1), rx);
                return self.paint_full_desktop();
            }
        }
        if self.drag.is_none() && self.menu.is_none() {
            self.frame_cursor(e.event, i32::from(e.event_x), i32::from(e.event_y))?;
        }
        if self.menu.is_some() {
            // 1. Nested submenu hover (tertiary flyout)
            let (inside_nested, nested_changed) = if let Some(nested) = &mut self.nested_submenu {
                let inside = (nested.x..nested.x + nested.width).contains(&rx) && (nested.y..nested.y + nested.layout.height).contains(&ry);
                if inside {
                    let hover = bar::menu_hit_with_layout(&nested.items(), rx - nested.x, ry - nested.y, false, &nested.layout);
                    if hover != nested.hover {
                        nested.hover = hover;
                        (true, true)
                    } else {
                        (true, false)
                    }
                } else {
                    (false, false)
                }
            } else {
                (false, false)
            };
            if nested_changed {
                self.paint_nested_submenu()?;
                return Ok(());
            }
            if inside_nested {
                return Ok(());
            }

            // 2. Submenu hover (secondary flyout)
            let prev_sub_hover = self.submenu.as_ref().and_then(|m| m.hover);
            let (inside_sub, sub_changed, open_nested) = if let Some(sub) = &mut self.submenu {
                let inside = (sub.x..sub.x + sub.width).contains(&rx) && (sub.y..sub.y + sub.layout.height).contains(&ry);
                if inside {
                    let hover = bar::menu_hit_with_layout(&sub.items(), rx - sub.x, ry - sub.y, false, &sub.layout);
                    // A gap or separator changes nothing.
                    if hover.is_some() && hover != sub.hover {
                        sub.hover = hover;
                        let open_nested = hover.and_then(|idx| match &sub.choices[idx] {
                            Choice::Submenu(kind) => Some((kind.clone(), idx)),
                            _ => None,
                        });
                        (true, true, Some(open_nested))
                    } else {
                        (true, false, None)
                    }
                } else {
                    (false, false, None)
                }
            } else {
                (false, false, None)
            };

            if inside_sub && sub_changed && self.heading_into(self.nested_submenu.as_ref(), self.submenu.as_ref(), rx, ry) {
                // On the way to the open flyout: what's passed over doesn't
                // count, so the flyout stays open.
                if let Some(sub) = &mut self.submenu {
                    sub.hover = prev_sub_hover;
                }
                self.menu_pointer = (rx, ry);
                return Ok(());
            }
            if inside_sub {
                self.menu_pointer = (rx, ry);
                if sub_changed {
                    self.paint_submenu()?;
                    if let Some(Some((k, idx))) = open_nested {
                        self.open_nested_submenu(k, idx)?;
                    } else if let Some(None) = open_nested {
                        self.close_nested_submenu()?;
                    }
                }
                return Ok(());
            }

            // 3. Main menu hover (primary menu)
            let prev_menu_hover = self.menu.as_ref().and_then(|m| m.hover);
            let (inside_menu, hover_changed, open_sub) = {
                let menu = self.menu.as_mut().unwrap();
                let menu_h = menu.layout.height;
                let inside_menu = (menu.x..menu.x + menu.width).contains(&rx) && (menu.y..menu.y + menu_h).contains(&ry);
                if inside_menu {
                    let hover = bar::menu_hit_with_layout(&menu.items(), rx - menu.x, ry - menu.y, menu.with_band, &menu.layout);
                    if hover.is_some() && hover != menu.hover {
                        menu.hover = hover;
                        let open_sub = hover.and_then(|idx| match &menu.choices[idx] {
                            Choice::Submenu(kind) => Some((kind.clone(), idx)),
                            _ => None,
                        });
                        (true, true, Some(open_sub))
                    } else {
                        (true, false, None)
                    }
                } else {
                    (false, false, None)
                }
            };

            if inside_menu && hover_changed && self.heading_into(self.submenu.as_ref(), self.menu.as_ref(), rx, ry) {
                if let Some(menu) = &mut self.menu {
                    menu.hover = prev_menu_hover;
                }
                self.menu_pointer = (rx, ry);
                return Ok(());
            }
            self.menu_pointer = (rx, ry);
            if inside_menu {
                if hover_changed {
                    self.paint_menu()?;
                    if let Some(Some((k, idx))) = open_sub {
                        self.open_submenu(k, idx)?;
                    } else if let Some(None) = open_sub {
                        self.close_submenu()?;
                    }
                }
                return Ok(());
            }
            return Ok(());
        }
        match self.drag {
            Some(Drag::TaskBar { task, start_x, ref mut moved, was_active }) => {
                if (rx - start_x).abs() > 4 {
                    *moved = true;
                }
                // The buttons shown are this desktop's: those two swap places.
                let shown = self.shown_tasks();
                let hit = bar::hit(self.bar_w(), shown.len(), self.pinned_apps.len(), self.tray.apps(), self.desks(false), rx, bar::HEIGHT / 2);
                if let BarPart::Task(target_i) = hit {
                    let at = |f: Window| self.tasks.iter().position(|t| *t == f);
                    if let (true, Some(a), Some(b)) =
                        (target_i != task, shown.get(task).and_then(|&f| at(f)), shown.get(target_i).and_then(|&f| at(f)))
                    {
                        self.tasks.swap(a, b);
                        self.drag = Some(Drag::TaskBar { task: target_i, start_x: rx, moved: true, was_active });
                        self.paint_bar()?;
                    }
                }
            }
            Some(Drag::DesktopSelect { start_x, start_y, ref mut cur_x, ref mut cur_y }) => {
                let old_rx = start_x.min(*cur_x);
                let old_ry = start_y.min(*cur_y);
                let old_rw = (start_x.max(*cur_x) - old_rx).max(1);
                let old_rh = (start_y.max(*cur_y) - old_ry).max(1);
                let old_rb = Rect::new(old_rx, old_ry, old_rw, old_rh);

                *cur_x = rx;
                *cur_y = ry;

                let new_rx = start_x.min(rx);
                let new_ry = start_y.min(ry);
                let new_rw = (start_x.max(rx) - new_rx).max(1);
                let new_rh = (start_y.max(ry) - new_ry).max(1);
                let new_rb = Rect::new(new_rx, new_ry, new_rw, new_rh);

                if old_rb != new_rb {
                    let old_sel = self.desktop.selected_items.clone();
                    self.desktop.update_rubberband(new_rb);

                    let to_paint: Vec<Rect> = self
                        .desktop
                        .items
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| old_sel.contains(i) != self.desktop.selected_items.contains(i))
                        .map(|(_, it)| it.visual_rect())
                        .collect();
                    for r in to_paint {
                        self.paint_desktop_rect(r)?;
                    }

                    for strip in self.border_strips(old_rb) {
                        self.paint_desktop_rect(strip)?;
                    }

                    for strip in self.border_strips(new_rb) {
                        self.paint_desktop_rect(strip)?;
                    }
                }
            }
            Some(Drag::Desktop { item, start, origin, ref mut moved, ref others }) => {
                if !*moved {
                    if (rx - start.0).abs() < 4 && (ry - start.1).abs() < 4 {
                        return Ok(());
                    }
                    *moved = true;
                }
                // Over a window the icons (on the desktop, under it) can't be
                // seen: what's dragged is drawn beside the pointer instead.
                let over_window = self.frame_at(rx, ry).is_some();
                match (&self.drag_icon, over_window) {
                    (Some(d), true) => d.move_to(&self.conn, (rx, ry))?,
                    (None, true) => {
                        if let Some(it) = self.desktop.items.get(item) {
                            let label = if others.is_empty() { it.label.clone() } else { format!("{} items", others.len() + 1) };
                            let thumb = if others.is_empty() { self.desktop.thumbnails.get(&it.id) } else { None };
                            let screen = self.conn.setup().roots[0].clone();
                            // The icon sits in the middle of the item, at the top.
                            let icon_x = origin.0 + (desktop::icon_w() - desktop::icon_size()) / 2;
                            let grab = (start.0 - icon_x, start.1 - (origin.1 + 2));
                            self.drag_icon = Some(ferro_ui::DragIcon::new(&self.conn, &screen, it.icon, thumb, &label, (rx, ry), grab)?);
                        }
                    }
                    (Some(_), false) => {
                        if let Some(d) = self.drag_icon.take() {
                            d.close(&self.conn)?;
                        }
                    }
                    (None, false) => {}
                }
                let (dx, dy) = (rx - start.0, ry - start.1);
                let new_x = origin.0 + dx;
                let new_y = origin.1 + dy;

                let mut dirty = Rect::default();
                if let Some(it) = self.desktop.items.get(item) {
                    dirty = it.visual_rect();
                }
                self.desktop.move_item(item, new_x, new_y, self.screen_w, self.screen_h);
                if let Some(it) = self.desktop.items.get(item) {
                    dirty = dirty.union(&it.visual_rect());
                }
                for &(other, ox, oy) in others {
                    if let Some(it) = self.desktop.items.get(other) {
                        dirty = dirty.union(&it.visual_rect());
                    }
                    self.desktop.move_item(other, new_x + ox, new_y + oy, self.screen_w, self.screen_h);
                    if let Some(it) = self.desktop.items.get(other) {
                        dirty = dirty.union(&it.visual_rect());
                    }
                }

                if dirty.w > 0 && dirty.h > 0 {
                    self.paint_desktop_rect(dirty)?;
                }
            }
            Some(Drag::Move { frame: f, dx, dy }) => {
                let Some(m) = self.windows.get(&f) else { return Ok(()) };
                let w = m.w;
                // Never so far off that the title bar can't be reached.
                let x = (rx - dx).clamp(48 - w, self.screen_w - 48);
                let y = (ry - dy).clamp(0, self.work_h() - frame::TOP);
                self.place_move(f, x, y)?;
            }
            Some(Drag::Resize { frame, sides: (l, t, r, b), start, origin, outline, .. }) => {
                let (dx, dy) = (rx - start.0, ry - start.1);
                let (mut x, mut y, mut w, mut h) = origin;
                let (min_w, min_h) = self.windows.get(&frame).map_or((MIN_W, MIN_H), |m| m.least);
                if r {
                    w = (origin.2 + dx).max(min_w);
                }
                if b {
                    h = (origin.3 + dy).max(min_h);
                }
                if l {
                    w = (origin.2 - dx).max(min_w);
                    x = origin.0 + origin.2 - w;
                }
                if t {
                    h = (origin.3 - dy).max(min_h);
                    y = origin.1 + origin.3 - h;
                }
                self.outline_show(&outline, (x, y, w, h))?;
                if let Some(Drag::Resize { now, .. }) = &mut self.drag {
                    *now = (x, y, w, h);
                }
            }
            None => {
                if ry >= self.work_h() {
                    let hit = bar::hit(
                        self.bar_w(),
                        self.shown_tasks().len(),
                        self.pinned_apps.len(),
                        self.tray.apps(),
                        self.desks(false),
                        rx,
                        ry - self.work_h(),
                    );
                    let new_tip = match hit {
                        BarPart::Desk(i) => {
                            bar::desk_rect(self.bar_w(), self.tray.apps(), self.desks(false), i).map(|r| (format!("Desktop {}", i + 1), r))
                        }
                        BarPart::TrayClock => Some((full_date_text(), bar::tray_clock_rect(self.bar_w()))),
                        BarPart::TrayIcon(0) => Some(("Network: Connected".into(), bar::tray_icon_rect(self.bar_w(), 0))),
                        BarPart::TrayIcon(1) => Some(("Volume".into(), bar::tray_icon_rect(self.bar_w(), 1))),
                        BarPart::TrayMore => bar::apps_more_rect(self.bar_w(), self.tray.apps())
                            .map(|r| ((if self.tray.open { "Show fewer icons" } else { "Show more icons" }).into(), r)),
                        BarPart::TrayRam => {
                            let mut said = match &self.in_use {
                                (None, None) => format!("Memory: {}", tray_text()),
                                (Some(m), None) => format!("{m} is using the microphone"),
                                (None, Some(c)) => format!("{c} is using the camera"),
                                (Some(m), Some(c)) => format!("Microphone: {m}  Camera: {c}"),
                            };
                            if let Some(who) = &self.screen_seen_by {
                                said =
                                    if self.in_use == (None, None) { format!("{who} can see the screen") } else { format!("{said}  Screen: {who}") };
                            }
                            Some((said, bar::tray_ram_rect(self.bar_w())))
                        }
                        _ => self.battery.map(|b| (b.said(), bar::battery_rect(self.screen_w))).filter(|(_, r)| r.contains(rx, ry - self.work_h())),
                    };
                    self.show_tip(new_tip)?;
                } else {
                    self.show_tip(None)?;
                }

                // Only over the desktop itself: near a window's edge the
                // pointer is on its frame, and icons under the window
                // can't be clicked, so they mustn't light up either.
                let new_hover = if e.event == self.desktop_win { self.desktop.hit(rx, ry) } else { None };
                if new_hover != self.desktop.hovered {
                    let old_hover = self.desktop.hovered;
                    self.desktop.hovered = new_hover;
                    let mut dirty = Rect::default();
                    if let Some(idx) = old_hover {
                        if let Some(it) = self.desktop.items.get(idx) {
                            dirty = it.visual_rect();
                        }
                    }
                    if let Some(idx) = new_hover {
                        if let Some(it) = self.desktop.items.get(idx) {
                            dirty = if dirty.w > 0 { dirty.union(&it.visual_rect()) } else { it.visual_rect() };
                        }
                    }
                    if dirty.w > 0 && dirty.h > 0 {
                        self.paint_desktop_rect(dirty)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn toggle_show_desktop(&mut self) -> Res<()> {
        if let Some(minimized) = self.show_desktop_minimized.take() {
            for f in minimized {
                if let Some(m) = self.windows.get(&f) {
                    if m.minimized {
                        self.restore(f)?;
                    }
                }
            }
        } else {
            let mut to_minimize = Vec::new();
            // Back to front, so they come back as they were.
            for &f in &self.order {
                if self.windows.get(&f).is_some_and(|m| !m.minimized && self.here(m.desktop)) {
                    to_minimize.push(f);
                }
            }
            if !to_minimize.is_empty() {
                for &f in &to_minimize {
                    self.minimize(f)?;
                }
                self.show_desktop_minimized = Some(to_minimize);
            }
        }
        Ok(())
    }

    fn button_release(&mut self, e: ButtonReleaseEvent) -> Res<()> {
        let (rx, ry) = (i32::from(e.root_x), i32::from(e.root_y));
        if let Some(ren) = &mut self.desktop.renaming {
            ren.dragging = false;
        }
        let _ = self.conn.ungrab_pointer(CURRENT_TIME);
        self.desktop.hovered = None;

        match self.drag.take() {
            Some(Drag::DesktopSelect { .. }) => {
                if let Some(rb) = self.desktop.rubberband.take() {
                    for strip in self.border_strips(rb) {
                        self.paint_desktop_rect(strip)?;
                    }
                }
                return Ok(());
            }
            Some(Drag::TaskBar { task, moved, was_active, .. }) => {
                if !moved && was_active {
                    if let Some(&f) = self.shown_tasks().get(task) {
                        self.minimize(f)?;
                    }
                }
                self.paint_bar()?;
                return Ok(());
            }
            Some(Drag::Desktop { item, moved, ref others, start, origin }) => {
                if let Some(d) = self.drag_icon.take() {
                    d.close(&self.conn)?;
                }
                if !moved {
                    // Let go on the icon that was already selected: renamed in
                    // a moment, unless a second click makes it a double click.
                    if self.rename_armed.take() == Some(item) {
                        self.rename_soon = Some((item, std::time::Instant::now() + std::time::Duration::from_millis(600)));
                    }
                    return Ok(());
                }
                // Let go over a file manager window: into the folder it shows.
                let folder =
                    self.frame_at(rx, ry).and_then(|f| self.windows.get(&f).map(|m| m.client)).and_then(|c| self.window_folder(c).map(|d| (c, d)));
                if let Some((client, dir)) = folder {
                    let mut idxs: Vec<usize> = others.iter().map(|&(o, _, _)| o).collect();
                    idxs.push(item);
                    let paths: Vec<std::path::PathBuf> = idxs
                        .iter()
                        .filter_map(|&i| self.desktop.items.get(i))
                        .filter_map(|it| match &it.kind {
                            desktop::ItemKind::File(p) | desktop::ItemKind::Folder(p) => Some(p.clone()),
                            desktop::ItemKind::Shortcut { .. } => Some(desktop::desktop_dir().join(&it.id)),
                            _ => None,
                        })
                        .filter(|p| !dir.starts_with(p) && p.parent() != Some(dir.as_path()))
                        .collect();
                    if !paths.is_empty() {
                        // mv: across drives too; -n: never over something there.
                        // Beside the desktop, which mustn't stand still while
                        // a big file is copied to another drive; the folder's
                        // window is told once it's there.
                        let refresh = self.atoms.ferro_refresh;
                        std::thread::spawn(move || {
                            let mut mv = std::process::Command::new("mv");
                            // (Its copying is a program's, not the desktop's.)
                            #[cfg(unix)]
                            // SAFETY: only system calls between fork and exec.
                            unsafe {
                                std::os::unix::process::CommandExt::pre_exec(&mut mv, || {
                                    ferro_ui::steady::as_ordinary();
                                    Ok(())
                                });
                            }
                            let _ = mv.arg("-n").arg("--").args(&paths).arg(&dir).stdin(std::process::Stdio::null()).status();
                            let Ok((conn, _)) = x11rb::connect(None) else { return };
                            let msg = ClientMessageEvent::new(32, client, refresh, [0; 5]);
                            // (Closed meanwhile: nobody to tell.)
                            let _ = conn.send_event(false, client, EventMask::NO_EVENT, msg).map(|sent| sent.check());
                        });
                    }
                    self.desktop.clear_selection();
                    self.desktop.refresh(self.screen_w, self.screen_h);
                    self.paint_full_desktop()?;
                    return Ok(());
                }

                // Let go over another program's window: the files offered to
                // it (XDND), as the File Manager does: a page's "drop a picture
                // here", an editor, a chat. They're never moved. Over a window
                // that takes none, the icons just go back where they were.
                if self.frame_at(rx, ry).is_some() {
                    let mut idxs: Vec<usize> = others.iter().map(|&(o, _, _)| o).collect();
                    idxs.push(item);
                    let paths: Vec<std::path::PathBuf> = idxs
                        .iter()
                        .filter_map(|&i| self.desktop.items.get(i))
                        .filter_map(|it| match &it.kind {
                            desktop::ItemKind::File(p) | desktop::ItemKind::Folder(p) => Some(p.clone()),
                            _ => None,
                        })
                        .collect();
                    if !paths.is_empty() {
                        if let ferro_ui::xdnd::Under::Taker(target, version) = ferro_ui::xdnd::under(&self.conn, self.root, &self.xdnd) {
                            let mut held = Vec::new();
                            ferro_ui::xdnd::drop_files(
                                &self.conn,
                                &self.xdnd,
                                self.desktop_win,
                                (target, version),
                                (rx, ry),
                                e.time,
                                &paths,
                                &mut held,
                            );
                            self.held.extend(held);
                        }
                    }
                    self.desktop.move_item(item, origin.0, origin.1, self.screen_w, self.screen_h);
                    for &(other, ox, oy) in others {
                        self.desktop.move_item(other, origin.0 + ox, origin.1 + oy, self.screen_w, self.screen_h);
                    }
                    self.paint_full_desktop()?;
                    return Ok(());
                }

                // Check if released over Recycle Bin or Folder: what's under
                // the icons being dragged, not those icons themselves.
                let mut moving: Vec<usize> = others.iter().map(|&(o, _, _)| o).collect();
                moving.push(item);
                let hit_target = self.desktop.hit_except(rx, ry, &moving);
                if let Some(target) = hit_target {
                    let is_moving_item = target == item || others.iter().any(|&(o, _, _)| o == target);
                    if !is_moving_item {
                        if let Some(target_item) = self.desktop.items.get(target).cloned() {
                            match target_item.kind {
                                desktop::ItemKind::RecycleBin => {
                                    let mut to_del = vec![item];
                                    for &(o, _, _) in others {
                                        to_del.push(o);
                                    }
                                    to_del.sort_unstable_by(|a, b| b.cmp(a));
                                    to_del.dedup();
                                    for idx in to_del {
                                        self.desktop.delete_item(idx);
                                    }
                                    self.desktop.clear_selection();
                                    self.desktop.refresh(self.screen_w, self.screen_h);
                                    self.paint_full_desktop()?;
                                    self.keep_bin_current()?;
                                    return Ok(());
                                }
                                desktop::ItemKind::Folder(ref dest_dir) => {
                                    let mut to_move = vec![item];
                                    for &(o, _, _) in others {
                                        to_move.push(o);
                                    }
                                    to_move.sort_unstable_by(|a, b| b.cmp(a));
                                    to_move.dedup();
                                    for idx in to_move {
                                        if let Some(it) = self.desktop.items.get(idx) {
                                            match &it.kind {
                                                desktop::ItemKind::File(p) | desktop::ItemKind::Folder(p) => {
                                                    if !dest_dir.starts_with(p) && dest_dir != p {
                                                        let target_file = dest_dir.join(p.file_name().unwrap_or_default());
                                                        let _ = std::fs::rename(p, target_file);
                                                    }
                                                }
                                                desktop::ItemKind::Shortcut { .. } => {
                                                    let desk_file = desktop::desktop_dir().join(&it.id);
                                                    let _ = std::fs::rename(&desk_file, dest_dir.join(&it.id));
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                    self.desktop.clear_selection();
                                    self.desktop.refresh(self.screen_w, self.screen_h);
                                    self.paint_full_desktop()?;
                                    return Ok(());
                                }
                                _ => {}
                            }
                        }
                    }
                }

                let (dx, dy) = (rx - start.0, ry - start.1);
                let new_x = origin.0 + dx;
                let new_y = origin.1 + dy;
                self.desktop.move_item(item, new_x, new_y, self.screen_w, self.screen_h);
                for &(other, ox, oy) in others {
                    self.desktop.move_item(other, new_x + ox, new_y + oy, self.screen_w, self.screen_h);
                }
                self.desktop.finish_move_group(item, others, self.screen_w, self.screen_h);
                self.paint_full_desktop()?;
                return Ok(());
            }
            Some(Drag::Move { frame: f, .. }) => {
                if ry <= 2 {
                    // Dragged to top edge -> Snap to Maximize
                    if let Some(m) = self.windows.get_mut(&f) {
                        if !m.maximized && !m.fullscreen {
                            m.maximized = true;
                            m.restore = Some((m.x, m.y, m.w, m.h));
                            let (w, h) = (self.screen_w, self.work_h());
                            self.place(f, 0, 0, w, h)?;
                            self.paint(f, None)?;
                        }
                    }
                } else if rx <= 2 {
                    // Dragged to left edge -> Snap to Left Half (50%)
                    if let Some(m) = self.windows.get_mut(&f) {
                        if !m.fullscreen {
                            if m.restore.is_none() {
                                m.restore = Some((m.x, m.y, m.w, m.h));
                            }
                            m.maximized = false;
                            let half_w = self.screen_w / 2;
                            let h = self.work_h();
                            self.place(f, 0, 0, half_w, h)?;
                            self.paint(f, None)?;
                        }
                    }
                } else if rx >= self.screen_w - 3 {
                    // Dragged to right edge -> Snap to Right Half (50%)
                    if let Some(m) = self.windows.get_mut(&f) {
                        if !m.fullscreen {
                            if m.restore.is_none() {
                                m.restore = Some((m.x, m.y, m.w, m.h));
                            }
                            m.maximized = false;
                            let half_w = self.screen_w / 2;
                            let rem_w = self.screen_w - half_w;
                            let h = self.work_h();
                            self.place(f, half_w, 0, rem_w, h)?;
                            self.paint(f, None)?;
                        }
                    }
                } else if let Some(m) = self.windows.get(&f) {
                    if !m.maximized && !m.fullscreen {
                        self.place(f, m.x, m.y, m.w, m.h)?;
                    }
                }
                if let Some(m) = self.windows.get(&f) {
                    if !m.is_dialog && !m.maximized && !m.fullscreen {
                        self.window_store.set(&m.class, m.x, m.y, m.w, m.h);
                    }
                }
                return Ok(());
            }
            Some(Drag::Resize { frame: f, now: (x, y, w, h), outline, origin, .. }) => {
                for o in outline {
                    self.conn.destroy_window(o)?;
                }
                if (x, y, w, h) != origin {
                    self.place(f, x, y, w, h)?;
                }
                if let Some(m) = self.windows.get(&f) {
                    if !m.is_dialog && !m.maximized && !m.fullscreen {
                        self.window_store.set(&m.class, m.x, m.y, m.w, m.h);
                    }
                }
                return Ok(());
            }
            None => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod fit_tests {
    use super::fit_rect;

    #[test]
    fn dialogs_come_after_their_windows() {
        // Frames 1.., their programs' windows 11...
        let links = [(1, 11, None), (4, 14, Some(13)), (3, 13, Some(11)), (2, 12, Some(11)), (5, 15, None)];
        assert_eq!(super::family(&links, 1), [3, 4, 2]);
        assert_eq!(super::family(&links, 3), [4]);
        assert!(super::family(&links, 5).is_empty());
        // Two that claim each other, and one that claims itself.
        assert_eq!(super::family(&[(1, 11, Some(12)), (2, 12, Some(11))], 1), [2]);
        assert!(super::family(&[(1, 11, Some(11))], 1).is_empty());
    }

    #[test]
    fn windows_fit_above_the_taskbar() {
        // A 1200x900 window on a 1366x768 screen (728 above the taskbar).
        assert_eq!(fit_rect(86, 2, 1206, 906, 1366, 728), (86, 0, 1206, 728));
        // Pushed back in from the right and bottom before being shrunk.
        assert_eq!(fit_rect(900, 600, 600, 400, 1366, 728), (766, 328, 600, 400));
        // Small windows stay put.
        assert_eq!(fit_rect(32, 32, 400, 300, 1366, 728), (32, 32, 400, 300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_recording() {
        assert!(is_recording_device("/dev/snd/pcmC0D6c"));
        assert!(!is_recording_device("/dev/snd/pcmC0D0p"), "playing");
        assert!(!is_recording_device("/dev/snd/controlC0"));
        assert!(!is_recording_device("/dev/video0"));
        let n = |l: &[&str]| names(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(n(&[]), None);
        assert_eq!(n(&["arecord"]).as_deref(), Some("arecord"));
        assert_eq!(n(&["arecord", "sprig"]).as_deref(), Some("arecord and sprig"));
        assert_eq!(n(&["arecord", "sprig", "wisp", "mpv"]).as_deref(), Some("arecord, sprig and 2 more"));
    }

    #[test]
    fn shortcuts_ignore_the_lock_keys() {
        assert_eq!(shortcut(CONTROL | SHIFT, KEY_ESCAPE), Some(Shortcut::TaskManager));
        assert_eq!(shortcut(CONTROL | SHIFT | NUM_LOCK | CAPS_LOCK, KEY_ESCAPE), Some(Shortcut::TaskManager));
        assert_eq!(shortcut(CONTROL, KEY_ESCAPE), Some(Shortcut::StartMenu));
        assert_eq!(shortcut(ALT | NUM_LOCK, KEY_F4), Some(Shortcut::CloseWindow));
        assert_eq!(shortcut(0, KEY_SUPER_L), Some(Shortcut::StartMenu));
        assert_eq!(shortcut(NUM_LOCK, KEY_SUPER_R), Some(Shortcut::StartMenu));
        assert_eq!(shortcut(0, KEY_PRINT), Some(Shortcut::Snip));
        assert_eq!(shortcut(SUPER | SHIFT, KEY_S), Some(Shortcut::Snip));
        assert_eq!(shortcut(SUPER, KEY_E), Some(Shortcut::Files));
        assert_eq!(shortcut(SUPER | CAPS_LOCK, KEY_D), Some(Shortcut::ShowDesktop));
        // Escape or F4 by themselves belong to the program.
        assert_eq!(shortcut(CONTROL | ALT, KEY_END), Some(Shortcut::Panic));
        assert_eq!(shortcut(CONTROL, KEY_END), None);
        assert_eq!(shortcut(0, KEY_ESCAPE), None);
        assert_eq!(shortcut(0, KEY_F4), None);
        assert_eq!(shortcut(ALT | CONTROL, KEY_F4), None);
        // The desktops' keys aren't Windows+arrow's (the halves of the screen).
        assert_eq!(shortcut(CONTROL | SUPER, KEY_RIGHT), Some(Shortcut::Desktop(true)));
        assert_eq!(shortcut(CONTROL | SUPER | NUM_LOCK, KEY_LEFT), Some(Shortcut::Desktop(false)));
        assert_eq!(shortcut(CONTROL | SUPER | SHIFT, KEY_RIGHT), Some(Shortcut::TakeToDesktop(true)));
        assert_eq!(shortcut(SUPER, KEY_RIGHT), Some(Shortcut::Snap(Snap::Right)));
        assert_eq!(shortcut(CONTROL | SUPER, KEY_D), Some(Shortcut::NewDesktop));
        assert_eq!(shortcut(SUPER, KEY_D), Some(Shortcut::ShowDesktop));
        assert_eq!(shortcut(CONTROL | SUPER, KEY_F4), Some(Shortcut::CloseDesktop));
    }

    #[test]
    fn clock_reads_like_windows_95() {
        assert_eq!(clock_format(0, 5), "12:05 AM");
        assert_eq!(clock_format(9, 30), "9:30 AM");
        assert_eq!(clock_format(12, 0), "12:00 PM");
        assert_eq!(clock_format(22, 14), "10:14 PM");
    }

    #[test]
    fn context_menu_items_display_toggles_and_submenus() {
        let menu = Menu {
            window: 0,
            x: 0,
            y: 0,
            choices: vec![
                Choice::Submenu(SubmenuKind::View),
                Choice::Submenu(SubmenuKind::SortBy),
                Choice::RefreshDesktop,
                Choice::ToggleAutoArrange(true),
                Choice::ToggleAlignToGrid(false),
            ],
            hover: None,
            with_band: false,
            width: 180,
            layout: bar::MenuLayout::default(),
            kind: None,
        };
        let items = menu.items();
        assert_eq!(items.len(), 5);
        match &items[0] {
            Item::Entry(e) => {
                assert_eq!(e.label, "View");
                assert!(e.submenu);
            }
            _ => panic!("Expected Entry for View"),
        }
        match &items[3] {
            Item::Entry(e) => assert_eq!(e.label, "[v] Auto arrange icons"),
            _ => panic!("Expected Entry for ToggleAutoArrange"),
        }
        match &items[4] {
            Item::Entry(e) => assert_eq!(e.label, "[  ] Align icons to grid"),
            _ => panic!("Expected Entry for ToggleAlignToGrid"),
        }
    }
}

/// A Start menu program that runs in a terminal (`Terminal=true`): in the
/// Command Prompt's window, its command line run by sh as written.
fn in_terminal(exec: &str) -> String {
    format!("ferro-terminal -e sh -c {}", ferro_associations::shell_quote(exec))
}
