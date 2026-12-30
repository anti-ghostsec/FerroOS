//! ferro-screensaver: Retro Windows 95 Screensavers (Flying Stars, Green Rain, Digital Rain, Creepy Maze, Blank).

mod matrix;
mod maze;
mod rain;
mod stars;

use ferro_gfx::Surface;
use ferro_ui::Res;
use matrix::MatrixRain;
use maze::Maze;
use rain::Rain;
use stars::Starfield;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Stars,
    Matrix,
    Rain,
    Maze,
    Blank,
}

/// The gate (ferro-xgate) starts this itself, as it does the window
/// manager: the lock takes the keyboard and the mouse over the program that
/// was in use, which an ordinary program may not do. So unless the gate
/// started it, it asks the gate to. Where there's no gate (or as root, at
/// the logon screen), `ferro-xgate run` isn't needed or just starts it.
#[cfg(unix)]
fn through_the_gate() {
    use std::os::unix::process::CommandExt;
    const GATE: &str = "/usr/local/bin/ferro-xgate";
    const ME: &str = "/usr/local/bin/ferro-screensaver";
    // SAFETY: geteuid only reads this process's user.
    let root = unsafe { libc::geteuid() } == 0;
    if std::env::var_os("FERRO_XGATE_RUN").is_some() {
        // The programs it starts are started as any other: not theirs to inherit.
        std::env::remove_var("FERRO_XGATE_RUN");
    } else if std::env::args().any(|a| a == "--lock")
        && !root
        && std::path::Path::new(GATE).exists()
        && std::env::current_exe().is_ok_and(|e| e.as_os_str() == ME)
    {
        // (Comes back only if the gate's program couldn't be run.)
        let _ = std::process::Command::new(GATE).arg("run").arg(ME).args(std::env::args_os().skip(1)).exec();
    }
    // No other program may take it over (debug it) to use what the gate
    // lets it do, or to read what's typed into it. Its /proc files then
    // being root's say so.
    // SAFETY: only changes a flag of this process.
    unsafe {
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
    }
}

fn main() {
    #[cfg(unix)]
    through_the_gate();
    let args: Vec<String> = std::env::args().collect();
    let mut mode = Mode::Stars;
    let mut lock = false;
    let mut preview_size: Option<(i32, i32)> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--matrix" | "matrix" => mode = Mode::Matrix,
            "--rain" | "rain" => mode = Mode::Rain,
            "--maze" | "maze" => mode = Mode::Maze,
            "--blank" | "blank" => mode = Mode::Blank,
            "--stars" | "stars" => mode = Mode::Stars,
            "--lock" => lock = true,
            "--preview" if i + 2 < args.len() => {
                if let (Ok(pw), Ok(ph)) = (args[i + 1].parse::<i32>(), args[i + 2].parse::<i32>()) {
                    preview_size = Some((pw, ph));
                    i += 2;
                }
            }
            _ => {}
        }
        i += 1;
    }

    if let Err(e) = run(mode, lock, preview_size) {
        eprintln!("ferro-screensaver: {e}");
        // Not 0: as the lock, success means the password was given, and
        // whoever started it (Win+L) asks for it itself on anything else.
        std::process::exit(1);
    }
}

fn run(mode: Mode, lock: bool, preview: Option<(i32, i32)>) -> Res<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];

    let (mut w, mut h) = preview.unwrap_or((screen.width_in_pixels as i32, screen.height_in_pixels as i32));

    let win = conn.generate_id()?;
    let gc = conn.generate_id()?;

    let values = CreateWindowAux::new()
        .background_pixel(screen.black_pixel)
        .override_redirect(if preview.is_none() { 1 } else { 0 })
        .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS | EventMask::POINTER_MOTION | EventMask::VISIBILITY_CHANGE);

    conn.create_window(screen.root_depth, win, screen.root, 0, 0, w as u16, h as u16, 0, WindowClass::INPUT_OUTPUT, screen.root_visual, &values)?;

    let title = "Screensaver";
    let wm_protocols = conn.intern_atom(false, b"WM_PROTOCOLS")?.reply()?.atom;
    let wm_delete = conn.intern_atom(false, b"WM_DELETE_WINDOW")?.reply()?.atom;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete])?;

    conn.create_gc(gc, win, &CreateGCAux::new())?;
    if preview.is_none() {
        // A program that opens while it's up opens behind it.
        ferro_ui::watch_stacking(&conn, screen.root)?;
    }
    conn.map_window(win)?;
    conn.flush()?;
    let locking = lock && preview.is_none();
    if locking && !ferro_ui::grab_input(&conn, win, EventMask::BUTTON_PRESS | EventMask::POINTER_MOTION)? {
        // Without the keyboard, the desktop underneath could still be
        // typed into: go straight to the password box, which grabs too.
        wake_up(&conn, true)?;
        return Ok(());
    }

    let mut matrix_rain = MatrixRain::new(w);
    // Another rain, another maze each time.
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos());
    let mut starfield = Starfield::new(w, h, seed);
    let mut maze = (mode == Mode::Maze).then(|| Maze::new(seed));
    let mut rain = (mode == Mode::Rain).then(|| Rain::new(w, h, seed));

    let mut surface = Surface::new(w as usize, h as usize);
    let mut size = if preview.is_none() { ferro_ui::screen_size(&conn, screen.root)? } else { (w, h) };
    // The panic key (Ctrl+Alt+End) works over the lock too: it holds the
    // keyboard, so the desktop never sees it.
    let keys = if locking { ferro_ui::Keymap::load(&conn).ok() } else { None };

    let mut initial_pos: Option<(i32, i32)> = None;
    // Nothing moves on a blank screen: it's painted when it has to be.
    let mut painted = false;

    let mut frame = std::time::Instant::now();
    loop {
        // Poll for input events
        while let Some(event) = conn.poll_for_event()? {
            match event {
                // Asked to close: only when not locking the screen.
                Event::ClientMessage(_) if !locking => return Ok(()),
                Event::Expose(_) => painted = false,
                Event::VisibilityNotify(e) if locking && e.state != Visibility::UNOBSCURED => ferro_ui::raise(&conn, win)?,
                ref e if preview.is_none() && ferro_ui::screen_resized(e, screen.root).is_some() => {
                    size = ferro_ui::screen_resized(e, screen.root).unwrap_or(size);
                }
                ref e if preview.is_none() && ferro_ui::another_window_moved(e, win) => ferro_ui::raise(&conn, win)?,
                Event::KeyPress(ref e) if u16::from(e.state) & 0x0c == 0x0c && keys.as_ref().is_some_and(|k| k.typed(e) == ferro_ui::Key::End) => {
                    panic_off();
                }
                Event::KeyPress(_) | Event::ButtonPress(_) => {
                    if preview.is_none() {
                        wake_up(&conn, lock)?;
                        return Ok(());
                    }
                }
                Event::MotionNotify(e) if preview.is_none() => {
                    let (mx, my) = (i32::from(e.event_x), i32::from(e.event_y));
                    if let Some((ix, iy)) = initial_pos {
                        if (mx - ix).abs() > 15 || (my - iy).abs() > 15 {
                            wake_up(&conn, lock)?;
                            return Ok(());
                        }
                    } else {
                        initial_pos = Some((mx, my));
                    }
                }
                _ => {}
            }
        }

        // Another monitor, or another resolution: over all of it again.
        if size != (w, h) {
            (w, h) = size;
            conn.configure_window(win, &ConfigureWindowAux::new().x(0).y(0).width(w as u32).height(h as u32))?;
            painted = false;
            surface = Surface::new(w as usize, h as usize);
            matrix_rain = MatrixRain::new(w);
            starfield = Starfield::new(w, h, seed);
            rain = rain.map(|_| Rain::new(w, h, seed));
        }

        if mode == Mode::Blank && painted {
            sleep(Duration::from_millis(50));
            continue;
        }
        painted = true;

        // Render frame
        match mode {
            Mode::Stars => {
                starfield.tick();
                starfield.draw(&mut surface);
            }
            Mode::Matrix => {
                matrix_rain.tick(h);
                matrix_rain.draw(&mut surface, w, h);
            }
            Mode::Rain => {
                if let Some(rain) = &mut rain {
                    rain.tick();
                    rain.draw(&mut surface);
                }
            }
            Mode::Maze => {
                if let Some(maze) = &mut maze {
                    maze.tick();
                    maze.draw(&mut surface);
                }
            }
            Mode::Blank => {
                surface.fill(ferro_gfx::Rect::new(0, 0, w, h), ferro_gfx::color::BLACK);
            }
        }

        ferro_ui::show(&conn, win, gc, screen.root_depth, &surface, w, h)?;
        conn.flush()?;

        // Thirty a second, however long this one took to draw; a computer
        // that can't keep up still gets a rest between them.
        let took = frame.elapsed();
        sleep(Duration::from_micros(33_333).saturating_sub(took).max(Duration::from_millis(5)));
        frame = std::time::Instant::now();
    }
}

/// Off at once, as the desktop's panic key does (and the password box's).
/// The lock's own account may run just this through sudo.
fn panic_off() {
    let _ = Command::new("/bin/sh").args(["-c", PANIC]).status();
}

/// The desktop's panic key's command (ferro-wm's).
const PANIC: &str = "sudo -n /sbin/poweroff -ff || systemctl poweroff --force || systemctl poweroff -i";

/// Where the lock screen's password box notes who unlocked it: the
/// session's own private folder, not the shared /tmp.
fn unlock_note() -> String {
    let dir = std::env::var("XDG_RUNTIME_DIR").ok().filter(|d| d.starts_with('/')).unwrap_or_else(|| "/tmp".into());
    format!("{dir}/ferro-lock-name")
}

/// Ends the screensaver: when locking, only once the password box has
/// accepted the session's password. Its window covers this one and grabs
/// the keyboard itself; if it fails or is stopped, it's started again, and
/// this window stays up underneath meanwhile.
fn wake_up(conn: &x11rb::rust_connection::RustConnection, lock: bool) -> Res<()> {
    if !lock {
        return Ok(());
    }
    let note = unlock_note();
    loop {
        ferro_ui::release_input(conn)?;
        // By its place, not $PATH: that's whoever asked for the lock's.
        let unlocked =
            Command::new("/usr/local/bin/ferro-logon").args(["/usr/local/lib/ferro-heavy/check-password", &note]).status().is_ok_and(|s| s.success());
        let _ = std::fs::remove_file(&note);
        if unlocked {
            return Ok(());
        }
        sleep(Duration::from_secs(1));
    }
}
