//! ferro-files: FerroOS Heavy's file manager. A folder as Windows 95 showed
//! it (the `view` module draws it with ferro-gfx), with paths the Windows
//! way: `C:\Users\you\Documents`, whatever Linux calls the place.
//!
//! Click to select, double-click (or Enter) to open, Up (or Backspace) for
//! the folder above, the wheel to scroll. Opening a folder goes into it;
//! opening a program starts it; an archive is unpacked beside itself; any
//! other file opens in its program. Right-click, or the keys Windows has
//! (Ctrl+C, Ctrl+X, Ctrl+V, Delete, F2, F5, the arrows), copy, move,
//! rename and delete; the slow ones run aside, so the window never hangs.
//!
//! Like ferro-wm it speaks the X11 protocol itself: one static binary.

mod added;
#[cfg(unix)]
mod bus;
mod drives;
mod ops;
mod search;
mod shared;
mod view;

use ferro_gfx::{Rect, Surface};
use ferro_path::DriveTable;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use view::{ContextMenu, Entry, Hit, MenuAction, Prompt};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Two clicks this close together (ms) are a double-click.
const DOUBLE_CLICK_MS: u32 = 650;
/// Key codes on the standard PC keyboard map every X server here uses.
const KEY_BACKSPACE: u8 = 22;
const KEY_RETURN: u8 = 36;
const KEY_KP_ENTER: u8 = 104;
const KEY_ESCAPE: u8 = 9;
const KEY_DELETE: u8 = 119;
const KEY_F2: u8 = 68;
const KEY_F5: u8 = 71;
const KEY_UP: u8 = 111;
const KEY_DOWN: u8 = 116;
const KEY_LEFT: u8 = 113;
const KEY_RIGHT: u8 = 114;
const KEY_C: u8 = 54;
const KEY_X: u8 = 53;
const KEY_V: u8 = 55;
const KEY_A: u8 = 38;
const KEY_L: u8 = 46;
const KEY_D: u8 = 40;
const KEY_F: u8 = 41;

fn files_config_path() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".config").join("ferro").join("files.conf")
    } else {
        PathBuf::from("/etc/ferro/files.conf")
    }
}

fn load_setting(key: &str) -> Option<String> {
    setting_in(&std::fs::read_to_string(files_config_path()).ok()?, key)
}

/// The value of `key` in the settings file's text.
fn setting_in(content: &str, key: &str) -> Option<String> {
    content.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_owned())
}

/// A yes/no setting: off unless it says true (or 1).
fn flag_in(content: &str, key: &str) -> bool {
    setting_in(content, key).is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

fn load_show_hidden() -> bool {
    load_setting("show_hidden").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

/// Whether the right-click menu offers Add to CBZ (off unless turned on).
fn load_cbz_menu() -> bool {
    std::fs::read_to_string(files_config_path()).is_ok_and(|c| flag_in(&c, "cbz_menu"))
}

fn load_icon_size() -> usize {
    load_setting("icon_size").and_then(|v| v.parse().ok()).unwrap_or(1)
}

/// The order last chosen: a column and whether going up (Name, A to Z, if none).
fn load_sort() -> (view::Col, bool) {
    let col = load_setting("sort").and_then(|v| view::Col::from_key(&v)).unwrap_or(view::Col::Name);
    let up = load_setting("sort_up").map_or(col.starts_up(), |v| !(v.eq_ignore_ascii_case("false") || v == "0"));
    (col, up)
}

fn save_settings(show_hidden: bool, icon_size: usize, sort: (view::Col, bool), cbz_menu: bool) {
    let path = files_config_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, settings_text(show_hidden, icon_size, sort, cbz_menu));
}

/// What files.conf says.
fn settings_text(show_hidden: bool, icon_size: usize, sort: (view::Col, bool), cbz_menu: bool) -> String {
    let (col, up) = sort;
    format!(
        "# FerroOS File Explorer Settings\nshow_hidden = {show_hidden}\nicon_size = {icon_size}\nsort = {}\nsort_up = {up}\ncbz_menu = {cbz_menu}\n",
        col.key()
    )
}

/// What's in `dir`: folders first, then by name; hidden files included if `show_hidden` is set.
fn list(dir: &Path, drives: &DriveTable, show_hidden: bool) -> Vec<Entry> {
    let dir_text = dir.to_string_lossy();
    let mut out: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let real = e.file_name().to_string_lossy().into_owned();
            if !show_hidden && real.starts_with('.') {
                return None;
            }
            // Followed through a link; where that can't be looked at just
            // now (a folder on another PC, slow to answer), what the
            // folder's own list says it is.
            let is_dir = match std::fs::metadata(e.path()) {
                Ok(m) => m.is_dir(),
                Err(_) => e.file_type().is_ok_and(|t| t.is_dir()),
            };
            let meta = e.metadata().ok();
            let size = if is_dir { 0 } else { meta.as_ref().map_or(0, |m| m.len()) };
            let modified =
                meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            // A folder you can't open wears a padlock: a restricted one
            // (Properties > Restricted), or root's or another user's.
            let icon = (is_dir && ferro_restrict::is_locked(&e.path())).then_some(ferro_gfx::icons::FOLDER_LOCKED);
            Some(Entry { name: drives.shown_name(&dir_text, &real).to_owned(), real, is_dir, icon, size, modified })
        })
        .collect();
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Starts a program, detached from the file manager.
fn launch(program: &str, args: &[&str]) {
    launch_in_dir(program, args, None);
}

/// Where cut and copied files are kept between File Explorer windows: the
/// session's own folder, else one in the home folder. Never a folder every
/// account shares (/tmp), where another could have made it first.
fn clipboard_file() -> PathBuf {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|r| !r.is_empty()) {
        return PathBuf::from(runtime).join("ferro-files.clipboard");
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map_or_else(|| PathBuf::from("/nonexistent"), PathBuf::from);
    let dir = home.join(".cache").join("ferro");
    let _ = std::fs::create_dir_all(&dir);
    dir.join("files.clipboard")
}

fn launch_in_dir(program: &str, args: &[&str], cwd: Option<&Path>) {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args).stdin(std::process::Stdio::null());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    match cmd.spawn() {
        // Waited for aside, so it isn't left a zombie when it ends.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("ferro-files: {program}: {e}"),
    }
}

/// What a prompt is asking about.
#[derive(Clone, Debug)]
enum Asking {
    Delete(PathBuf),
    DeleteMulti(Vec<PathBuf>),
    /// Delete, with some or all of these on a removable drive: those can't
    /// go to the Recycle Bin, so they're deleted for good (written over).
    OffDrive(Vec<PathBuf>),
    #[allow(dead_code)]
    Rename(PathBuf),
    /// A folder added to the side: the name it's to have there.
    PlaceRename(PathBuf),
    /// A drive's new name (typed), or Format: erasing it, then its name.
    DriveRename(drives::Erasable),
    DriveFormat(drives::Erasable),
    /// Find: what to look for, typed in the box.
    Find,
    /// Only telling: OK puts it away.
    Nothing,
}

fn is_program(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    // Shortcuts are run (or not) by what they say; and only programs put
    // here on purpose are started, never just anything with the
    // executable bit, as every file on a USB stick has. Nor is a picture or
    // a .exe that merely has the bit (files copied off NTFS or out of a zip
    // often do): only a Linux program runs as itself. A marked script runs
    // in a Command Prompt window (ferro_associations::runnable_script).
    !ext.eq_ignore_ascii_case("desktop") && ferro_associations::trusted_launcher(path) && is_elf(path)
}

/// A Linux program (ELF), by its first bytes.
fn is_elf(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let n = f.read(&mut head).unwrap_or(0);
    head[..n].starts_with(b"\x7fELF")
}

fn find_ferro_dir(conn: &RustConnection, win: x11rb::protocol::xproto::Window, atom_dir: Atom) -> Option<(x11rb::protocol::xproto::Window, PathBuf)> {
    if let Ok(cookie) = conn.get_property(false, win, atom_dir, AtomEnum::ANY, 0, 1024) {
        if let Ok(reply) = cookie.reply() {
            if !reply.value.is_empty() {
                if let Ok(s) = std::str::from_utf8(&reply.value) {
                    if s != "My Computer" {
                        let p = PathBuf::from(s);
                        if p.is_dir() {
                            return Some((win, p));
                        }
                    }
                }
            }
        }
    }
    if let Ok(cookie) = conn.query_tree(win) {
        if let Ok(tree) = cookie.reply() {
            for child in tree.children {
                if let Some(res) = find_ferro_dir(conn, child, atom_dir) {
                    return Some(res);
                }
            }
        }
    }
    None
}

use ferro_associations::thumbs::{IMAGE_EXTS, VIDEO_EXTS};

/// Send To's places, in its order: Documents, then the drives plugged in
/// (USB sticks, other disks, phones), each as "Label (E:)".
fn send_to_places() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let docs = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Documents");
    if docs.is_dir() {
        out.push(("Documents".to_owned(), docs));
    }
    for d in drives::detect_drives().into_iter().filter(|d| d.letter != 'C') {
        out.push((format!("{} ({}:)", d.label, d.letter), d.path));
    }
    out.truncate(usize::from(u8::MAX));
    out
}

/// A menu label that lives on (menus hold `&'static str`): each different
/// one is kept once, so a drive's name isn't kept again each time.
fn lasting(label: String) -> &'static str {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static KEPT: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = kept.get_or_insert_with(HashSet::new);
    if let Some(&k) = kept.get(label.as_str()) {
        return k;
    }
    let k: &'static str = Box::leak(label.into_boxed_str());
    kept.insert(k);
    k
}

/// The places down the left, as Windows' navigation pane has them (without
/// Quick Access): My Computer, the home folders that are there, the drives
/// plugged in, and the Recycle Bin.
fn places() -> Vec<view::Place> {
    use ferro_gfx::icons;
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut out = vec![view::Place { label: "My Computer".into(), path: PathBuf::from("My Computer"), icon: icons::COMPUTER }];
    for name in ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"] {
        let path = home.join(name);
        if path.is_dir() {
            out.push(view::Place { label: name.into(), path, icon: icons::FOLDER });
        }
    }
    // Folders added to the side (Add to the side), while they're there.
    for a in added::load() {
        if a.path.is_dir() && !out.iter().any(|p| p.path == a.path) {
            out.push(view::Place { label: a.label, path: a.path, icon: icons::FOLDER });
        }
    }
    // The drives My Computer has (but C:, which is there already): USB
    // sticks, other disks wherever they're mounted, VeraCrypt volumes,
    // network shares.
    for d in drives::detect_drives().into_iter().filter(|d| d.letter != 'C') {
        out.push(view::Place { label: side_label(&d.label, d.letter), path: d.path, icon: d.icon });
    }
    out.push(view::Place { label: "Recycle Bin".into(), path: home.join(".local/share/Trash"), icon: icons::RECYCLE });
    out
}

/// A drive as the places down the left show it: its letter first, where
/// the eye finds it ("D: server").
fn side_label(label: &str, letter: char) -> String {
    format!("{letter}: {}", without_size(label))
}

/// A drive's name without the size My Computer adds ("server 931.5G" is
/// "server"): the places down the left are narrow.
fn without_size(label: &str) -> &str {
    match label.rsplit_once(' ') {
        Some((name, size))
            if size.len() > 1
                && size.ends_with(['B', 'K', 'M', 'G', 'T', 'P'])
                && size[..size.len() - 1].chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') =>
        {
            name
        }
        _ => label,
    }
}

/// The desktop's Recycle Bin icon, as the window manager publishes it on
/// the root window: x, y, width, height.
/// The desktop folder icon at (x, y), as the desktop lists them on the
/// root (`_FERRO_DESKTOP_FOLDERS`: "x y w h path" a line).
fn desktop_folder_at(conn: &RustConnection, root: u32, atom: Atom, x: i32, y: i32) -> Option<PathBuf> {
    let reply = conn.get_property(false, root, atom, AtomEnum::ANY, 0, 1 << 16).ok()?.reply().ok()?;
    folder_at(&String::from_utf8_lossy(&reply.value), x, y)
}

fn folder_at(list: &str, x: i32, y: i32) -> Option<PathBuf> {
    list.lines().find_map(|line| {
        let mut f = line.splitn(5, ' ');
        let mut n = || f.next()?.parse::<i32>().ok();
        let (rx, ry, rw, rh) = (n()?, n()?, n()?, n()?);
        let path = PathBuf::from(f.next()?);
        ((rx..rx + rw).contains(&x) && (ry..ry + rh).contains(&y) && path.is_dir()).then_some(path)
    })
}

/// The folder at (x, y) in another file manager window `win` (root
/// coordinates), as it lists them (`_FERRO_FOLDERS`, the same lines as the
/// desktop's, in its own coordinates).
fn window_folder_at(conn: &RustConnection, root: u32, win: u32, atom: Atom, x: i32, y: i32) -> Option<PathBuf> {
    let at = conn.translate_coordinates(root, win, x as i16, y as i16).ok()?.reply().ok()?;
    let reply = conn.get_property(false, win, atom, AtomEnum::ANY, 0, 1 << 16).ok()?.reply().ok()?;
    folder_at(&String::from_utf8_lossy(&reply.value), i32::from(at.dst_x), i32::from(at.dst_y))
}

fn recycle_bin_rect(conn: &RustConnection, root: u32, atom: Atom) -> Option<(i32, i32, i32, i32)> {
    let reply = conn.get_property(false, root, atom, AtomEnum::CARDINAL, 0, 4).ok()?.reply().ok()?;
    let v: Vec<u32> = reply.value32()?.collect();
    (v.len() == 4).then(|| (v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32))
}

struct Window {
    conn: RustConnection,
    win: u32,
    root: u32,
    gc: u32,
    depth: u8,
    net_wm_name: Atom,
    utf8_string: Atom,
    ferro_current_dir: Atom,
    ferro_refresh: Atom,
    /// Where the desktop's Recycle Bin icon is (`_FERRO_RECYCLE_BIN` on the root).
    ferro_recycle_bin: Atom,
    /// Where the desktop's folder icons are (`_FERRO_DESKTOP_FOLDERS` on the root).
    ferro_desktop_folders: Atom,
    /// For handing files to other programs' windows (drag and drop).
    xdnd: ferro_ui::xdnd::Atoms,
    /// Tells the desktop where files dropped on it go (where they were let go).
    ferro_place: Atom,
    screen: Screen,
    /// What's being dragged, drawn beside the pointer over everything.
    drag_icon: Option<ferro_ui::DragIcon>,
    w: i32,
    h: i32,
    drives: DriveTable,
    detected_drives: Vec<drives::DetectedDrive>,
    is_my_computer: bool,
    dir: PathBuf,
    entries: Vec<Entry>,
    selected: Option<usize>,
    selected_set: std::collections::HashSet<usize>,
    rubberband: Option<(i32, i32, i32, i32)>,
    /// The scroll when the box was started (its start moves with the icons).
    rubber_scroll: usize,
    renaming: Option<(usize, ferro_ui::TextEdit)>,
    /// The places down the left: My Computer, the home folders, the drives
    /// plugged in, the Recycle Bin.
    places: Vec<view::Place>,
    /// The address being typed, after a click on it (or Ctrl+L).
    address: Option<ferro_ui::TextEdit>,
    /// The mouse held down in the name being typed: it selects as it moves.
    rename_drag: bool,
    /// A click on the one item already selected: if it's let go without a
    /// drag, and no second click follows (opening it), its name is typed.
    rename_armed: Option<usize>,
    /// What the entries are in order of (Name first), and whether going up.
    sort: (view::Col, bool),
    rename_soon: Option<(usize, std::time::Instant)>,
    show_hidden: bool,
    /// Add to CBZ in the right-click menu (View: off unless turned on).
    cbz_menu: bool,
    scroll: usize,
    /// The last click: when, and on which entry.
    last_click: (u32, Option<usize>),
    menu: Option<ContextMenu>,
    thumbnails: std::collections::HashMap<String, ferro_gfx::DecodedImage>,
    /// The folder `thumbnails` are for, what's been asked for there, and
    /// which round of asking is current (older rounds' work is dropped).
    thumbs_dir: PathBuf,
    thumbs_asked: std::collections::HashSet<String>,
    thumbs_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    thumbs_tx: Sender<(u64, String, ferro_gfx::DecodedImage)>,
    thumbs_rx: Receiver<(u64, String, ferro_gfx::DecodedImage)>,
    keymap: ferro_ui::Keymap,
    /// What Copy or Cut put by: the path, and whether it was cut.
    clipboard: Option<(PathBuf, bool)>,
    drag_start: Option<(usize, i32, i32)>,
    dragging: Option<usize>,
    drag_pos: Option<(i32, i32)>,
    drag_target: Option<usize>,
    /// The place down the left a drag would drop into.
    drag_place: Option<usize>,
    /// Where this window's folders are, for drops from other windows
    /// (`_FERRO_FOLDERS`), as last published.
    ferro_folders: Atom,
    folders_published: std::cell::RefCell<String>,
    drag_scroll: Option<(i32, usize)>,
    /// Something changed that the next quiet moment draws (see the loop).
    want_paint: bool,
    /// Only this part changed (a menu's highlight, a name being selected
    /// in): the next quiet moment sends just it to the screen.
    dirty: Option<Rect>,
    /// The last thing done, or what went wrong, for the status bar.
    status: String,
    /// The message above, and the selection there was when it was first
    /// shown: once something else is selected, the status bar goes back to
    /// telling about that (what's selected) instead of the last action.
    status_shown: std::cell::RefCell<(String, Option<usize>, usize)>,
    prompt: Option<(Prompt, Asking)>,
    /// The place down the left that was right-clicked, and if it's a drive
    /// that may be formatted and renamed, that drive.
    side_menu: Option<(PathBuf, String, Option<drives::Erasable>)>,
    /// The work running aside reports here, then wakes the window by
    /// writing a byte to this pipe.
    wake: i32,
    report: Sender<Result<String, String>>,
    reports: Receiver<Result<String, String>>,
    busy: usize,
    /// A folder on a phone is opened aside (see `open_aside`): what it
    /// holds arrives here, for the round of opening it was (`listing_gen`).
    listing_tx: Sender<Listing>,
    listing_rx: Receiver<Listing>,
    listing_gen: u64,
    /// Find's results are shown (not what's in the folder): what was
    /// looked for. The folder is still `dir`, where it looked.
    search: Option<String>,
    /// Which Find is current: one still looking stops once it isn't.
    search_gen: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// What was last looked for, to start the box with.
    last_find: String,
    /// The tags of the one file selected, for the status bar: the file,
    /// as it was (changed, size), and its tags. Only in memory.
    sel_tags: std::cell::RefCell<TagsSeen>,
}

/// A file's tags as last read: the file, when it was changed, its size, its tags.
type TagsSeen = Option<(PathBuf, std::time::SystemTime, u64, Vec<String>)>;

/// A folder opened aside: the round, the folder, and what's in it (or why not).
type Listing = (u64, PathBuf, Result<Vec<Entry>, String>);

/// How long a phone gets to say what's in a folder: a few thousand photos
/// take a while over USB, one that's stopped answering never does.
const PHONE_WAIT: std::time::Duration = std::time::Duration::from_secs(45);

impl Window {
    fn get_clipboard(&self) -> Option<(Vec<PathBuf>, bool)> {
        if let Ok(content) = std::fs::read_to_string(clipboard_file()) {
            let mut lines = content.lines().map(str::trim).filter(|l| !l.is_empty());
            if let Some(first) = lines.next() {
                if let Some((action, path_str)) = first.split_once(':') {
                    let cut = action.trim() == "CUT";
                    let path = PathBuf::from(path_str.trim());
                    if path.exists() {
                        return Some((vec![path], cut));
                    }
                }
                let cut = first.eq_ignore_ascii_case("CUT");
                let mut paths = Vec::new();
                for line in lines {
                    let p = PathBuf::from(line);
                    if p.exists() {
                        paths.push(p);
                    }
                }
                if !paths.is_empty() {
                    return Some((paths, cut));
                }
            }
        }
        self.clipboard.as_ref().map(|(p, c)| (vec![p.clone()], *c))
    }

    fn set_clipboard(&mut self, paths: Vec<PathBuf>, cut: bool) {
        if let Some(first) = paths.first() {
            self.clipboard = Some((first.clone(), cut));
        }
        let mode = if cut { "CUT" } else { "COPY" };
        let mut content = format!("{mode}\n");
        for p in &paths {
            content.push_str(&p.to_string_lossy());
            content.push('\n');
        }
        let _ = std::fs::write(clipboard_file(), content);
    }

    fn clear_clipboard(&mut self) {
        self.clipboard = None;
        let _ = std::fs::remove_file(clipboard_file());
    }

    /// "Shortcut to NAME" on the desktop for each of `targets` (a number
    /// after it where that name is taken), and the desktop told.
    fn shortcuts_on_desktop(&mut self, targets: &[PathBuf]) {
        #[cfg(unix)]
        {
            let desktop = std::env::var("HOME").map_or_else(|_| PathBuf::from("/home/ferro/Desktop"), |h| PathBuf::from(h).join("Desktop"));
            let _ = std::fs::create_dir_all(&desktop);
            let mut last = String::new();
            for target in targets {
                let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let mut base_name = format!("Shortcut to {name}");
                let mut dest = desktop.join(&base_name);
                let mut count = 2;
                while std::fs::symlink_metadata(&dest).is_ok() {
                    base_name = format!("Shortcut to {name} ({count})");
                    dest = desktop.join(&base_name);
                    count += 1;
                }
                if std::os::unix::fs::symlink(target, &dest).is_ok() {
                    last = base_name;
                }
            }
            let msg = ClientMessageEvent::new(32, self.root, self.ferro_refresh, [0; 5]);
            let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT, msg);
            self.status = match targets.len() {
                0 => String::new(),
                1 => format!("Created shortcut on Desktop: {last}"),
                n => format!("Created {n} shortcuts on Desktop"),
            };
        }
        #[cfg(not(unix))]
        let _ = targets;
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        if !self.selected_set.is_empty() {
            let mut paths: Vec<PathBuf> = self.selected_set.iter().filter_map(|&i| self.entries.get(i).map(|e| self.dir.join(&e.real))).collect();
            paths.sort();
            paths
        } else if let Some(i) = self.selected {
            self.entries.get(i).map(|e| vec![self.dir.join(&e.real)]).unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    /// The folder as people read it.
    fn shown_path(&self) -> String {
        if self.is_my_computer {
            "My Computer".to_string()
        } else {
            self.drives.to_windows(&self.dir.to_string_lossy()).unwrap_or_else(|| self.dir.to_string_lossy().into_owned())
        }
    }

    fn go_computer(&mut self) -> Res<()> {
        self.listing_gen += 1;
        self.stop_find();
        view::set_icon_size(load_icon_size());
        let (drives, detected) = drives::system_drives_with_detected();
        self.drives = drives;
        self.detected_drives = detected.clone();
        self.is_my_computer = true;
        self.dir = PathBuf::from("My Computer");
        self.selected = None;
        self.selected_set.clear();
        self.scroll = 0;
        self.menu = None;
        self.prompt = None;
        // Back in a folder later, its thumbnails are made afresh.
        self.thumbs_dir = PathBuf::new();

        self.entries = detected
            .into_iter()
            .map(|d| Entry {
                name: format!("{} ({}:)", d.label, d.letter),
                real: d.path.to_string_lossy().into_owned(),
                is_dir: true,
                icon: Some(d.icon),
                size: 0,
                modified: 0,
            })
            .collect();

        let title = "My Computer";
        self.conn.change_property8(PropMode::REPLACE, self.win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        self.conn.change_property8(PropMode::REPLACE, self.win, self.net_wm_name, self.utf8_string, title.as_bytes())?;
        self.conn.change_property8(PropMode::REPLACE, self.win, self.ferro_current_dir, self.utf8_string, b"My Computer")?;
        self.paint()
    }

    fn go(&mut self, dir: PathBuf) -> Res<()> {
        // A phone folder still being opened isn't shown once somewhere
        // else is asked for; nor what a Find was still finding.
        self.listing_gen += 1;
        self.stop_find();
        // Drives come and go: the places as they are now.
        self.places = places();
        if dir == Path::new("My Computer") || dir.to_string_lossy() == "My Computer" {
            return self.go_computer();
        }
        // A phone answers a request at a time, and one that's stopped
        // answering never does: its folders are read aside.
        if drives::on_phone(&dir) {
            return self.open_aside(dir);
        }
        self.is_my_computer = false;
        if let Err(e) = std::fs::read_dir(&dir) {
            if ferro_restrict::is_restricted(&dir) {
                let name = dir.file_name().map_or_else(|| dir.to_string_lossy(), |n| n.to_string_lossy());
                return self.tell(format!("'{name}' is restricted. Untick Restricted in its Properties to open it."));
            }
            return self.tell(ops::explain("open", &dir.to_string_lossy(), &e));
        }
        let entries = list(&dir, &self.drives, self.show_hidden);
        self.show(dir, entries)
    }

    /// Reads `dir` on its own thread, the window going on meanwhile; what's
    /// there is shown when it comes (`finished`). One that takes longer
    /// than `PHONE_WAIT` is said not to be answering.
    fn open_aside(&mut self, dir: PathBuf) -> Res<()> {
        let gen = self.listing_gen;
        if dir != self.dir {
            let name = dir.file_name().map_or_else(|| dir.to_string_lossy(), |n| n.to_string_lossy()).into_owned();
            self.status = format!("Opening '{name}'...");
        }
        let (tx, wake, drives, hidden) = (self.listing_tx.clone(), self.wake, self.drives.clone(), self.show_hidden);
        std::thread::spawn(move || {
            let (got, read) = channel();
            let at = dir.clone();
            // A phone that's stopped answering keeps this one waiting for
            // good; it's left to it, and the window told.
            std::thread::spawn(move || {
                let said = match std::fs::read_dir(&at) {
                    Ok(_) => Ok(list(&at, &drives, hidden)),
                    Err(e) => Err(ops::explain("open", &at.to_string_lossy(), &e)),
                };
                let _ = got.send(said);
            });
            let said = read.recv_timeout(PHONE_WAIT).unwrap_or_else(|_| {
                Err("The phone isn't answering. Unplug it and plug it in again, then on the phone choose USB: File transfer.".into())
            });
            let _ = tx.send((gen, dir, said));
            #[cfg(unix)]
            // SAFETY: writes one byte from a live buffer to our own pipe.
            unsafe {
                libc::write(wake, [1u8].as_ptr().cast(), 1);
            }
            #[cfg(not(unix))]
            let _ = wake;
        });
        self.paint()
    }

    /// Shows `entries`, what's in `dir`, keeping what was selected if it's
    /// the same folder again.
    fn show(&mut self, dir: PathBuf, entries: Vec<Entry>) -> Res<()> {
        self.is_my_computer = false;
        // What's selected is kept by name, not by place in the list: after a
        // refresh the same files are still the ones selected, wherever they
        // now are, and another folder starts with nothing selected (a drag
        // there never takes files picked somewhere else).
        let same_dir = dir == self.dir;
        let name_of = |i: usize| self.entries.get(i).map(|e| e.real.clone());
        let kept: Vec<_> = if same_dir { self.selected_set.iter().filter_map(|&i| name_of(i)).collect() } else { Vec::new() };
        let kept_one = if same_dir { self.selected.and_then(name_of) } else { None };
        if !same_dir {
            self.status.clear();
            self.scroll = 0;
        }
        self.entries = entries;
        self.sort_entries();
        self.dir = dir;
        let index_of = |name: &_| self.entries.iter().position(|e| &e.real == name);
        self.selected_set = kept.iter().filter_map(index_of).collect();
        self.selected = kept_one.as_ref().and_then(index_of);
        self.scroll = self.scroll.min(view::max_scroll(self.w, self.h, self.entries.len()));
        self.menu = None;
        self.prompt = None;

        let title = match &self.search {
            Some(q) => format!("Search Results: {q} - {}", self.shown_path()),
            None => self.shown_path(),
        };
        self.conn.change_property8(PropMode::REPLACE, self.win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
        self.conn.change_property8(PropMode::REPLACE, self.win, self.net_wm_name, self.utf8_string, title.as_bytes())?;
        let dir_str = self.dir.to_string_lossy();
        self.conn.change_property8(PropMode::REPLACE, self.win, self.ferro_current_dir, self.utf8_string, dir_str.as_bytes())?;
        self.paint()?;

        self.load_thumbnails();
        Ok(())
    }

    /// Starts making the thumbnails this folder still lacks: pictures and
    /// videos, every one of them, aside so the window never waits. They
    /// arrive through `thumbs_rx` as they're made. Kept while the folder
    /// stays the same, so a refresh doesn't make them all again.
    fn load_thumbnails(&mut self) {
        // Not from a phone: every picture would come whole over USB, ahead
        // of whatever is being copied.
        if self.is_my_computer || drives::on_phone(&self.dir) {
            return;
        }
        if self.dir != self.thumbs_dir {
            self.thumbnails.clear();
            self.thumbs_asked.clear();
            self.thumbs_dir = self.dir.clone();
            // Whatever is still being made for the last folder stops.
            self.thumbs_gen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let jobs: Vec<(String, PathBuf, bool)> = self
            .entries
            .iter()
            .filter(|e| !e.is_dir && !self.thumbnails.contains_key(&e.real) && !self.thumbs_asked.contains(&e.real))
            .filter_map(|e| {
                let path = self.dir.join(&e.real);
                let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
                if IMAGE_EXTS.contains(&ext.as_str()) {
                    Some((e.real.clone(), path, false))
                } else if VIDEO_EXTS.contains(&ext.as_str()) {
                    Some((e.real.clone(), path, true))
                } else {
                    None
                }
            })
            .collect();
        if jobs.is_empty() {
            return;
        }
        self.thumbs_asked.extend(jobs.iter().map(|(name, _, _)| name.clone()));
        let gen_now = self.thumbs_gen.load(std::sync::atomic::Ordering::Relaxed);
        let (current, tx, wake) = (self.thumbs_gen.clone(), self.thumbs_tx.clone(), self.wake);
        // As big as the icons are drawn.
        let size = view::icon_px() as u32;
        std::thread::spawn(move || {
            for (name, path, is_video) in jobs {
                if current.load(std::sync::atomic::Ordering::Relaxed) != gen_now {
                    return;
                }
                let thumb = if is_video {
                    ferro_associations::thumbs::video_frame(&path, size)
                } else {
                    std::fs::read(&path).ok().and_then(|b| ferro_gfx::DecodedImage::thumbnail_fit(&b, size))
                };
                let Some(thumb) = thumb else { continue };
                if tx.send((gen_now, name, thumb)).is_err() {
                    return;
                }
                #[cfg(unix)]
                // SAFETY: writes one byte from a live buffer to our own pipe.
                unsafe {
                    libc::write(wake, [1u8].as_ptr().cast(), 1);
                }
                #[cfg(not(unix))]
                let _ = wake;
            }
        });
    }

    /// Takes the thumbnails made since last time, for this folder.
    fn take_thumbnails(&mut self) {
        let now = self.thumbs_gen.load(std::sync::atomic::Ordering::Relaxed);
        while let Ok((gen, name, thumb)) = self.thumbs_rx.try_recv() {
            if gen == now {
                self.thumbnails.insert(name, thumb);
            }
        }
    }

    fn up(&mut self) -> Res<()> {
        if self.is_my_computer {
            return Ok(());
        }
        // From what Find found, back to the folder it looked in.
        if self.search.is_some() {
            self.status.clear();
            return self.go(self.dir.clone());
        }
        let is_root = self.dir == Path::new("/")
            || self.detected_drives.iter().any(|d| d.path == self.dir)
            || self.drives.to_windows(&self.dir.to_string_lossy()).is_some_and(|w| w.len() <= 3);

        if is_root {
            return self.go_computer();
        }

        match self.dir.parent().map(Path::to_path_buf) {
            Some(parent) => {
                if self.drives.to_windows(&self.dir.to_string_lossy()).is_some_and(|w| w.len() <= 3) {
                    self.go_computer()
                } else {
                    self.go(parent)
                }
            }
            None => self.go_computer(),
        }
    }

    fn open(&mut self, i: usize) -> Res<()> {
        let Some(e) = self.entries.get(i) else { return Ok(()) };
        if self.is_my_computer {
            #[allow(unused_mut)]
            let mut target = PathBuf::from(&e.real);
            #[cfg(unix)]
            if target.starts_with("/dev/") {
                if let Ok(output) = std::process::Command::new("udisksctl").args(["mount", "-b", &e.real, "--no-user-interaction"]).output() {
                    let out_str = String::from_utf8_lossy(&output.stdout);
                    if let Some(pos) = out_str.find(" at ") {
                        let mnt = out_str[pos + 4..].trim().trim_end_matches('.');
                        if !mnt.is_empty() {
                            target = PathBuf::from(mnt);
                        }
                    }
                }
            }
            return self.go(target);
        }
        let path = self.dir.join(&e.real);
        let resolved = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if e.is_dir || resolved.is_dir() {
            return self.go(resolved);
        }
        let target_path = if resolved.exists() { &resolved } else { &path };
        // A program chosen for this file alone (Properties) opens it, whatever it is.
        if ferro_associations::file_override(target_path).is_some() {
            let cmd = ferro_associations::resolve_command_for_path(target_path);
            launch_in_dir("sh", &["-c", &cmd], Some(&self.dir));
            return Ok(());
        }
        if ops::is_installable(&e.real) {
            // A program to install (a .deb, a .tar.gz): the installer asks.
            return self.install(&path);
        }
        if ops::is_archive(&e.real) && !ops::is_windowed_archive(&e.real) {
            // Opened, a tarball is unpacked beside itself. A zip, 7z or rar
            // opens in the Archive window (its file type, below).
            return self.extract(path);
        }
        let text = path.to_string_lossy().into_owned();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext.eq_ignore_ascii_case("appimage") {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(metadata) = std::fs::metadata(&path) {
                    let mut perms = metadata.permissions();
                    let mode = perms.mode();
                    if mode & 0o111 == 0 {
                        perms.set_mode(mode | 0o755);
                        let _ = std::fs::set_permissions(&path, perms);
                    }
                }
            }
            launch_in_dir(&text, &[], Some(&self.dir));
            return Ok(());
        }
        if is_program(target_path) {
            launch_in_dir(&text, &[], Some(&self.dir));
        } else {
            let cmd = ferro_associations::resolve_command_for_path(target_path);
            launch_in_dir("sh", &["-c", &cmd], Some(&self.dir));
        }
        Ok(())
    }

    fn paint(&self) -> Res<()> {
        self.paint_part(None)
    }

    /// Draws the window, and sends `part` of it to the screen (all of it
    /// with `None`).
    fn paint_part(&self, part: Option<Rect>) -> Res<()> {
        let (w, h) = (self.w, self.h);
        let mut s = Surface::new(w as usize, h as usize);
        let selection = (self.selected, self.selected_set.len());
        let fresh = {
            let mut seen = self.status_shown.borrow_mut();
            if seen.0 != self.status {
                *seen = (self.status.clone(), selection.0, selection.1);
            }
            (seen.1, seen.2) == selection
        };
        let message = if fresh { self.status.as_str() } else { "" };
        let status = if self.busy > 0 && message.is_empty() { "Working..." } else { message };
        // What's dragged is drawn beside the pointer by its own window (DragIcon).
        let dragging = None;
        let rb = self.rubber_rect();
        let ren = self.renaming.as_ref().map(|(i, e)| (*i, e));
        view::draw(
            &mut s,
            w,
            h,
            &self.shown_path(),
            &self.entries,
            self.selected,
            Some(&self.selected_set),
            self.scroll,
            status,
            dragging,
            self.drag_target,
            rb,
            ren,
            Some(&self.thumbnails),
            self.sort,
            ops::transferring(),
            &self.selected_tags(),
        );
        let here = if self.is_my_computer { PathBuf::from("My Computer") } else { self.dir.clone() };
        view::draw_side(&mut s, w, h, &self.places, &here, self.drag_place);
        self.publish_folders();
        if let Some(edit) = &self.address {
            edit.draw(&mut s, view::address_rect(w).inset(2));
        }
        // Over all of it, the places down the left too.
        view::draw_over(&mut s, w, h, self.menu.as_ref(), self.prompt.as_ref().map(|(p, _)| p));
        match part {
            Some(r) => ferro_ui::show_part(&self.conn, self.win, self.gc, self.depth, &s, r),
            None => ferro_ui::show(&self.conn, self.win, self.gc, self.depth, &s, w, h),
        }
    }

    /// `r` changed: sent to the screen at the next quiet moment.
    fn touch(&mut self, r: Rect) {
        self.dirty = Some(self.dirty.map_or(r, |d| d.union(&r)));
    }

    /// Tells other windows where this one's folders are, and the places
    /// down the left: what's dragged from them drops into the one it's let
    /// go on, not into the folder this window shows.
    fn publish_folders(&self) {
        let mut list = String::new();
        let mut add = |r: Rect, path: &Path| {
            if r.w > 0 && r.h > 0 && path.is_absolute() {
                list.push_str(&format!("{} {} {} {} {}\n", r.x, r.y, r.w, r.h, path.display()));
            }
        };
        for (r, i) in view::folder_rects(self.w, self.h, &self.entries, self.scroll) {
            add(r, &self.dir.join(&self.entries[i].real));
        }
        let side = view::side_rect(self.w, self.h);
        for (i, p) in self.places.iter().enumerate() {
            let r = view::side_row(self.w, self.h, self.places.len(), i);
            if side.w > 0 && r.y >= side.y && r.bottom() <= side.bottom() {
                add(r, &p.path);
            }
        }
        if *self.folders_published.borrow() != list {
            let _ = self.conn.change_property8(PropMode::REPLACE, self.win, self.ferro_folders, self.utf8_string, list.as_bytes());
            *self.folders_published.borrow_mut() = list;
        }
    }

    /// The place down the left at `(x, y)` that things can be dropped into
    /// (not My Computer).
    fn place_drop_at(&self, x: i32, y: i32) -> Option<usize> {
        view::side_hit(self.w, self.h, self.places.len(), x, y).filter(|&i| self.places[i].path.is_dir())
    }

    /// New, View or Sort by, beside item `idx` of `menu`.
    fn open_sub(&self, menu: &mut ContextMenu, idx: usize, kind: u8) {
        let (items, checked) = if kind == view::SUB_NEW {
            (vec![("Folder", MenuAction::NewFolder), ("Text Document", MenuAction::NewDocument)], Vec::new())
        } else if kind == view::SUB_SEND {
            // As Windows 98's: a shortcut on the desktop, a zip, the
            // places a copy can go; then a program (the Share box).
            let mut items = vec![("Desktop (create shortcut)", MenuAction::SendDesktop), ("Compressed (zipped) folder", MenuAction::AddToArchive)];
            for (i, (label, _)) in send_to_places().into_iter().enumerate() {
                items.push((lasting(label), MenuAction::SendTo(i as u8)));
            }
            items.push(("Other program...", MenuAction::Share));
            (items, Vec::new())
        } else if kind == view::SUB_SORT {
            // The columns, then which way: the one of each in use checked.
            let mut items: Vec<(&'static str, MenuAction)> = view::SORT_COLS.iter().map(|&(c, name)| (name, MenuAction::SortBy(c))).collect();
            let mut checked: Vec<usize> = view::SORT_COLS.iter().position(|&(c, _)| c == self.sort.0).into_iter().collect();
            items.extend([("Ascending", MenuAction::SortUp(true)), ("Descending", MenuAction::SortUp(false))]);
            checked.push(if self.sort.1 { items.len() - 2 } else { items.len() - 1 });
            (items, checked)
        } else {
            // Details first, then the icon sizes smallest up; then hidden files.
            let order = [view::DETAILS, 0, 1, 2, 3];
            let mut items: Vec<(&'static str, MenuAction)> = order.iter().map(|&i| (view::SIZES[i].0, MenuAction::IconSize(i))).collect();
            let mut checked: Vec<usize> = order.iter().position(|&i| i == view::icon_size()).into_iter().collect();
            items.push(("Show hidden files", MenuAction::ToggleHidden));
            if self.show_hidden {
                checked.push(items.len() - 1);
            }
            items.push(("Show 'Add to CBZ'", MenuAction::ToggleCbzMenu));
            if self.cbz_menu {
                checked.push(items.len() - 1);
            }
            (items, checked)
        };
        view::open_sub(menu, idx, kind, items, checked, self.w, self.h);
    }

    /// A new order: the entries put in it, the selection let go (its
    /// numbers are for the old order) and the choice kept for next time.
    fn set_sort(&mut self, sort: (view::Col, bool)) {
        self.sort = sort;
        self.sort_entries();
        self.selected = None;
        self.selected_set.clear();
        save_settings(self.show_hidden, view::icon_size(), sort, self.cbz_menu);
    }

    /// The entries in the order chosen (a column heading clicked): folders
    /// first, as Windows keeps them, then by that column.
    fn sort_entries(&mut self) {
        let (col, up) = self.sort;
        let lower = |e: &Entry| e.name.to_lowercase();
        self.entries.sort_by(|a, b| {
            let by = match col {
                view::Col::Name => lower(a).cmp(&lower(b)),
                view::Col::Modified => a.modified.cmp(&b.modified),
                view::Col::Type => view::kind_name(a).cmp(&view::kind_name(b)).then_with(|| lower(a).cmp(&lower(b))),
                view::Col::Size => a.size.cmp(&b.size),
            };
            b.is_dir.cmp(&a.is_dir).then(if up { by } else { by.reverse() })
        });
    }

    /// The address typed: to that folder (C:\ and ~ as well as /).
    fn go_typed(&mut self, typed: &str) -> Res<()> {
        let typed = typed.trim();
        if typed.eq_ignore_ascii_case("My Computer") || typed.is_empty() {
            return self.go_computer();
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let posix = if ferro_path::is_windows_path(typed) {
            self.drives.to_posix(typed).unwrap_or_else(|_| typed.to_owned())
        } else if let Some(rest) = typed.strip_prefix('~') {
            format!("{home}{rest}")
        } else {
            typed.to_owned()
        };
        let path = PathBuf::from(posix);
        // A file: its folder, with it selected.
        if path.is_file() {
            if let Some(dir) = path.parent() {
                self.go(dir.to_path_buf())?;
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.select_named(&name);
                return self.paint();
            }
        }
        self.go(path)
    }

    /// Selects what's called `name` in this folder, if it's there.
    fn select_named(&mut self, name: &str) {
        if let Some(i) = self.entries.iter().position(|e| e.real == name) {
            self.selected = Some(i);
            self.selected_set = std::iter::once(i).collect();
        }
    }

    /// A click on the address, or on a place down the left: true if it was.
    fn bar_click(&mut self, e: &ButtonPressEvent, px: i32, py: i32) -> Res<bool> {
        let area = view::address_rect(self.w);
        if area.contains(px, py) {
            if e.detail != 1 {
                return Ok(e.detail != 4 && e.detail != 5);
            }
            match &mut self.address {
                Some(edit) => edit.click(area.inset(2), px, e.state.contains(KeyButMask::SHIFT)),
                None => self.address = Some(ferro_ui::TextEdit::new(&self.shown_path())),
            }
            self.paint()?;
            return Ok(true);
        }
        // Anywhere else: the address is as it was.
        if self.address.take().is_some() {
            self.paint()?;
        }
        if e.detail == 1 {
            if let Some(i) = view::side_hit(self.w, self.h, self.places.len(), px, py) {
                let to = self.places[i].path.clone();
                self.go(to)?;
                return Ok(true);
            }
        }
        // Right-click: Open, and for a USB stick or memory card, Rename and
        // Format (not the system's disk, a disc, or an encrypted drive).
        if e.detail == 3 {
            if let Some(i) = view::side_hit(self.w, self.h, self.places.len(), px, py) {
                let place = &self.places[i];
                let drive = drives::detect_drives().into_iter().find(|d| d.letter != 'C' && d.path == place.path);
                let erasable = drive.as_ref().and_then(|d| d.erasable.clone());
                let name = drive.map(|d| side_label(&d.label, d.letter)).unwrap_or_else(|| place.label.clone());
                let list = added::load();
                let mut items = vec![("Open", MenuAction::PlaceOpen), ("Open in New Window", MenuAction::PlaceNewWindow)];
                if erasable.is_some() {
                    items.extend([("Rename...", MenuAction::DriveRename), ("Format...", MenuAction::DriveFormat)]);
                } else if added::has(&list, &place.path) {
                    let shown = |p: &Path| p.is_dir();
                    if added::can_move(&list, &place.path, true, shown) {
                        items.push(("Move Up", MenuAction::PlaceMove(true)));
                    }
                    if added::can_move(&list, &place.path, false, shown) {
                        items.push(("Move Down", MenuAction::PlaceMove(false)));
                    }
                    items.extend([("Rename...", MenuAction::PlaceRename), ("Remove from the side", MenuAction::PlaceRemove)]);
                }
                // The computer's own sheet, or the folder's; the Recycle Bin has none.
                if i == 0 || !place.path.ends_with(".local/share/Trash") {
                    items.push(("Properties", MenuAction::PlaceProperties));
                }
                self.side_menu = Some((place.path.clone(), name, erasable));
                self.menu = Some(view::make_menu(px, py, items, self.w, self.h));
                self.paint()?;
                return Ok(true);
            }
        }
        Ok(view::side_rect(self.w, self.h).contains(px, py))
    }

    /// Starts typing a new name for entry `i`, as Windows does: the name
    /// selected but for its extension, so typing replaces just that.
    fn start_rename(&mut self, i: usize) -> bool {
        let Some(e) = self.entries.get(i) else { return false };
        // Its own name (one Find found may be in a folder below).
        let name = Path::new(&e.real).file_name().map_or_else(|| e.real.clone(), |n| n.to_string_lossy().into_owned());
        let stem = if e.is_dir { name.len() } else { Path::new(&name).file_stem().and_then(|s| s.to_str()).map_or(name.len(), str::len) };
        self.renaming = Some((i, ferro_ui::TextEdit::with_selection(&name, 0, stem)));
        self.selected = Some(i);
        self.selected_set.clear();
        self.selected_set.insert(i);
        // In sight.
        let cols = view::columns(self.w).max(1);
        let (row, visible) = (i / cols, view::visible_rows(self.h));
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll + visible {
            self.scroll = (row + 1 - visible).min(view::max_scroll(self.w, self.h, self.entries.len()));
        }
        true
    }

    /// Something new was made here called `name`: its name, ready to type.
    fn rename_new(&mut self, name: &str) -> Res<()> {
        if let Some(i) = self.entries.iter().position(|e| e.real == name) {
            self.start_rename(i);
        }
        self.paint()
    }

    /// A click on the name being typed, if it's there: placing the cursor,
    /// selecting, or the Cut / Copy / Paste menu. True if it was.
    fn rename_click(&mut self, e: &ButtonPressEvent, px: i32, py: i32) -> Res<bool> {
        let Some((i, edit)) = &mut self.renaming else { return Ok(false) };
        let area = view::rename_rect(self.w, *i, self.scroll, edit.text());
        if !area.contains(px, py) {
            return Ok(false);
        }
        let inner = area.inset(1);
        match e.detail {
            1 => {
                let (before, which) = self.last_click;
                self.last_click = (e.time, None);
                if which.is_none() && e.time.wrapping_sub(before) < 400 {
                    edit.select_word(inner, px);
                } else {
                    edit.click(inner, px, e.state.contains(KeyButMask::SHIFT));
                    self.rename_drag = true;
                }
            }
            3 => {
                let (a, b) = edit.selection();
                let mut items = Vec::new();
                if edit.can_undo() {
                    items.push(("Undo", MenuAction::EditUndo));
                }
                if a != b {
                    items.extend([("Cut", MenuAction::EditCut), ("Copy", MenuAction::EditCopy)]);
                }
                items.push(("Paste", MenuAction::EditPaste));
                if a != b {
                    items.push(("Delete", MenuAction::EditDelete));
                }
                items.push(("Select All", MenuAction::EditSelectAll));
                self.menu = Some(view::make_menu(px, py, items, self.w, self.h));
            }
            _ => {}
        }
        self.paint()?;
        Ok(true)
    }

    fn commit_rename(&mut self) -> Res<()> {
        let Some((idx, edit)) = self.renaming.take() else { return Ok(()) };
        self.rename_drag = false;
        let new_name = edit.text().trim();
        if let Some(entry) = self.entries.get(idx) {
            let from = self.dir.join(&entry.real);
            if !new_name.is_empty() && from.file_name().is_some_and(|n| n != std::ffi::OsStr::new(new_name)) {
                let said = ops::rename(&from, new_name);
                if let Some(q) = self.search.clone() {
                    // What Find found, found again.
                    self.start_find(q)?;
                    return match said {
                        Err(why) => self.tell(why),
                        Ok(_) => Ok(()),
                    };
                }
                self.go(self.dir.clone())?;
                match said {
                    Ok(done) => self.status = done,
                    Err(why) => return self.tell(why),
                }
                self.selected = self.entries.iter().position(|e| e.real == new_name).or(Some(idx));
                return Ok(());
            }
        }
        self.paint()
    }

    fn click(&mut self, e: &ButtonPressEvent) -> Res<()> {
        let (px, py) = (i32::from(e.event_x), i32::from(e.event_y));
        // A second click: a double click (opening), not a rename.
        self.rename_soon = None;
        self.rename_armed = None;
        if self.renaming.is_some() {
            // The menu on the name being typed acts on it.
            if let Some(menu) = self.menu.take() {
                if let Some((_, action)) = view::menu_hit(&menu, px, py) {
                    self.action(action)?;
                }
                return self.paint();
            }
            if self.rename_click(e, px, py)? {
                return Ok(());
            }
            self.commit_rename()?;
        }
        if self.menu.is_none() && self.prompt.is_none() && self.bar_click(e, px, py)? {
            return Ok(());
        }
        if e.detail == 1 && ops::transferring() && view::cancel_rect(self.w, self.h).contains(px, py) {
            return self.cancel();
        }
        // A column heading: by it, or the other way round if already.
        if let Some(col) = view::header_hit(self.w, px, py).filter(|_| e.detail == 1 && self.menu.is_none() && self.prompt.is_none()) {
            let up = if self.sort.0 == col { !self.sort.1 } else { col.starts_up() };
            self.set_sort((col, up));
            return self.paint();
        }
        if self.prompt.is_some() {
            let (ok, cancel) = view::prompt_buttons(self.w, self.h);
            let notice = self.prompt.as_ref().is_some_and(|(p, _)| p.notice);
            if e.detail == 1 && ok.contains(px, py) && !notice {
                return self.answer(true);
            }
            if e.detail == 1 && cancel.contains(px, py) {
                return self.answer(false);
            }
            return Ok(());
        }
        if let Some(mut menu) = self.menu.take() {
            match view::menu_hit(&menu, px, py) {
                // New or View: opened beside, the menu stays.
                Some((idx, MenuAction::Submenu(k))) => {
                    self.open_sub(&mut menu, idx, k);
                    self.menu = Some(menu);
                }
                Some((_, action)) => self.action(action)?,
                None => {}
            }
            return self.paint();
        }
        let most = view::max_scroll(self.w, self.h, self.entries.len());
        let ctrl = e.state.contains(KeyButMask::CONTROL);
        match e.detail {
            // Ctrl and the wheel: bigger or smaller icons.
            4 if ctrl => return self.set_icon_size(view::icon_size() + 1),
            5 if ctrl => return self.set_icon_size(view::icon_size().saturating_sub(1)),
            // The wheel over the places down the left: those scrolled.
            4 | 5 if view::side_rect(self.w, self.h).contains(px, py) => {
                view::scroll_side(self.w, self.h, self.places.len(), if e.detail == 4 { -3 } else { 3 });
            }
            // The wheel (dragging too: to a folder further up or down).
            4 => {
                self.scroll = self.scroll.saturating_sub(3);
                self.after_scroll();
            }
            5 => {
                self.scroll = (self.scroll + 3).min(most);
                self.after_scroll();
            }
            1 => match view::hit(self.w, self.h, &self.entries, self.scroll, px, py) {
                Hit::Up => return self.up(),
                Hit::ScrollUp => {
                    self.scroll = self.scroll.saturating_sub(1);
                }
                Hit::ScrollDown => {
                    self.scroll = (self.scroll + 1).min(most);
                }
                Hit::ScrollPage(down) => {
                    let vis = view::visible_rows(self.h);
                    if down {
                        self.scroll = (self.scroll + vis).min(most);
                    } else {
                        self.scroll = self.scroll.saturating_sub(vis);
                    }
                }
                Hit::ScrollThumb => {
                    self.drag_scroll = Some((py, self.scroll));
                }
                Hit::Entry(i) => {
                    self.drag_start = Some((i, px, py));
                    let (before, which) = self.last_click;
                    self.last_click = (e.time, Some(i));
                    let ctrl = e.state.contains(KeyButMask::CONTROL);
                    if which == Some(i) && e.time.wrapping_sub(before) < DOUBLE_CLICK_MS {
                        self.last_click = (0, None);
                        return self.open(i);
                    }
                    // Already the one selected: renamed once let go (see release).
                    let already_selected = self.selected == Some(i) && self.selected_set.len() <= 1;
                    let shift = e.state.contains(KeyButMask::SHIFT);
                    self.rename_armed = (already_selected && !ctrl && !shift && !self.is_my_computer).then_some(i);
                    if ctrl {
                        if self.selected_set.contains(&i) {
                            self.selected_set.remove(&i);
                            if self.selected == Some(i) {
                                self.selected = self.selected_set.iter().copied().next();
                            }
                        } else {
                            self.selected_set.insert(i);
                            self.selected = Some(i);
                        }
                    } else if !self.selected_set.contains(&i) {
                        self.selected_set.clear();
                        self.selected_set.insert(i);
                        self.selected = Some(i);
                    } else {
                        self.selected = Some(i);
                    }
                }
                Hit::Nothing => {
                    self.selected = None;
                    self.selected_set.clear();
                    self.rubberband = Some((px, py, px, py));
                    self.rubber_scroll = self.scroll;
                    self.last_click = (e.time, None);
                }
            },
            3 => match view::hit(self.w, self.h, &self.entries, self.scroll, px, py) {
                Hit::Entry(i) => {
                    if !self.selected_set.contains(&i) {
                        self.selected_set.clear();
                        self.selected_set.insert(i);
                        self.selected = Some(i);
                    }
                    let items = if self.is_my_computer {
                        let mut items = vec![("Open", MenuAction::Open)];
                        if self.entries.get(i).is_some_and(|e| Path::new(&e.real).is_dir()) {
                            items.push(("Open in New Window", MenuAction::NewWindow));
                        }
                        items.push(("Properties", MenuAction::Properties));
                        items
                    } else {
                        let is_folder = self.entries.get(i).is_some_and(|e| e.is_dir);
                        let mut items = vec![("Open", MenuAction::Open)];
                        if is_folder {
                            items.push(("Open in New Window", MenuAction::NewWindow));
                        }
                        if self.entries.get(i).is_some_and(|e| ops::is_installable(&e.real)) {
                            items.push(("Install", MenuAction::Install));
                        }
                        if self.entries.get(i).is_some_and(|e| ops::is_archive(&e.real)) {
                            items.push(("Extract Here", MenuAction::ExtractHere));
                        }
                        items.push(("Send To", MenuAction::Submenu(view::SUB_SEND)));
                        items.push(("Add to archive...", MenuAction::AddToArchive));
                        // Comic books, if turned on (View): a folder's
                        // pictures, or the pictures selected.
                        if self.cbz_menu {
                            if self.selected_set.len() > 1 {
                                items.push(("Add selection to CBZ", MenuAction::CbzSelection));
                            } else if is_folder {
                                items.push(("Add folder to CBZ", MenuAction::CbzFolder));
                            }
                        }
                        // One folder: onto the places down the left, if not there yet.
                        if is_folder && self.selected_set.len() <= 1 {
                            let path = self.entries.get(i).map(|e| self.dir.join(&e.real));
                            if path.as_ref().is_some_and(|p| !self.places.iter().any(|pl| pl.path == *p)) {
                                items.push(("Add to the side", MenuAction::AddToSide));
                            }
                            if let Some(p) = path.as_ref().filter(|_| shared::installed()) {
                                if shared::name_of(p).is_some() {
                                    items.push(("Stop sharing", MenuAction::StopSharing));
                                } else if !shared::in_drive(p) {
                                    items.push(("Share on Shared Drive", MenuAction::ShareOnDrive));
                                }
                            }
                        }
                        items.extend([("Cut", MenuAction::Cut), ("Copy", MenuAction::Copy)]);
                        if is_folder && self.get_clipboard().is_some() {
                            items.push(("Paste", MenuAction::Paste));
                        }
                        items.extend([
                            ("Create Shortcut", MenuAction::CreateShortcut),
                            ("Delete", MenuAction::Delete),
                            ("Rename", MenuAction::Rename),
                            ("Properties", MenuAction::Properties),
                        ]);
                        items
                    };
                    self.menu = Some(view::make_menu(px, py, items, self.w, self.h));
                }
                _ => {
                    self.selected = None;
                    self.selected_set.clear();
                    // As Windows has it: View and Refresh first, then Paste,
                    // then New.
                    let mut items = vec![
                        ("View", MenuAction::Submenu(view::SUB_VIEW)),
                        ("Sort by", MenuAction::Submenu(view::SUB_SORT)),
                        ("Refresh", MenuAction::Refresh),
                    ];
                    if !self.is_my_computer {
                        if self.get_clipboard().is_some() {
                            items.push(("Paste", MenuAction::Paste));
                        }
                        items.extend([
                            ("New", MenuAction::Submenu(view::SUB_NEW)),
                            ("Find...", MenuAction::Find),
                            ("Open in Terminal", MenuAction::Terminal),
                        ]);
                    }
                    self.menu = Some(view::make_menu(px, py, items, self.w, self.h));
                }
            },
            _ => return Ok(()),
        }
        self.paint()
    }

    fn motion(&mut self, e: &MotionNotifyEvent) -> Res<()> {
        let (px, py) = (i32::from(e.event_x), i32::from(e.event_y));
        if self.rename_drag {
            if let Some((i, edit)) = &mut self.renaming {
                let area = view::rename_rect(self.w, *i, self.scroll, edit.text()).inset(1);
                edit.drag(area, px);
                // Drawn once the pointer's moves so far are all in, and
                // only the name's box sent.
                let r = area.inset(-4);
                self.touch(r);
                return Ok(());
            }
        }
        if let Some((start_y, start_scroll)) = self.drag_scroll {
            if let Some(sb) = view::scrollbar_layout(self.w, self.h, self.entries.len(), self.scroll) {
                let track_len = (sb.track.h - sb.thumb.h).max(1);
                let dy = py - start_y;
                let most = view::max_scroll(self.w, self.h, self.entries.len());
                let delta_scroll = ((dy as f32 / track_len as f32) * most as f32).round() as i32;
                let new_scroll = (start_scroll as i32 + delta_scroll).clamp(0, most as i32) as usize;
                if new_scroll != self.scroll {
                    self.scroll = new_scroll;
                    self.want_paint = true;
                }
            }
            return Ok(());
        }
        if let Some(mut menu) = self.menu.take() {
            let before = (menu.hover, menu.sub.as_ref().map(|(k, m)| (*k, m.hover)));
            let was = menu.sub.as_ref().map_or(menu.rect, |(_, m)| menu.rect.union(&m.rect));
            match menu.sub.as_mut().filter(|(_, sub)| sub.rect.contains(px, py)) {
                Some((_, sub)) => sub.hover = view::menu_item_at(sub, px, py),
                None => {
                    menu.hover = view::menu_item_at(&menu, px, py);
                    // Over New or View: it opens beside; over another, it goes.
                    match menu.hover.map(|i| (i, menu.items[i].1)) {
                        Some((i, MenuAction::Submenu(k))) if menu.sub.as_ref().map(|s| s.0) != Some(k) => self.open_sub(&mut menu, i, k),
                        Some((_, MenuAction::Submenu(_))) | None => {}
                        Some(_) => menu.sub = None,
                    }
                }
            }
            let changed = before != (menu.hover, menu.sub.as_ref().map(|(k, m)| (*k, m.hover)));
            if changed {
                // The menus as they were and are: a submenu that closed
                // leaves what was under it to draw again.
                let now = menu.sub.as_ref().map_or(menu.rect, |(_, m)| menu.rect.union(&m.rect));
                self.touch(was.union(&now).inset(-4));
            }
            self.menu = Some(menu);
            return Ok(());
        }
        if let Some((sx, sy, _, _)) = self.rubberband {
            self.rubberband = Some((sx, sy, px, py));
            self.select_in_box();
            // Drawn once the pointer's moves so far are all in.
            self.want_paint = true;
            return Ok(());
        }
        if let Some((i, sx, sy)) = self.drag_start {
            if (px - sx).abs() > 6 || (py - sy).abs() > 6 {
                self.dragging = Some(i);
            }
        }
        if let Some(i) = self.dragging {
            let at = (i32::from(e.root_x), i32::from(e.root_y));
            match &self.drag_icon {
                Some(d) => d.move_to(&self.conn, at)?,
                None => {
                    let many = self.selected_set.contains(&i) && self.selected_set.len() > 1;
                    if let Some(entry) = self.entries.get(i) {
                        let icon = entry.icon.unwrap_or(if entry.is_dir { ferro_gfx::icons::FOLDER } else { ferro_gfx::icons::FILE });
                        let label = if many { format!("{} items", self.selected_set.len()) } else { entry.name.clone() };
                        let thumb = if many { None } else { self.thumbnails.get(&entry.real) };
                        let grab = self.drag_start.map_or((16, 16), |(_, sx, sy)| view::grab_point(self.w, i, self.scroll, &entry.name, (sx, sy)));
                        self.drag_icon = Some(ferro_ui::DragIcon::new(&self.conn, &self.screen, icon, thumb, &label, at, grab)?);
                    }
                }
            }
            self.drag_pos = Some((px, py));
            let hit = view::hit(self.w, self.h, &self.entries, self.scroll, px, py);
            self.drag_target = match hit {
                Hit::Entry(dst) if self.entries.get(dst).is_some_and(|e| e.is_dir) => Some(dst),
                _ => None,
            };
            self.drag_place = if self.is_my_computer { None } else { self.place_drop_at(px, py) };
            self.want_paint = true;
        }
        Ok(())
    }

    /// The selection box on screen: from where it was started (which moves
    /// with the icons as they scroll) to the pointer.
    fn rubber_rect(&self) -> Option<Rect> {
        let (x0, y0, x1, y1) = self.rubberband?;
        let y0 = y0 - (self.scroll as i32 - self.rubber_scroll as i32) * view::row_h();
        Some(Rect::new(x0.min(x1), y0.min(y1), (x0.max(x1) - x0.min(x1)).max(1), (y0.max(y1) - y0.min(y1)).max(1)))
    }

    /// Selects what the selection box takes in.
    fn select_in_box(&mut self) {
        let Some(r) = self.rubber_rect() else { return };
        self.selected_set.clear();
        // Only the rows the box spans: as quick with thousands of files.
        let cols = view::columns(self.w);
        let first = self.scroll as i64 + i64::from((r.y - view::pane_y_range(self.h).0) / view::row_h()) - 1;
        let last = self.scroll as i64 + i64::from((r.bottom() - view::pane_y_range(self.h).0) / view::row_h()) + 1;
        let (from, to) = ((first.max(0) as usize) * cols, ((last.max(0) as usize + 1) * cols).min(self.entries.len()));
        for i in from..to {
            if view::item_overlaps(self.w, i, self.scroll, &self.entries[i].name, &r) {
                self.selected_set.insert(i);
            }
        }
        if self.selected_set.is_empty() {
            self.selected = None;
        } else if self.selected.is_none_or(|i| !self.selected_set.contains(&i)) {
            self.selected = self.selected_set.iter().copied().min();
        }
    }

    /// What's under a held pointer changes when the icons move under it.
    fn after_scroll(&mut self) {
        self.select_in_box();
        if let (Some(_), Some((px, py))) = (self.dragging, self.drag_pos) {
            self.drag_target = match view::hit(self.w, self.h, &self.entries, self.scroll, px, py) {
                Hit::Entry(dst) if self.entries.get(dst).is_some_and(|e| e.is_dir) => Some(dst),
                _ => None,
            };
        }
    }

    /// Small, Medium, Large or Extra large icons: kept for next time, and
    /// the thumbnails made again at the new size.
    fn set_icon_size(&mut self, i: usize) -> Res<()> {
        if i == view::icon_size() || i >= view::SIZES.len() {
            return Ok(());
        }
        let first_row = self.scroll * view::columns(self.w);
        view::set_icon_size(i);
        save_settings(self.show_hidden, i, self.sort, self.cbz_menu);
        self.scroll = (first_row / view::columns(self.w)).min(view::max_scroll(self.w, self.h, self.entries.len()));
        self.thumbs_dir = PathBuf::new();
        self.load_thumbnails();
        self.status = format!("{}.", view::SIZES[i].0);
        self.paint()
    }

    fn release(&mut self, e: &ButtonReleaseEvent) -> Res<()> {
        // Only the left button ends a drag: each notch of the wheel is a
        // press and a release too, and scrolls while the drag goes on.
        if e.detail != 1 {
            return Ok(());
        }
        self.rename_drag = false;
        // Let go where it was pressed: the name is typed in a moment, unless
        // a second click makes it a double click first.
        if let Some(i) = self.rename_armed.take().filter(|_| self.dragging.is_none()) {
            self.rename_soon = Some((i, std::time::Instant::now() + std::time::Duration::from_millis(u64::from(DOUBLE_CLICK_MS))));
        }
        if let Some(d) = self.drag_icon.take() {
            d.close(&self.conn)?;
        }
        self.drag_scroll = None;
        self.drag_start = None;
        let _ = self.drag_pos.take();
        let _ = self.drag_target.take();
        let drag_place = self.drag_place.take();
        if self.rubberband.take().is_some() {
            return self.paint();
        }
        if let Some(src_idx) = self.dragging.take() {
            if self.is_my_computer {
                return self.paint();
            }
            let (px, py) = (i32::from(e.event_x), i32::from(e.event_y));
            if px < 0 || px >= self.w || py < 0 || py >= self.h {
                let to_move: Vec<PathBuf> = if self.selected_set.contains(&src_idx) && !self.selected_set.is_empty() {
                    self.selected_paths()
                } else if let Some(src_e) = self.entries.get(src_idx) {
                    vec![self.dir.join(&src_e.real)]
                } else {
                    vec![]
                };
                if !to_move.is_empty() {
                    let cut = !e.state.contains(KeyButMask::CONTROL);
                    let mut target_dir: Option<PathBuf> = None;
                    let mut notify_win: Option<x11rb::protocol::xproto::Window> = None;
                    let mut drop_on_recycle_bin = false;
                    // Another program's window: offered to it (XDND), never moved.
                    let mut other_program: Option<ferro_ui::xdnd::Under> = None;

                    if let Ok(cookie) = self.conn.query_pointer(self.root) {
                        if let Ok(qp) = cookie.reply() {
                            let child = qp.child;
                            let over_folder = if child != x11rb::NONE && child != self.root {
                                find_ferro_dir(&self.conn, child, self.ferro_current_dir)
                            } else {
                                None
                            };
                            match over_folder {
                                Some((twin, tdir)) => {
                                    // Onto one of its folders (or its places down the
                                    // left): into that; elsewhere in it, into the folder
                                    // it shows. Never a folder into itself.
                                    let (rx, ry) = (i32::from(qp.root_x), i32::from(qp.root_y));
                                    let into = window_folder_at(&self.conn, self.root, twin, self.ferro_folders, rx, ry).unwrap_or(tdir);
                                    if into != self.dir && !to_move.iter().any(|m| into.starts_with(m)) {
                                        target_dir = Some(into);
                                        notify_win = Some(twin);
                                    } else {
                                        self.status = "It's already there.".into();
                                        return self.paint();
                                    }
                                }
                                None if ferro_ui::xdnd::under(&self.conn, self.root, &self.xdnd) != ferro_ui::xdnd::Under::Desktop => {
                                    other_program = Some(ferro_ui::xdnd::under(&self.conn, self.root, &self.xdnd));
                                }
                                // Over the desktop: on the Recycle Bin's icon, wherever
                                // it's been put (the desktop says where it is).
                                None => {
                                    let (px, py) = (i32::from(qp.root_x), i32::from(qp.root_y));
                                    drop_on_recycle_bin = recycle_bin_rect(&self.conn, self.root, self.ferro_recycle_bin)
                                        .is_some_and(|(x, y, w, h)| (x..x + w).contains(&px) && (y..y + h).contains(&py));
                                    // On a folder's icon: into that folder (never a folder
                                    // into itself, or into one inside it).
                                    if !drop_on_recycle_bin {
                                        target_dir = desktop_folder_at(&self.conn, self.root, self.ferro_desktop_folders, px, py)
                                            .filter(|d| *d != self.dir && !to_move.iter().any(|m| d.starts_with(m)));
                                    }
                                }
                            }
                        }
                    }

                    match other_program {
                        // A page's "drop a picture here", an editor: they get the
                        // files' addresses, to copy. The files stay where they are.
                        Some(ferro_ui::xdnd::Under::Taker(target, version)) => {
                            let n = to_move.len();
                            let took = ferro_ui::xdnd::drop_files(
                                &self.conn,
                                &self.xdnd,
                                self.win,
                                (target, version),
                                (i32::from(e.root_x), i32::from(e.root_y)),
                                e.time,
                                &to_move,
                                // What came meanwhile: let go, as the window is painted again.
                                &mut Vec::new(),
                            );
                            self.status = if took { format!("Handed {n} item(s) to the program.") } else { "That spot doesn't take files.".into() };
                            return self.paint();
                        }
                        Some(_) => {
                            self.status = "That window doesn't take dropped files.".into();
                            return self.paint();
                        }
                        None => {}
                    }

                    // Onto a window showing the Recycle Bin: the same as onto its icon
                    // (never copied there from a removable drive).
                    drop_on_recycle_bin |= target_dir.as_ref().is_some_and(|d| d.starts_with(ferro_associations::trash::dir()));
                    if drop_on_recycle_bin {
                        if !self.recycle(to_move)? {
                            return Ok(());
                        }
                        let msg = ClientMessageEvent::new(32, self.root, self.ferro_refresh, [0; 5]);
                        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT, msg);
                        let _ = self.conn.flush();
                        let cur = self.dir.clone();
                        self.go(cur)?;
                        return self.paint();
                    }

                    let dest_is_desktop = target_dir.is_none();
                    let dest = if let Some(tdir) = target_dir {
                        tdir
                    } else if let Ok(home) = std::env::var("HOME") {
                        let desk = PathBuf::from(home).join("Desktop");
                        if desk.is_dir() {
                            desk
                        } else {
                            PathBuf::from("/")
                        }
                    } else {
                        PathBuf::from("/")
                    };

                    let names: Vec<String> = to_move.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
                    let count = to_move.len();
                    let verb = if cut { "Moving" } else { "Copying" };
                    let dest_name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dest.to_string_lossy().into_owned());
                    self.status = format!("{verb} {count} item(s) to {dest_name}...");
                    self.transfer(to_move, dest.clone(), cut, format!("to {dest_name}"))?;

                    if let Some(twin) = notify_win {
                        let msg = ClientMessageEvent::new(32, twin, self.ferro_refresh, [0; 5]);
                        let _ = self.conn.send_event(false, twin, EventMask::NO_EVENT, msg);
                        let _ = self.conn.flush();
                    } else if dest_is_desktop {
                        // Where they were let go: the desktop puts them there.
                        let list = names.join("\n");
                        let _ = self.conn.change_property8(PropMode::REPLACE, self.root, self.ferro_place, self.utf8_string, list.as_bytes());
                        let at = [i32::from(e.root_x) as u32, i32::from(e.root_y) as u32, 0, 0, 0];
                        let place = ClientMessageEvent::new(32, self.root, self.ferro_place, at);
                        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT, place);
                        let msg = ClientMessageEvent::new(32, self.root, self.ferro_refresh, [0; 5]);
                        let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT, msg);
                        let _ = self.conn.flush();
                    }

                    if cut {
                        let cur = self.dir.clone();
                        self.go(cur)?;
                    }
                    return self.paint();
                }
            }
            if let Some(p) = drag_place.and_then(|i| self.places.get(i)) {
                let (to_dir, label) = (p.path.clone(), p.label.clone());
                let mut to_move: Vec<PathBuf> = if self.selected_set.contains(&src_idx) && !self.selected_set.is_empty() {
                    self.selected_paths()
                } else {
                    self.entries.get(src_idx).map(|e| vec![self.dir.join(&e.real)]).unwrap_or_default()
                };
                if to_dir.starts_with(ferro_associations::trash::dir()) {
                    if !self.recycle(to_move)? {
                        return Ok(());
                    }
                    let msg = ClientMessageEvent::new(32, self.root, self.ferro_refresh, [0; 5]);
                    let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT, msg);
                    let _ = self.conn.flush();
                    let cur = self.dir.clone();
                    self.go(cur)?;
                    return self.paint();
                }
                // Not where they are already, nor a folder into itself.
                to_move.retain(|m| m.parent() != Some(to_dir.as_path()) && !to_dir.starts_with(m));
                if !to_move.is_empty() {
                    // Held Ctrl: copied, as on the desktop and other windows.
                    let cut = !e.state.contains(KeyButMask::CONTROL);
                    let count = to_move.len();
                    self.status = format!("{} {count} item(s) to {label}...", if cut { "Moving" } else { "Copying" });
                    self.transfer(to_move, to_dir, cut, format!("to {label}"))?;
                    if cut {
                        let cur = self.dir.clone();
                        self.go(cur)?;
                    }
                }
                return self.paint();
            }
            let hit = view::hit(self.w, self.h, &self.entries, self.scroll, px, py);
            match hit {
                Hit::Entry(dst_idx) if dst_idx != src_idx => {
                    if let (Some(src_e), Some(dst_e)) = (self.entries.get(src_idx), self.entries.get(dst_idx)) {
                        if dst_e.is_dir {
                            let mut to_move: Vec<PathBuf> = if self.selected_set.contains(&src_idx) && !self.selected_set.is_empty() {
                                self.selected_paths()
                            } else {
                                vec![self.dir.join(&src_e.real)]
                            };
                            if dst_e.real.eq_ignore_ascii_case("trash") || dst_e.name.eq_ignore_ascii_case("recycle bin") {
                                if !self.recycle(to_move)? {
                                    return Ok(());
                                }
                                let msg = ClientMessageEvent::new(32, self.root, self.ferro_refresh, [0; 5]);
                                let _ = self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT, msg);
                                let _ = self.conn.flush();
                                let cur = self.dir.clone();
                                self.go(cur)?;
                                return self.paint();
                            }
                            let to_dir = self.dir.join(&dst_e.real);
                            to_move.retain(|p| p != &to_dir && !to_dir.starts_with(p));
                            if to_move.is_empty() {
                                return self.paint();
                            }
                            let target_name = dst_e.name.clone();
                            let count = to_move.len();
                            self.status = format!("Moving {count} item(s) into '{target_name}'...");
                            self.transfer(to_move, to_dir, true, format!("into '{target_name}'"))?;
                        }
                    }
                }
                Hit::Up => {
                    if let Some(src_e) = self.entries.get(src_idx) {
                        if let Some(parent) = self.dir.parent() {
                            let to_dir = parent.to_path_buf();
                            let mut to_move: Vec<PathBuf> = if self.selected_set.contains(&src_idx) && !self.selected_set.is_empty() {
                                self.selected_paths()
                            } else {
                                vec![self.dir.join(&src_e.real)]
                            };
                            to_move.retain(|p| p != &to_dir && !to_dir.starts_with(p));
                            if to_move.is_empty() {
                                return self.paint();
                            }
                            let count = to_move.len();
                            self.status = format!("Moving {count} item(s) up...");
                            self.transfer(to_move, to_dir, true, "up".into())?;
                        }
                    }
                }
                _ => {}
            }
            return self.paint();
        }
        Ok(())
    }

    fn action(&mut self, action: MenuAction) -> Res<()> {
        match action {
            // Opened where it's clicked or pointed at, not here.
            MenuAction::Submenu(_) => {}
            MenuAction::Open => {
                if let Some(i) = self.selected {
                    self.open(i)?;
                }
            }
            MenuAction::CreateShortcut => {
                if let Some(i) = self.selected {
                    if let Some(e) = self.entries.get(i) {
                        let target = self.dir.join(&e.real);
                        self.shortcuts_on_desktop(&[target]);
                    }
                }
            }
            MenuAction::SendDesktop => {
                let paths = self.selected_paths();
                self.shortcuts_on_desktop(&paths);
                self.paint()?;
            }
            MenuAction::SendTo(n) => {
                let paths = self.selected_paths();
                if let Some((label, to)) = send_to_places().into_iter().nth(usize::from(n)) {
                    if !paths.is_empty() && to.is_dir() {
                        self.status = format!("Copying {} item(s) to {label}...", paths.len());
                        self.transfer(paths, to, false, String::new())?;
                    }
                }
            }
            MenuAction::IconSize(i) => self.set_icon_size(i)?,
            MenuAction::SortBy(col) => {
                let up = if self.sort.0 == col { self.sort.1 } else { col.starts_up() };
                self.set_sort((col, up));
            }
            MenuAction::SortUp(up) => self.set_sort((self.sort.0, up)),
            MenuAction::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                save_settings(self.show_hidden, view::icon_size(), self.sort, self.cbz_menu);
                self.status =
                    if self.show_hidden { "Showing hidden files and folders.".into() } else { "Hidden files and folders are now hidden.".into() };
                let cur = self.dir.clone();
                self.go(cur)?;
            }
            MenuAction::ToggleCbzMenu => {
                self.cbz_menu = !self.cbz_menu;
                save_settings(self.show_hidden, view::icon_size(), self.sort, self.cbz_menu);
                self.status = if self.cbz_menu {
                    "Add to CBZ is now in the right-click menu.".into()
                } else {
                    "Add to CBZ is no longer in the right-click menu.".into()
                };
                self.paint()?;
            }
            MenuAction::CbzFolder => {
                if let Some(path) = self.selected_path().filter(|p| p.is_dir()) {
                    self.make_cbz(None, path)?;
                }
            }
            MenuAction::CbzSelection => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    self.make_cbz(Some(paths), self.dir.clone())?;
                }
            }
            MenuAction::Install => {
                if let Some(path) = self.selected_path() {
                    self.install(&path)?;
                }
            }
            MenuAction::ExtractHere => {
                if let Some(path) = self.selected_path() {
                    self.extract(path)?;
                }
            }
            MenuAction::Cut | MenuAction::Copy => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    let cut = action == MenuAction::Cut;
                    if paths.len() == 1 {
                        let name = paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        self.status = format!("'{name}' {}: right-click a folder and Paste (Ctrl+V).", if cut { "cut" } else { "copied" });
                    } else {
                        self.status =
                            format!("{} items {}: right-click a folder and Paste (Ctrl+V).", paths.len(), if cut { "cut" } else { "copied" });
                    }
                    self.set_clipboard(paths, cut);
                    self.paint()?;
                }
            }
            MenuAction::Paste => {
                if let Some((from_paths, cut)) = self.get_clipboard() {
                    if self.is_my_computer {
                        return Ok(());
                    }
                    if cut {
                        self.clear_clipboard();
                    }
                    let dir = if let Some(i) = self.selected {
                        if self.entries.get(i).is_some_and(|e| e.is_dir) {
                            self.dir.join(&self.entries[i].real)
                        } else {
                            self.dir.clone()
                        }
                    } else {
                        self.dir.clone()
                    };
                    let count = from_paths.len();
                    let action = if cut { "Moving" } else { "Copying" };
                    self.status = format!("{action} {count} item(s)...");
                    self.transfer(from_paths, dir, cut, String::new())?;
                }
            }
            MenuAction::Rename => {
                if let Some(i) = self.selected {
                    if self.start_rename(i) {
                        return self.paint();
                    }
                }
            }
            // A drive in My Computer is never deleted, nor what's on it.
            MenuAction::Delete | MenuAction::DeleteForGood if self.is_my_computer => {}
            // Delete sends to the Recycle Bin at once (it can be got back
            // from there), but asks about what's on a removable drive;
            // Shift+Delete, and Delete on what's already in the Recycle Bin,
            // is for good and asks first.
            MenuAction::Delete if !self.dir.starts_with(ferro_associations::trash::dir()) => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    self.recycle(paths)?;
                }
                return Ok(());
            }
            MenuAction::Delete | MenuAction::DeleteForGood => {
                let paths = self.selected_paths();
                if paths.len() == 1 {
                    let path = paths[0].clone();
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let what = if path.is_dir() { "the folder" } else { "" };
                    let message = format!("Delete {what} '{name}' for good? It can't be got back.").replace("  ", " ");
                    ferro_ui::sound("ding");
                    self.prompt = Some((Prompt { message, input: None, notice: false, whole: false }, Asking::Delete(path)));
                    self.paint()?;
                } else if paths.len() > 1 {
                    let count = paths.len();
                    let message = format!("Delete these {count} items for good? They can't be got back.");
                    ferro_ui::sound("ding");
                    self.prompt = Some((Prompt { message, input: None, notice: false, whole: false }, Asking::DeleteMulti(paths)));
                    self.paint()?;
                }
            }
            MenuAction::AddToArchive => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    let mut args = vec!["--add".to_owned()];
                    args.extend(paths.iter().map(|p| p.to_string_lossy().into_owned()));
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    launch("ferro-archive", &args);
                }
            }
            MenuAction::Share => {
                // Files only: the box would refuse a folder anyway.
                let paths: Vec<PathBuf> = self.selected_paths().into_iter().filter(|p| !p.is_dir()).collect();
                if !paths.is_empty() {
                    let mut args = vec!["--".to_owned()];
                    args.extend(paths.iter().map(|p| p.to_string_lossy().into_owned()));
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    launch("/usr/local/bin/ferro-share", &args);
                }
            }
            MenuAction::Properties => {
                // Several selected: one sheet for them all, whose changes go to each.
                let many = if self.is_my_computer { Vec::new() } else { self.selected_paths() };
                if many.len() > 1 {
                    let quoted: Vec<String> = many.iter().map(|p| ferro_associations::shell_quote(&p.to_string_lossy())).collect();
                    launch("sh", &["-c", &format!("ferro-properties -- {}", quoted.join(" "))]);
                    return Ok(());
                }
                let path = if self.is_my_computer {
                    if let Some(i) = self.selected {
                        self.entries.get(i).map(|e| PathBuf::from(&e.real))
                    } else {
                        None
                    }
                } else if let Some(p) = self.selected_path() {
                    Some(p)
                } else {
                    Some(self.dir.clone())
                };
                if let Some(p) = path {
                    let cmd = format!("ferro-properties {}", ferro_associations::shell_quote(&p.to_string_lossy()));
                    launch("sh", &["-c", &cmd]);
                } else {
                    launch("ferro-system", &[]);
                }
            }
            MenuAction::EditUndo
            | MenuAction::EditCut
            | MenuAction::EditCopy
            | MenuAction::EditPaste
            | MenuAction::EditDelete
            | MenuAction::EditSelectAll => {
                if let Some((_, edit)) = &mut self.renaming {
                    match action {
                        MenuAction::EditUndo => edit.undo(),
                        MenuAction::EditCut => edit.cut(),
                        MenuAction::EditCopy => edit.copy(),
                        MenuAction::EditPaste => edit.paste(),
                        MenuAction::EditDelete => edit.delete(),
                        _ => edit.select_all(),
                    }
                }
            }
            MenuAction::NewFolder => {
                let mut name = "New Folder".to_string();
                let mut n = 1;
                while self.dir.join(&name).exists() {
                    n += 1;
                    name = format!("New Folder ({n})");
                }
                let made = std::fs::create_dir(self.dir.join(&name));
                self.go(self.dir.clone())?;
                match made {
                    Err(e) => self.tell(ops::explain("make", &name, &e))?,
                    // Named as it's made, as on Windows.
                    Ok(()) => return self.rename_new(&name),
                }
            }
            MenuAction::NewDocument => {
                let mut name = "New Text Document.txt".to_string();
                let mut n = 1;
                while self.dir.join(&name).exists() {
                    n += 1;
                    name = format!("New Text Document ({n}).txt");
                }
                let made = std::fs::write(self.dir.join(&name), "");
                self.go(self.dir.clone())?;
                match made {
                    Err(e) => self.tell(ops::explain("make", &name, &e))?,
                    Ok(()) => return self.rename_new(&name),
                }
            }
            MenuAction::Terminal => {
                let cwd = self.dir.display().to_string();
                let cmd = format!("cd {} && (ferro-terminal || lxterminal || xterm)", ferro_associations::shell_quote(&cwd));
                launch("sh", &["-c", &cmd]);
            }
            MenuAction::Find => self.ask_find()?,
            MenuAction::PlaceOpen => {
                if let Some((path, _, _)) = self.side_menu.take() {
                    self.go(path)?;
                }
            }
            MenuAction::NewWindow => {
                // Each folder (or drive) selected, in a window of its own:
                // to move things between, side by side.
                let folders: Vec<PathBuf> = if self.is_my_computer {
                    let picked: Vec<usize> =
                        if self.selected_set.is_empty() { self.selected.into_iter().collect() } else { self.selected_set.iter().copied().collect() };
                    picked.into_iter().filter_map(|i| self.entries.get(i)).map(|e| PathBuf::from(&e.real)).collect()
                } else {
                    self.selected_paths()
                };
                for f in folders.into_iter().filter(|f| f.is_dir()).take(8) {
                    launch("ferro-files", &[&f.to_string_lossy()]);
                }
            }
            MenuAction::PlaceNewWindow => {
                if let Some((path, _, _)) = self.side_menu.take() {
                    launch("ferro-files", &[&path.to_string_lossy()]);
                }
            }
            MenuAction::PlaceProperties => {
                if let Some((path, _, _)) = self.side_menu.take() {
                    if path == Path::new("My Computer") {
                        launch("ferro-system", &[]);
                    } else {
                        launch("sh", &["-c", &format!("ferro-properties {}", ferro_associations::shell_quote(&path.to_string_lossy()))]);
                    }
                }
            }
            MenuAction::PlaceRename => {
                let Some((path, name, _)) = self.side_menu.take() else { return Ok(()) };
                let message = format!("Its name on the side (the folder keeps its own), at most {} letters:", added::NAME_ROOM);
                self.prompt = Some((Prompt { message, input: Some(name), notice: false, whole: true }, Asking::PlaceRename(path)));
            }
            MenuAction::PlaceRemove => {
                let Some((path, name, _)) = self.side_menu.take() else { return Ok(()) };
                return self.change_side(|list| Ok(added::without(list, &path)), format!("'{name}' is off the side (the folder is as it was)."));
            }
            MenuAction::PlaceMove(up) => {
                let Some((path, _, _)) = self.side_menu.take() else { return Ok(()) };
                let done = if up { "Moved up the side." } else { "Moved down the side." };
                return self.change_side(|list| added::moved(list, &path, up, |p| p.is_dir()), done.into());
            }
            MenuAction::AddToSide => {
                let Some(path) = self.selected_path() else { return Ok(()) };
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                return self.change_side(|list| added::with(list, &path), format!("'{name}' is on the side now."));
            }
            MenuAction::ShareOnDrive | MenuAction::StopSharing => {
                let Some(path) = self.selected_path() else { return Ok(()) };
                let r = if action == MenuAction::ShareOnDrive { shared::share(&path) } else { shared::stop(&path) };
                match r {
                    Ok(done) => {
                        self.status = done;
                        return self.paint();
                    }
                    Err(why) => return self.tell(why),
                }
            }
            MenuAction::DriveRename | MenuAction::DriveFormat => {
                let Some((_, name, Some(drive))) = self.side_menu.take() else { return Ok(()) };
                let label = drives::drive_label(&drive.device);
                let room = drives::name_room(&drive.fstype);
                let (message, asking) = if action == MenuAction::DriveFormat {
                    (
                        format!("Format {name}? Everything on it will be erased, for good. The administrator's password is asked next. Its new name (at most {room} letters):"),
                        Asking::DriveFormat(drive),
                    )
                } else {
                    (format!("Rename {name}. Its new name (at most {room} letters):"), Asking::DriveRename(drive))
                };
                self.prompt = Some((Prompt { message, input: Some(label), notice: false, whole: true }, asking));
            }
            MenuAction::Refresh => {
                if let Some(q) = self.search.clone() {
                    self.start_find(q)?;
                } else if self.is_my_computer {
                    self.go_computer()?;
                } else {
                    let (drives, detected) = drives::system_drives_with_detected();
                    self.drives = drives;
                    self.detected_drives = detected;
                    self.go(self.dir.clone())?;
                }
            }
        }
        Ok(())
    }

    /// The folders added to the side, changed and kept; the side shown
    /// afresh, and `done` said (or why it couldn't be).
    fn change_side(&mut self, change: impl FnOnce(&[added::Added]) -> Result<Vec<added::Added>, String>, done: String) -> Res<()> {
        match added::change(change) {
            Ok(()) => {
                self.places = places();
                self.status = done;
                self.paint()
            }
            Err(why) => self.tell(why),
        }
    }

    fn selected_path(&self) -> Option<PathBuf> {
        if self.is_my_computer {
            return None;
        }
        self.selected.and_then(|i| self.entries.get(i)).map(|e| self.dir.join(&e.real))
    }

    /// Runs the program installer on `path`, in a terminal window.
    fn install(&mut self, path: &Path) -> Res<()> {
        let q = ferro_associations::shell_quote(&path.to_string_lossy());
        launch("sh", &["-c", &format!("ferro-programs --run 'Install a program' -- /usr/local/bin/ferro-installer {q}")]);
        Ok(())
    }

    /// Unpacks an archive beside itself, aside: a zip, 7z or rar through
    /// the Archive program (safely, with its progress in the status bar).
    fn extract(&mut self, path: PathBuf) -> Res<()> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.status = format!("Unpacking '{name}'...");
        let (rep, wake) = (self.report.clone(), self.wake);
        self.aside(move || {
            if ops::is_windowed_archive(&name) {
                let shown = name.clone();
                let said = ops::extract_with_archiver(&path, |pct| {
                    let _ = rep.send(Ok(format!("PROGRESS:{pct}%  Unpacking '{shown}'")));
                    #[cfg(unix)]
                    // SAFETY: writes one byte from a live buffer to our own pipe.
                    unsafe {
                        libc::write(wake, [1u8].as_ptr().cast(), 1);
                    }
                    #[cfg(not(unix))]
                    let _ = wake;
                });
                if let Some(said) = said {
                    return said;
                }
            }
            ops::extract_here(&path).map(|(said, _)| said)
        })
    }

    /// A comic book (.cbz), aside: of `pages` (the files selected) into
    /// `from`, the folder they're in; or, with `None`, of the pictures in
    /// folder `from`, beside it. Named after the folder either way.
    fn make_cbz(&mut self, pages: Option<Vec<PathBuf>>, from: PathBuf) -> Res<()> {
        let stem = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Comic".into());
        let (pages, into) = match pages {
            Some(p) => (ops::cbz_pages(&p), from.clone()),
            None => (ops::folder_pages(&from), from.parent().map_or_else(|| self.dir.clone(), Path::to_path_buf)),
        };
        if pages.is_empty() {
            return self.tell("There are no pictures to add (PNG, JPEG, GIF, WebP or BMP).".into());
        }
        self.status = format!("Making '{stem}.cbz'...");
        self.aside(move || ops::make_cbz(&pages, &into, &stem))
    }

    /// Copies (or moves, when `cut`) `from` into `to`, aside, with one
    /// progress figure for all of it in the status bar. `whither` ends the
    /// message ("to Desktop", "into 'Photos'").
    fn transfer(&mut self, from: Vec<PathBuf>, to: PathBuf, cut: bool, whither: String) -> Res<()> {
        let verb = if cut { "Moving" } else { "Copying" };
        let (rep, wake) = (self.report.clone(), self.wake);
        self.aside(move || {
            let said = ops::paste_all(&from, &to, cut, |pct, copied, total, what| {
                let msg = format!("PROGRESS:{pct}%  {verb} {what} ({} of {})", ops::human_size(copied), ops::human_size(total));
                let _ = rep.send(Ok(msg));
                #[cfg(unix)]
                // SAFETY: writes one byte from a live buffer to our own pipe.
                unsafe {
                    libc::write(wake, [1u8].as_ptr().cast(), 1);
                }
                #[cfg(not(unix))]
                let _ = wake;
            });
            match said {
                Ok(done) if !whither.is_empty() => Ok(format!("{} {whither}.", done.trim_end_matches('.'))),
                other => other,
            }
        })
    }

    /// Cancel: the copies running stop at their next piece (see ops::CANCEL).
    fn cancel(&mut self) -> Res<()> {
        ops::CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
        self.status = "Cancelling...".into();
        self.paint()
    }

    /// Runs slow work (copying to a USB stick can take minutes) on its own
    /// thread; the window is told when it's done.
    fn aside(&mut self, work: impl FnOnce() -> Result<String, String> + Send + 'static) -> Res<()> {
        let (report, wake) = (self.report.clone(), self.wake);
        self.busy += 1;
        std::thread::spawn(move || {
            let _ = report.send(work());
            #[cfg(unix)]
            // SAFETY: writes one byte from a live buffer to our own pipe.
            unsafe {
                libc::write(wake, [1u8].as_ptr().cast(), 1);
            }
            #[cfg(not(unix))]
            let _ = wake;
        });
        self.paint()
    }

    /// Delete: into the Recycle Bin at once; but what's on a removable
    /// drive can't go there (it's never copied onto the main drive), so for
    /// that, as on Windows 95, the question whether to delete it for good.
    /// Whether it went to the Recycle Bin (`false`: it's asking).
    fn recycle(&mut self, paths: Vec<PathBuf>) -> Res<bool> {
        let off = paths.iter().filter(|p| !ferro_associations::trash::can_take(p)).count();
        if off == 0 {
            let count = paths.len();
            self.status = format!("Moving {count} item(s) to Recycle Bin...");
            self.forget(&paths);
            self.aside(move || ops::to_recycle_bin(&paths))?;
            return Ok(true);
        }
        let message = if paths.len() == 1 {
            let name = paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            format!("'{name}' is on a removable drive, so it can't go to the Recycle Bin. Delete it for good? It can't be got back.")
        } else if off == paths.len() {
            format!("These {off} items are on a removable drive, so they can't go to the Recycle Bin. Delete them for good? They can't be got back.")
        } else {
            format!(
                "{off} of these items are on a removable drive, so they can't go to the Recycle Bin. Delete those for good? They can't be got back."
            )
        };
        ferro_ui::sound("ding");
        self.prompt = Some((Prompt { message, input: None, notice: false, whole: false }, Asking::OffDrive(paths)));
        self.paint()?;
        Ok(false)
    }

    /// Nothing chosen any more, nor on the clipboard, of what's going.
    fn forget(&mut self, paths: &[PathBuf]) {
        self.selected = None;
        self.selected_set.clear();
        if self.clipboard.as_ref().is_some_and(|(p, _)| paths.contains(p)) {
            self.clipboard = None;
        }
    }

    /// What the work aside said, now it's done.
    fn finished(&mut self) -> Res<()> {
        self.take_thumbnails();
        // A folder opened aside: shown if it's still the one asked for.
        let mut opened = None;
        while let Ok((gen, dir, said)) = self.listing_rx.try_recv() {
            if gen == self.listing_gen {
                opened = Some((dir, said));
            }
        }
        match opened {
            Some((dir, Ok(entries))) => {
                if dir != self.dir {
                    self.status.clear();
                }
                if let Some(q) = &self.search {
                    self.status = match entries.len() {
                        0 => format!("Nothing found for '{q}'."),
                        search::MOST.. => format!("The first {} found for '{q}'.", search::MOST),
                        n => format!("{n} found for '{q}'. Backspace goes back to the folder."),
                    };
                }
                self.show(dir, entries)?;
            }
            Some((_, Err(why))) => self.tell(why)?,
            None => {}
        }
        let mut failed = None;
        let mut reload = false;
        while let Ok(said) = self.reports.try_recv() {
            match said {
                Ok(done) if done.starts_with("PROGRESS:") => {
                    if ops::CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
                        continue;
                    }
                    if let Some(msg) = done.strip_prefix("PROGRESS:") {
                        self.status = msg.to_string();
                    }
                }
                Ok(done) => {
                    self.busy = self.busy.saturating_sub(1);
                    self.status = done;
                    reload = true;
                }
                Err(why) => {
                    self.busy = self.busy.saturating_sub(1);
                    failed = Some(why);
                    reload = true;
                }
            }
        }
        if reload {
            // Drives may have come or gone (formatted, renamed).
            self.places = places();
            if self.is_my_computer {
                self.go_computer()?;
            } else if let Some(q) = self.search.clone() {
                self.start_find(q)?;
            } else {
                self.go(self.dir.clone())?;
            }
        } else {
            self.paint()?;
        }
        if let Some(why) = failed {
            self.tell(why)?;
        }
        Ok(())
    }

    /// Find: asks what to look for.
    fn ask_find(&mut self) -> Res<()> {
        if self.is_my_computer {
            return Ok(());
        }
        let message = "Find names and tags in this folder and the ones in it. tag:anime looks in tags only.".to_owned();
        self.prompt = Some((Prompt { message, input: Some(self.last_find.clone()), notice: false, whole: false }, Asking::Find));
        self.paint()
    }

    /// Looks for `query` in this folder and the ones in it, aside; what's
    /// found is shown in place of what's in the folder (`finished`).
    fn start_find(&mut self, query: String) -> Res<()> {
        use std::sync::atomic::Ordering;
        self.listing_gen += 1;
        let gen = self.listing_gen;
        let at = self.search_gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.last_find.clone_from(&query);
        self.search = Some(query.clone());
        self.status = format!("Looking for '{query}'...");
        let (tx, wake, current, hidden, dir) = (self.listing_tx.clone(), self.wake, self.search_gen.clone(), self.show_hidden, self.dir.clone());
        std::thread::spawn(move || {
            let found = search::find(&dir, &search::parse(&query), hidden, &current, at);
            if current.load(Ordering::Relaxed) != at {
                return;
            }
            let _ = tx.send((gen, dir, Ok(found)));
            #[cfg(unix)]
            // SAFETY: writes one byte from a live buffer to our own pipe.
            unsafe {
                libc::write(wake, [1u8].as_ptr().cast(), 1);
            }
            #[cfg(not(unix))]
            let _ = wake;
        });
        self.paint()
    }

    /// No longer showing what Find found (or still looking).
    fn stop_find(&mut self) {
        self.search_gen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.search = None;
    }

    /// The tags of the one file selected (none if it's not one file, or it
    /// has none). Read from the file, kept until it changes.
    fn selected_tags(&self) -> Vec<String> {
        let one = match (self.selected_set.len(), self.selected) {
            (0, Some(i)) => Some(i),
            (1, _) => self.selected_set.iter().next().copied(),
            _ => None,
        };
        let Some(e) = one.and_then(|i| self.entries.get(i)).filter(|e| !e.is_dir && !self.is_my_computer) else { return Vec::new() };
        let path = self.dir.join(&e.real);
        if ferro_meta::tags::kind(&path).is_none() {
            return Vec::new();
        }
        let Ok(meta) = std::fs::metadata(&path) else { return Vec::new() };
        let (changed, size) = (meta.modified().unwrap_or(std::time::UNIX_EPOCH), meta.len());
        let mut kept = self.sel_tags.borrow_mut();
        if let Some((p, c, n, tags)) = kept.as_ref() {
            if *p == path && *c == changed && *n == size {
                return tags.clone();
            }
        }
        let tags = ferro_meta::tags::read_tags(&path);
        *kept = Some((path, changed, size, tags.clone()));
        tags
    }

    /// Out of a drive about to be formatted or renamed (it's unmounted for
    /// that): to My Computer, if this window is on it.
    fn leave_drive(&mut self, drive: &drives::Erasable) -> Res<()> {
        let on_it = drives::detect_drives().into_iter().any(|d| d.erasable.as_ref() == Some(drive) && self.dir.starts_with(&d.path));
        if on_it && !self.is_my_computer {
            self.go_computer()?;
        }
        Ok(())
    }

    /// Says what went wrong, in a box that waits for OK.
    fn tell(&mut self, mut why: String) -> Res<()> {
        self.status.clear();
        // A Linux drive (ext4 and the like) belongs to whoever made it.
        if why.contains("permission") && self.dir.starts_with("/media") {
            why.push_str(" If this is a Linux drive, an administrator can give it to you in Terminal: sudo chown -R $USER on its folder.");
        }
        ferro_ui::sound("error");
        self.prompt = Some((Prompt { message: why, input: None, notice: true, whole: false }, Asking::Nothing));
        self.paint()
    }

    /// Yes/OK (`true`) or No/Cancel on the prompt.
    fn answer(&mut self, yes: bool) -> Res<()> {
        let Some((prompt, asking)) = self.prompt.take() else { return Ok(()) };
        if yes {
            match asking {
                Asking::Delete(path) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.status = format!("Deleting '{name}'...");
                    self.selected = None;
                    self.selected_set.clear();
                    if self.clipboard.as_ref().is_some_and(|(p, _)| *p == path) {
                        self.clipboard = None;
                    }
                    return self.aside(move || ops::delete(&path));
                }
                Asking::DeleteMulti(paths) => {
                    let count = paths.len();
                    self.status = format!("Deleting {count} items...");
                    self.selected = None;
                    self.selected_set.clear();
                    self.clipboard = None;
                    return self.aside(move || {
                        for p in &paths {
                            ops::delete(p)?;
                        }
                        Ok(format!("Deleted {count} items"))
                    });
                }
                Asking::OffDrive(paths) => {
                    self.status = match paths.as_slice() {
                        [one] => format!("Deleting '{}'...", one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                        _ => format!("Deleting {} items...", paths.len()),
                    };
                    self.forget(&paths);
                    return self.aside(move || ops::recycle_or_delete(&paths));
                }
                Asking::Nothing => {}
                Asking::Find => {
                    let typed = prompt.input.unwrap_or_default();
                    if !search::parse(&typed).is_empty() {
                        return self.start_find(typed.trim().to_owned());
                    }
                }
                Asking::DriveRename(drive) | Asking::DriveFormat(drive)
                    if drives::check_drive_name(prompt.input.as_deref().unwrap_or("").trim(), &drive.fstype).is_err() =>
                {
                    let why = drives::check_drive_name(prompt.input.as_deref().unwrap_or("").trim(), &drive.fstype).unwrap_err();
                    return self.tell(why);
                }
                Asking::DriveRename(drive) => {
                    let name = prompt.input.unwrap_or_default().trim().to_owned();
                    self.status = format!("Renaming the drive to {name}...");
                    self.leave_drive(&drive)?;
                    return self.aside(move || drives::change_drive("label", &drive, &name).map(|()| format!("Renamed the drive {name}")));
                }
                Asking::DriveFormat(drive) => {
                    let name = prompt.input.unwrap_or_default().trim().to_owned();
                    self.status = "Formatting the drive...".into();
                    self.leave_drive(&drive)?;
                    self.clipboard = None;
                    return self.aside(move || drives::change_drive("format", &drive, &name).map(|()| format!("Formatted the drive: {name}")));
                }
                Asking::PlaceRename(path) => {
                    let name = prompt.input.unwrap_or_default();
                    let done = format!("It's '{}' on the side now.", name.trim());
                    return self.change_side(|list| added::renamed(list, &path, &name), done);
                }
                Asking::Rename(path) => {
                    let new_name = prompt.input.unwrap_or_default();
                    let said = ops::rename(&path, &new_name);
                    let dir = self.dir.clone();
                    self.go(dir)?;
                    match said {
                        Ok(done) => self.status = done,
                        Err(why) => return self.tell(why),
                    }
                    // The renamed one stays chosen.
                    self.selected = self.entries.iter().position(|e| e.real == new_name.trim()).or(self.selected);
                }
            }
        }
        self.paint()
    }

    /// A key: the prompt's first, then the folder's.
    fn key(&mut self, e: &KeyPressEvent) -> Res<()> {
        let ctrl = e.state.contains(KeyButMask::CONTROL);
        if let Some(edit) = &mut self.address {
            let shift = e.state.contains(KeyButMask::SHIFT);
            return match edit.key(self.keymap.typed(e), ctrl, shift) {
                ferro_ui::Edit::Done => {
                    let typed = edit.text().to_owned();
                    self.address = None;
                    self.go_typed(&typed)
                }
                ferro_ui::Edit::Cancel => {
                    self.address = None;
                    self.paint()
                }
                ferro_ui::Edit::Changed => self.paint(),
                ferro_ui::Edit::Ignored => Ok(()),
            };
        }
        // Ctrl+L or Alt+D: to the address, to type one (as on Windows).
        let alt = e.state.contains(KeyButMask::MOD1);
        if self.renaming.is_none() && ((ctrl && e.detail == KEY_L) || (alt && e.detail == KEY_D)) {
            self.address = Some(ferro_ui::TextEdit::new(&self.shown_path()));
            return self.paint();
        }
        if let Some((_, edit)) = &mut self.renaming {
            let shift = e.state.contains(KeyButMask::SHIFT);
            return match edit.key(self.keymap.typed(e), ctrl, shift) {
                ferro_ui::Edit::Done => self.commit_rename(),
                ferro_ui::Edit::Cancel => {
                    self.renaming = None;
                    self.paint()
                }
                ferro_ui::Edit::Changed => self.paint(),
                ferro_ui::Edit::Ignored => Ok(()),
            };
        }
        // Esc with nothing open to close stops the copy running.
        if self.prompt.is_none() && self.menu.is_none() && ops::transferring() && self.keymap.typed(e) == ferro_ui::Key::Escape {
            return self.cancel();
        }
        if let Some((prompt, _)) = &mut self.prompt {
            if let Some(yes) = ferro_ui::dialog_answer(self.keymap.typed(e)) {
                return self.answer(yes);
            }
            match (e.detail, self.keymap.typed(e)) {
                (_, ferro_ui::Key::Char('y' | 'Y')) if prompt.input.is_none() && !prompt.notice => return self.answer(true),
                (_, ferro_ui::Key::Char('n' | 'N')) if prompt.input.is_none() => return self.answer(false),
                (_, ferro_ui::Key::Backspace) => {
                    if let Some(t) = &mut prompt.input {
                        if std::mem::take(&mut prompt.whole) {
                            t.clear();
                        } else {
                            t.pop();
                        }
                    }
                }
                (_, ferro_ui::Key::Char(c)) if !c.is_control() && !ctrl => {
                    if let Some(t) = &mut prompt.input {
                        if std::mem::take(&mut prompt.whole) {
                            t.clear();
                        }
                        if t.len() < 255 {
                            t.push(c);
                        }
                    }
                }
                _ => return Ok(()),
            }
            return self.paint();
        }
        if self.menu.take().is_some() && e.detail == KEY_ESCAPE {
            return self.paint();
        }
        match e.detail {
            KEY_BACKSPACE => self.up()?,
            KEY_RETURN | KEY_KP_ENTER => {
                if let Some(i) = self.selected {
                    self.open(i)?;
                }
            }
            KEY_DELETE if e.state.contains(KeyButMask::SHIFT) => self.action(MenuAction::DeleteForGood)?,
            KEY_DELETE => self.action(MenuAction::Delete)?,
            KEY_F2 => self.action(MenuAction::Rename)?,
            KEY_F5 => self.action(MenuAction::Refresh)?,
            KEY_F if ctrl && !self.is_my_computer => self.action(MenuAction::Find)?,
            KEY_C if ctrl => self.action(MenuAction::Copy)?,
            KEY_X if ctrl => self.action(MenuAction::Cut)?,
            KEY_V if ctrl => self.action(MenuAction::Paste)?,
            _ if ctrl && matches!(self.keymap.typed(e), ferro_ui::Key::Char('+' | '=')) => self.set_icon_size(view::icon_size() + 1)?,
            _ if ctrl && matches!(self.keymap.typed(e), ferro_ui::Key::Char('-')) => {
                self.set_icon_size(view::icon_size().saturating_sub(1))?;
            }
            _ if ctrl && matches!(self.keymap.typed(e), ferro_ui::Key::Char('h' | 'H')) => {
                self.action(MenuAction::ToggleHidden)?;
            }
            KEY_A if ctrl => {
                self.selected_set.clear();
                for i in 0..self.entries.len() {
                    self.selected_set.insert(i);
                }
                if !self.entries.is_empty() {
                    self.selected = Some(0);
                }
                self.paint()?;
            }
            KEY_LEFT | KEY_RIGHT | KEY_UP | KEY_DOWN if !self.entries.is_empty() => {
                let (n, cols) = (self.entries.len(), view::columns(self.w));
                self.selected = Some(match (self.selected, e.detail) {
                    (None, _) => 0,
                    (Some(i), KEY_LEFT) => i.saturating_sub(1),
                    (Some(i), KEY_RIGHT) => (i + 1).min(n - 1),
                    (Some(i), KEY_UP) => i.checked_sub(cols).unwrap_or(i),
                    (Some(i), _) => {
                        if i + cols < n {
                            i + cols
                        } else {
                            i
                        }
                    }
                });
                // What the keys reach is what's selected, as a click would
                // make it: the bar at the bottom tells of it.
                self.selected_set.clear();
                self.selected_set.extend(self.selected);
                self.status.clear();
                // Keep it in sight.
                let row = self.selected.unwrap_or(0) / cols;
                let most = view::max_scroll(self.w, self.h, n);
                let visible = view::visible_rows(self.h);
                if row < self.scroll {
                    self.scroll = row;
                } else if row >= self.scroll + visible {
                    self.scroll = (row + 1 - visible).min(most);
                }
                self.paint()?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// The pipe the work aside wakes the window through: (read end, write end).
#[cfg(unix)]
fn wake_pipe() -> Res<(i32, i32)> {
    let mut fds = [0i32; 2];
    // SAFETY: `fds` has room for the two descriptors pipe2 fills in.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((fds[0], fds[1]))
}

#[cfg(not(unix))]
fn wake_pipe() -> Res<(i32, i32)> {
    Ok((-1, -1))
}

thread_local! {
    // The kernel's list of mounts, open: it says when a drive is mounted or
    // taken away (POLLPRI), and reading it again is what it waits for.
    static MOUNTS: std::cell::RefCell<Option<std::fs::File>> = std::cell::RefCell::new(std::fs::File::open("/proc/self/mounts").ok());
    static MOUNTS_CHANGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a drive was mounted or taken away since last asked.
fn mounts_changed() -> bool {
    MOUNTS_CHANGED.with(|c| c.replace(false))
}

/// Sleeps until the X server has something, the pipe is written to or the
/// mounts change; `true` (with the pipe emptied) for the pipe. A change of
/// mounts is kept for `mounts_changed`.
#[cfg(unix)]
fn wait_for(conn: &RustConnection, wake_read: i32, timeout_ms: i32) -> bool {
    use std::io::{Read, Seek};
    use std::os::fd::AsRawFd;
    let mounts_fd = MOUNTS.with(|m| m.borrow().as_ref().map_or(-1, |f| f.as_raw_fd()));
    let mut fds = [
        libc::pollfd { fd: conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: wake_read, events: libc::POLLIN, revents: 0 },
        libc::pollfd { fd: mounts_fd, events: libc::POLLPRI, revents: 0 },
    ];
    // SAFETY: `fds` is three valid pollfd entries for the length given (a
    // negative fd is left out by poll).
    let n = unsafe { libc::poll(fds.as_mut_ptr(), 3, timeout_ms) };
    if n > 0 && fds[2].revents & (libc::POLLPRI | libc::POLLERR) != 0 {
        MOUNTS.with(|m| {
            if let Some(f) = m.borrow_mut().as_mut() {
                let _ = f.rewind();
                let _ = f.read_to_end(&mut Vec::new());
            }
        });
        MOUNTS_CHANGED.with(|c| c.set(true));
    }
    if n <= 0 || fds[1].revents == 0 {
        return false;
    }
    let mut buf = [0u8; 64];
    // SAFETY: reads into a live buffer of the size given; non-blocking.
    while unsafe { libc::read(wake_read, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    true
}

#[cfg(not(unix))]
fn wait_for(conn: &RustConnection, _: i32, _: i32) -> bool {
    let _ = conn;
    std::thread::sleep(std::time::Duration::from_millis(50));
    true
}

/// Whether this account may make things in `dir`.
#[allow(dead_code)]
fn writable(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut c = dir.as_os_str().as_bytes().to_vec();
        c.push(0);
        // SAFETY: `c` is a NUL-terminated path that lives through the call.
        unsafe { libc::access(c.as_ptr().cast(), libc::W_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        true
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ferro-files: {e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    // `ferro-files --extract ARCHIVE`: unpacked beside itself, no window (the
    // desktop opens a zip this way).
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `ferro-files --empty-recycle-bin`: written over and deleted, no window
    // (the desktop's Recycle Bin menu).
    if matches!(args.as_slice(), [flag] if flag == "--empty-recycle-bin") {
        return ferro_associations::trash::empty().map_err(|e| format!("Couldn't empty the Recycle Bin: {e}").into());
    }
    // `ferro-files --bus`: the session bus started it, to show folders for
    // other programs. `--is-folder ADDRESS`: whether that's one (xdg-open).
    #[cfg(unix)]
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--bus"] => return bus::serve().map_err(Into::into),
        ["--is-folder", address] => std::process::exit(i32::from(!bus::path_of(address).is_some_and(|p| p.is_dir()))),
        _ => {}
    }
    if let [flag, archive] = args.as_slice() {
        if flag == "--extract" {
            return ops::extract_here(Path::new(archive)).map(|_| ()).map_err(Into::into);
        }
    }
    // `ferro-files --delete PATH`: its folder, asking about it as Delete
    // does (the desktop's way to delete what's on a removable drive).
    let delete = match args.as_slice() {
        [flag, path] if flag == "--delete" => Some(PathBuf::from(path)),
        _ => None,
    };
    let (drives, detected) = drives::system_drives_with_detected();
    // `ferro-files --select PATH`: the folder it's in, with it selected (a
    // folder too, which without this is opened itself).
    let select = match args.as_slice() {
        [flag, path] if flag == "--select" => Some(PathBuf::from(path)),
        _ => None,
    };
    let raw_arg = match delete.as_ref().or(select.as_ref()) {
        Some(p) => p.parent().or(Some(p)).map(|d| d.to_string_lossy().into_owned()),
        None => std::env::args().nth(1),
    };
    // Another program's `file:///home/you/Documents` is that folder.
    #[cfg(unix)]
    let raw_arg = raw_arg.map(|a| if a.starts_with("file:") { bus::path_of(&a).map_or(a, |p| p.to_string_lossy().into_owned()) } else { a });
    let open_my_computer = match &raw_arg {
        None => true,
        Some(a) => a == "My Computer" || a == "::",
    };
    // The view chosen last time (icon size, or Details), wherever it opens.
    view::set_icon_size(load_icon_size());
    let start = raw_arg.map(|a| if ferro_path::is_windows_path(&a) { drives.to_posix(&a).unwrap_or(a) } else { a });

    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = conn.setup().roots[screen_num].clone();
    let win = conn.generate_id()?;
    let (w, h) = (520, 360);
    let events = EventMask::EXPOSURE
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::BUTTON_MOTION
        | EventMask::POINTER_MOTION
        | EventMask::KEY_PRESS
        | EventMask::STRUCTURE_NOTIFY;
    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        0,
        0,
        w as u16,
        h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        // White, as the files are drawn on: what a resize uncovers shows that
        // until it's drawn, not the frame's gray.
        &CreateWindowAux::new().background_pixel(screen.white_pixel).event_mask(events),
    )?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;
    let atom = |name: &str| -> Res<Atom> { Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom) };
    let (wm_protocols, wm_delete) = (atom("WM_PROTOCOLS")?, atom("WM_DELETE_WINDOW")?);
    let (net_wm_name, utf8_string) = (atom("_NET_WM_NAME")?, atom("UTF8_STRING")?);
    let (ferro_current_dir, ferro_refresh) = (atom("_FERRO_CURRENT_DIR")?, atom("_FERRO_REFRESH")?);
    let ferro_recycle_bin = atom("_FERRO_RECYCLE_BIN")?;
    let ferro_desktop_folders = atom("_FERRO_DESKTOP_FOLDERS")?;
    let (wake_read, wake) = wake_pipe()?;
    let keymap = ferro_ui::Keymap::load(&conn)?;
    let (report, reports) = channel();
    let (thumbs_tx, thumbs_rx) = channel();
    let (listing_tx, listing_rx) = channel();
    // The window manager's Close button asks us to close, instead of
    // cutting the connection.
    conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete])?;
    // One class for every folder window, so the desktop remembers one size
    // for them all (whichever was resized last), never which folder it was.
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"ferro-files\0ferro-files\0")?;
    let mut window = Window {
        win,
        root: screen.root,
        gc,
        depth: screen.root_depth,
        net_wm_name,
        utf8_string,
        ferro_current_dir,
        ferro_refresh,
        ferro_recycle_bin,
        ferro_desktop_folders,
        xdnd: ferro_ui::xdnd::Atoms::new(&conn)?,
        ferro_place: atom("_FERRO_PLACE")?,
        screen: screen.clone(),
        drag_icon: None,
        w,
        h,
        drives,
        detected_drives: detected,
        is_my_computer: false,
        dir: PathBuf::new(),
        entries: Vec::new(),
        selected: None,
        selected_set: std::collections::HashSet::new(),
        rubberband: None,
        rubber_scroll: 0,
        renaming: None,
        rename_drag: false,
        rename_armed: None,
        sort: load_sort(),
        rename_soon: None,
        places: places(),
        address: None,
        show_hidden: load_show_hidden(),
        cbz_menu: load_cbz_menu(),
        scroll: 0,
        last_click: (0, None),
        menu: None,
        thumbnails: std::collections::HashMap::new(),
        thumbs_dir: PathBuf::new(),
        thumbs_asked: std::collections::HashSet::new(),
        thumbs_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        thumbs_tx,
        thumbs_rx,
        keymap,
        clipboard: None,
        drag_start: None,
        dragging: None,
        drag_pos: None,
        drag_target: None,
        drag_place: None,
        ferro_folders: atom("_FERRO_FOLDERS")?,
        folders_published: std::cell::RefCell::new(String::new()),
        drag_scroll: None,
        want_paint: false,
        dirty: None,
        status: String::new(),
        status_shown: std::cell::RefCell::new((String::new(), None, 0)),
        prompt: None,
        side_menu: None,
        wake,
        report,
        reports,
        busy: 0,
        listing_tx,
        listing_rx,
        listing_gen: 0,
        search: None,
        search_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        last_find: String::new(),
        sel_tags: std::cell::RefCell::new(None),
        conn,
    };
    window.conn.map_window(win)?;
    if open_my_computer {
        window.go_computer()?;
    } else {
        // A file (Open file location): its folder, with it selected.
        window.go_typed(&start.unwrap_or_else(|| "/".into()))?;
    }
    if let Some(name) = select.as_ref().and_then(|p| p.file_name()) {
        window.select_named(&name.to_string_lossy());
        window.paint()?;
    }
    if let Some(path) = delete {
        window.recycle(vec![path])?;
    }

    // A resize sends a stream of size changes: drawn once they stop coming,
    // not once per step (the whole window goes to the X server each time).
    let mut repaint = false;
    loop {
        let Some(event) = window.conn.poll_for_event()? else {
            let part = window.dirty.take();
            if std::mem::take(&mut repaint) | std::mem::take(&mut window.want_paint) {
                window.paint()?;
            } else if let Some(r) = part {
                window.paint_part(Some(r))?;
            }
            // Nothing from the server: sleep until it sends something, or
            // the work aside says it's done.
            window.conn.flush()?;
            let timeout = window.rename_soon.map(|(_, at)| at.saturating_duration_since(std::time::Instant::now()).as_millis() as i32);
            if wait_for(&window.conn, wake_read, timeout.unwrap_or(-1)) {
                window.finished()?;
            }
            // A drive mounted or taken away: down the left, and in My
            // Computer, as it is now.
            if mounts_changed() {
                window.places = places();
                if window.is_my_computer {
                    window.go_computer()?;
                }
                window.want_paint = true;
            }
            if let Some((i, at)) = window.rename_soon {
                if std::time::Instant::now() >= at {
                    window.rename_soon = None;
                    if window.renaming.is_none() && window.selected == Some(i) && window.start_rename(i) {
                        window.paint()?;
                    }
                }
            }
            continue;
        };
        match event {
            Event::Expose(e) if e.count == 0 => repaint = true,
            Event::ConfigureNotify(e) => {
                let (nw, nh) = (i32::from(e.width), i32::from(e.height));
                if (nw, nh) != (window.w, window.h) {
                    (window.w, window.h) = (nw, nh);
                    window.scroll = window.scroll.min(view::max_scroll(nw, nh, window.entries.len()));
                    repaint = true;
                }
            }
            Event::ButtonPress(e) => window.click(&e)?,
            Event::ButtonRelease(e) => window.release(&e)?,
            Event::MotionNotify(e) => window.motion(&e)?,
            Event::KeyPress(e) => window.key(&e)?,
            Event::ClientMessage(e) if e.type_ == wm_protocols && e.data.as_data32()[0] == wm_delete => return Ok(()),
            Event::ClientMessage(e) if e.type_ == ferro_refresh && !window.is_my_computer => {
                let d = window.dir.clone();
                window.go(d)?;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cbz_menu_setting_is_off_unless_turned_on() {
        assert!(!super::flag_in("", "cbz_menu"));
        assert!(!super::flag_in("# FerroOS File Explorer Settings\nshow_hidden = true\n", "cbz_menu"));
        assert!(!super::flag_in("cbz_menu = false\n", "cbz_menu"));
        assert!(!super::flag_in("cbz_menu = maybe\n", "cbz_menu"));
        assert!(super::flag_in("cbz_menu = true\n", "cbz_menu"));
        assert!(super::flag_in("show_hidden = false\ncbz_menu=TRUE\n", "cbz_menu"));
        // Saving any other setting keeps it.
        let text = super::settings_text(true, 2, (super::view::Col::Name, true), true);
        assert!(super::flag_in(&text, "cbz_menu") && super::flag_in(&text, "show_hidden"));
        assert!(!super::flag_in(&super::settings_text(false, 1, (super::view::Col::Name, true), false), "cbz_menu"));
    }

    #[test]
    fn drive_places_without_their_size() {
        assert_eq!(super::without_size("server 931.5G"), "server");
        assert_eq!(super::without_size("VeraCrypt Volume 1G"), "VeraCrypt Volume");
        assert_eq!(super::without_size("Removable Disk 14,9G"), "Removable Disk");
        assert_eq!(super::without_size("Network share"), "Network share");
        assert_eq!(super::without_size("Photos 2024"), "Photos 2024");
        assert_eq!(super::without_size("CD-ROM Drive"), "CD-ROM Drive");
    }

    #[test]
    fn drops_find_the_desktop_folder_under_the_pointer() {
        let dir = std::env::temp_dir().join(format!("ferro-desk-{}", std::process::id()));
        let inside = dir.join("Two Words");
        std::fs::create_dir_all(&inside).unwrap();
        let list = format!("20 20 64 64 /nonexistent-ferro-folder\n100 200 64 64 {}\n", inside.display());
        assert_eq!(super::folder_at(&list, 120, 230), Some(inside.clone()));
        assert_eq!(super::folder_at(&list, 30, 30), None, "a folder that's gone");
        assert_eq!(super::folder_at(&list, 99, 230), None);
        assert_eq!(super::folder_at("garbage\n1 2 x 4 /tmp\n", 1, 2), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
