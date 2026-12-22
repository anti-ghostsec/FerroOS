//! ferro-shared: the Shared Drive. Folders shared between your own PCs,
//! paired by hand, shown on each of them together as one drive.
//!
//!   ferro-shared run                  the drive (started at logon)
//!   ferro-shared status               what's shared, which PCs are paired
//!   ferro-shared name NAME            this PC's name, as the others see it
//!   ferro-shared share FOLDER [NAME] [--changes]
//!                                     share a folder (read-only, unless
//!                                     --changes: others may change and
//!                                     delete what's in it)
//!   ferro-shared unshare NAME         stop sharing it
//!   ferro-shared changes NAME on|off  whether others may change it
//!   ferro-shared pair                 show a code for another PC to type
//!   ferro-shared join CODE [ADDRESS]  type the code another PC shows
//!   ferro-shared unpair NAME          forget a paired PC
//!   ferro-shared home on|off          mark this network as home, or not
//!   ferro-shared on|off               turn the Shared Drive on or off
//!   ferro-shared where FILE           where a file in the drive really is
//!   ferro-shared autostart on|off     start it with each log on, outside
//!                                     FerroOS (FerroOS starts it itself)
//!
//! `serve` is the part that serves this PC's folders: `run` starts it.

mod drive;
mod find;
mod link;
mod local;
mod net;
mod pair;
mod remote;
mod run;
mod server;
mod store;
mod wire;

use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use store::{Config, Shared};

const NOT_HOME: &str = "pairing works on a home network only: mark this one as home first (ferro-shared home on), and turn the Shared Drive on";

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("ferro-shared: {msg}");
    ExitCode::FAILURE
}

fn my_name(cfg: &Config, me: &[u8]) -> String {
    if cfg.name.is_empty() {
        format!("PC {}", store::short_id(&store::public_key(me)))
    } else {
        cfg.name.clone()
    }
}

fn status(cfg: &Config) {
    let me = store::identity().unwrap_or_default();
    println!("This PC: {}", my_name(cfg, &me));
    println!("Shared Drive: {}", if cfg.off { "off" } else { "on" });
    let home = net::network_id().is_some_and(|id| cfg.homes.contains(&id));
    println!("This network: {}", if home { "home" } else { "not marked as home" });
    println!("Folders shared:");
    if cfg.shares.is_empty() {
        println!("  none");
    }
    for s in &cfg.shares {
        println!("  {} ({}), {}", s.name, s.path.display(), if s.writable { "others may change it" } else { "read-only" });
    }
    println!("Paired PCs:");
    if cfg.peers.is_empty() {
        println!("  none");
    }
    for p in &cfg.peers {
        println!("  {}", p.name);
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut cfg = Config::load();
    match a.as_slice() {
        ["run"] => match run::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(format!("the drive couldn't start: {e}")),
        },
        ["serve"] => {
            let me = match store::identity() {
                Ok(k) => k,
                Err(e) => return fail(e),
            };
            match server::serve(cfg, me, SocketAddr::new(run::bind_ip(), link::PORT)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(format!("couldn't serve: {e}")),
            }
        }
        ["status"] | [] => {
            // Settings asks this when its Shared Drive page opens: the drive
            // should be running, if it's on.
            if !cfg.off && (!cfg.shares.is_empty() || !cfg.peers.is_empty() || !cfg.homes.is_empty()) {
                run::ensure_running(false);
            }
            status(&cfg);
            ExitCode::SUCCESS
        }
        ["name", name] => {
            if let Err(e) = store::check_display_name(name) {
                return fail(e);
            }
            cfg.name = name.to_string();
            match cfg.save() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(e),
            }
        }
        ["share", folder, rest @ ..] => {
            let changes = rest.contains(&"--changes");
            let path = match std::fs::canonicalize(folder) {
                Ok(p) if p.is_dir() => p,
                _ => return fail(format!("{folder} isn't a folder")),
            };
            if path == Path::new("/") || std::env::var_os("HOME").is_some_and(|h| path == Path::new(&h)) {
                return fail("that would share everything in it; share a folder inside it");
            }
            let name = rest
                .iter()
                .find(|r| !r.starts_with("--"))
                .map(|s| s.to_string())
                .unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            if let Err(e) = store::check_display_name(&name) {
                return fail(e);
            }
            if cfg.shares.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
                return fail(format!("a folder called {name} is shared already; give this one another name"));
            }
            cfg.shares.push(Shared { name, path, writable: changes });
            match cfg.save() {
                Ok(()) => {
                    if !cfg.off {
                        run::ensure_running(false);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        ["unshare", name] => {
            let before = cfg.shares.len();
            cfg.shares.retain(|s| !s.name.eq_ignore_ascii_case(name));
            if cfg.shares.len() == before {
                return fail(format!("no folder called {name} is shared"));
            }
            match cfg.save() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(e),
            }
        }
        ["pair"] if !run::at_home(&cfg) => fail(NOT_HOME),
        ["join", ..] if !run::at_home(&cfg) => fail(NOT_HOME),
        ["pair"] => {
            run::ensure_running(true);
            let me = match store::identity() {
                Ok(k) => k,
                Err(e) => return fail(e),
            };
            let code = pair::new_code();
            println!("On the other PC, type this code: {}", pair::show_code(&code));
            println!("(it's good for five minutes, and for one try)");
            match pair::host(&code, &me, &my_name(&cfg, &me), &|| false) {
                Ok(peer) => add_peer(peer),
                Err(e) => fail(format!("not paired: {e}")),
            }
        }
        ["join", code, rest @ ..] => {
            let Some(code) = pair::read_code(code) else { return fail("a code is eight digits") };
            run::ensure_running(true);
            let me = match store::identity() {
                Ok(k) => k,
                Err(e) => return fail(e),
            };
            let host = match rest.first() {
                Some(a) => match a.parse::<std::net::IpAddr>() {
                    Ok(ip) => SocketAddr::new(ip, link::PAIR_PORT),
                    Err(_) => return fail(format!("{a} isn't an address")),
                },
                None => match pair::find_host() {
                    Ok(h) => h,
                    Err(e) => return fail(e),
                },
            };
            match pair::join(host, &code, &me, &my_name(&cfg, &me)) {
                Ok(peer) => add_peer(peer),
                Err(e) => fail(format!("not paired: {e}")),
            }
        }
        ["changes", name, what @ ("on" | "off")] => {
            let Some(sh) = cfg.shares.iter_mut().find(|s| s.name.eq_ignore_ascii_case(name)) else {
                return fail(format!("no folder called {name} is shared"));
            };
            sh.writable = *what == "on";
            match cfg.save() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(e),
            }
        }
        ["unpair", name] => {
            let before = cfg.peers.len();
            cfg.peers.retain(|p| !p.name.eq_ignore_ascii_case(name));
            if cfg.peers.len() == before {
                return fail(format!("no PC called {name} is paired"));
            }
            match cfg.save() {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(e),
            }
        }
        ["home", what] => {
            let Some(id) = net::network_id() else { return fail("this PC isn't on a network with a router") };
            match *what {
                "on" => {
                    if !cfg.homes.contains(&id) {
                        cfg.homes.push(id);
                    }
                }
                "off" => cfg.homes.retain(|h| *h != id),
                _ => return fail("home on, or home off"),
            }
            match cfg.save() {
                Ok(()) => {
                    if *what == "on" && !cfg.off {
                        run::ensure_running(true);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        [what @ ("on" | "off")] => {
            cfg.off = *what == "off";
            match cfg.save() {
                Ok(()) => {
                    if !cfg.off {
                        run::ensure_running(true);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        ["autostart", what @ ("on" | "off")] => match autostart(*what == "on") {
            Ok(msg) => {
                println!("{msg}");
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        ["where", file] => match where_is(file) {
            Some((pc, path)) => {
                println!("{pc}\n{path}");
                ExitCode::SUCCESS
            }
            None => fail(format!("{file} isn't in the Shared Drive")),
        },
        _ => fail("see the top of main.rs, or: ferro-shared status"),
    }
}

/// Which PC a file in the drive is on, and where there.
pub fn where_is(file: &str) -> Option<(String, String)> {
    let c = std::ffi::CString::new(file).ok()?;
    let name = std::ffi::CString::new(drive::LOCATION_XATTR).ok()?;
    let mut buf = vec![0u8; 8192];
    // SAFETY: valid C strings and a buffer of the size given.
    let n = unsafe { libc::getxattr(c.as_ptr(), name.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        return None;
    }
    let v = String::from_utf8_lossy(&buf[..n as usize]).into_owned();
    let (pc, path) = v.split_once('\n')?;
    Some((pc.to_owned(), path.to_owned()))
}

fn add_peer(peer: store::Peer) -> ExitCode {
    // Read again: the drive may have saved something meanwhile.
    let mut cfg = Config::load();
    cfg.peers.retain(|p| p.key != peer.key);
    let mut peer = peer;
    let base = peer.name.clone();
    let mut i = 2;
    while cfg.peers.iter().any(|p| p.name.eq_ignore_ascii_case(&peer.name)) {
        peer.name = format!("{base} {i}");
        i += 1;
    }
    println!("Paired with {}.", peer.name);
    cfg.peers.push(peer);
    match cfg.save() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

/// Outside FerroOS (plain Debian): a systemd user service, so the drive
/// starts with each log on, and after a restart, by itself. Nothing it says
/// is kept: its output goes nowhere.
fn autostart(on: bool) -> Result<String, String> {
    if std::fs::read_to_string("/etc/X11/xinit/xinitrc").is_ok_and(|x| x.contains("ferro-shared run")) {
        return Ok("FerroOS starts the Shared Drive at each log on already.".into());
    }
    let home = std::env::var_os("HOME").ok_or("no home folder")?;
    let dir = std::path::PathBuf::from(home).join(".config/systemd/user");
    let unit = dir.join("ferro-shared.service");
    let systemctl = |args: &[&str]| {
        std::process::Command::new("systemctl")
            .arg("--user")
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let text = format!(
            "[Unit]\nDescription=Shared Drive (ferro-shared)\n\n[Service]\nExecStart={} run\nRestart=on-failure\nRestartSec=5\nStandardOutput=null\nStandardError=null\n\n[Install]\nWantedBy=default.target\n",
            exe.display()
        );
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(&unit, text).map_err(|e| e.to_string())?;
        if !(systemctl(&["daemon-reload"]) && systemctl(&["enable", "--now", "ferro-shared.service"])) {
            return Err("systemd couldn't start it (systemctl --user)".into());
        }
        Ok("The Shared Drive starts at each log on now. To have it there after a restart before anyone logs on: loginctl enable-linger".into())
    } else {
        systemctl(&["disable", "--now", "ferro-shared.service"]);
        let _ = std::fs::remove_file(&unit);
        systemctl(&["daemon-reload"]);
        Ok("The Shared Drive no longer starts by itself.".into())
    }
}
