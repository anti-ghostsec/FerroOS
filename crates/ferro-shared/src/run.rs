//! `ferro-shared run`: the drive, and everything that keeps it filled.
//!
//! Every couple of seconds it looks at what's changed: the settings (a
//! folder shared, a PC paired), the network (home or not), which paired
//! PCs answer. At home it serves this PC's folders (in a process of its
//! own, shut in: `server.rs`), keeps up with the other PCs and finds any
//! that moved. Anywhere else nothing listens and nothing is sent: the
//! drive holds only this PC's own folders.

use crate::drive::{self, Backend, Drive, Source};
use crate::find::Finder;
use crate::local::{Share, Shares};
use crate::net;
use crate::remote::Remote;
use crate::store::{self, Config};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

/// Where the drive is: in memory, under the session's own folder.
pub fn mountpoint() -> PathBuf {
    if let Some(m) = std::env::var_os("FERRO_SHARED_MOUNT") {
        return PathBuf::from(m);
    }
    runtime_dir().join("Shared Drive")
}

/// An address to use in place of every interface's (tests: two "PCs" on
/// one machine, at 127.0.0.2 and 127.0.0.3).
pub fn bind_ip() -> IpAddr {
    std::env::var("FERRO_SHARED_BIND").ok().and_then(|a| a.parse().ok()).unwrap_or(IpAddr::from([0, 0, 0, 0]))
}

/// Whether this is a network marked as home.
pub fn at_home(cfg: &Config) -> bool {
    if cfg.off {
        return false;
    }
    if std::env::var_os("FERRO_SHARED_ALWAYS_HOME").is_some() {
        return true;
    }
    net::network_id().is_some_and(|id| cfg.homes.contains(&id))
}

/// The program on disk, if an update put a new one where this one was
/// started from: the old one goes on running, from a file no longer there,
/// and can't start its parts (`serve`) again.
fn replaced() -> Option<PathBuf> {
    let exe = std::fs::read_link("/proc/self/exe").ok()?;
    let old = exe.to_str()?.strip_suffix(" (deleted)")?;
    let new = PathBuf::from(old);
    new.is_file().then_some(new)
}

fn start_server() -> io::Result<Child> {
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg("serve").stdin(Stdio::null()).stdout(Stdio::null());
    // SAFETY: prctl in the child before exec; it dies with this process.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
    cmd.spawn()
}

fn stop(child: &mut Option<Child>) {
    if let Some(mut c) = child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// FerroOS's gate in the firewall (`ferro-shared-gate`): opened for the
/// home network's interface while at home, closed otherwise. Elsewhere
/// (plain Debian) the firewall is the PC's own business.
const GATE: &str = "/usr/local/sbin/ferro-shared-gate";

fn gate(open: Option<&str>) {
    if !Path::new(GATE).exists() {
        return;
    }
    let mut cmd = Command::new("sudo");
    cmd.arg("-n").arg(GATE);
    match open {
        Some(iface) => cmd.args(["open", iface]),
        None => cmd.arg("close"),
    };
    let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

fn unmount_stale(m: &Path) {
    let _ = Command::new("fusermount3").arg("-uz").arg(m).stderr(Stdio::null()).status();
}

struct State {
    cfg: Config,
    me: Arc<Vec<u8>>,
    local: Option<Arc<Mutex<Shares>>>,
    remotes: Arc<RwLock<Vec<Arc<Remote>>>>,
    server: Option<Child>,
    next_try: Vec<Instant>,
    last_ask: Instant,
}

impl State {
    fn apply(&mut self, cfg: Config) {
        let shares: Vec<Share> = cfg.shares.iter().filter_map(|s| Share::open(&s.name, &s.path, s.writable).ok()).collect();
        self.local = (!shares.is_empty()).then(|| Arc::new(Mutex::new(Shares::new(shares))));
        let old = self.remotes.read().unwrap().clone();
        let mut remotes = Vec::new();
        for p in &cfg.peers {
            match old.iter().find(|r| r.key() == p.key) {
                Some(r) => {
                    let mut cur = r.peer.lock().unwrap();
                    let keep_addr = cur.addr;
                    *cur = p.clone();
                    if cur.addr.is_none() {
                        cur.addr = keep_addr;
                    }
                    drop(cur);
                    remotes.push(r.clone());
                }
                None => remotes.push(Arc::new(Remote::new(p.clone(), self.me.clone()))),
            }
        }
        self.next_try = vec![Instant::now(); remotes.len()];
        *self.remotes.write().unwrap() = remotes;
        // The server reads the settings once, before it's shut in.
        stop(&mut self.server);
        self.cfg = cfg;
    }

    fn sources(&self, home: bool) -> Vec<Source> {
        let mut list: Vec<(Source, String)> = Vec::new();
        let me_name = if self.cfg.name.is_empty() { "this PC".to_owned() } else { self.cfg.name.clone() };
        let my_id = store::short_id(&store::public_key(&self.me));
        if let Some(local) = &self.local {
            for s in local.lock().unwrap().infos() {
                let src = Source {
                    id: format!("{my_id}/{}", s.name),
                    shown: String::new(),
                    share: s.name.clone(),
                    pc: me_name.clone(),
                    path_there: s.path.clone(),
                    writable: s.writable,
                    backend: Backend::Local(local.clone()),
                };
                list.push((src, s.name));
            }
        }
        if home {
            let mut remotes = self.remotes.read().unwrap().clone();
            remotes.sort_by_key(|r| r.name().to_lowercase());
            for r in remotes {
                if !r.online.load(Ordering::Relaxed) {
                    continue;
                }
                let id = store::short_id(&r.key());
                for s in r.shares.lock().unwrap().iter() {
                    let src = Source {
                        id: format!("{id}/{}", s.name),
                        shown: String::new(),
                        share: s.name.clone(),
                        pc: r.name(),
                        path_there: s.path.clone(),
                        writable: s.writable,
                        backend: Backend::Remote(r.clone()),
                    };
                    list.push((src, s.name.clone()));
                }
            }
        }
        let names = drive::shown_names(&list.iter().map(|(s, n)| (n.clone(), s.pc.clone())).collect::<Vec<_>>());
        list.into_iter()
            .zip(names)
            .map(|((mut s, _), n)| {
                s.shown = n;
                s
            })
            .collect()
    }
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
}

/// Which paired PCs are there now, for Settings: in memory (the session's
/// own folder), gone when the drive stops.
pub fn status_file() -> PathBuf {
    runtime_dir().join("ferro-shared.status")
}

/// Held by the running drive, so there's only ever one, and so the rest
/// can tell whether it's running. In memory, like the status.
fn lock() -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(runtime_dir().join("ferro-shared.lock")).ok()?;
    // SAFETY: a file we hold open; the lock goes with it.
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(f)
}

/// Starts the drive if it isn't running (it starts at each log on, but not
/// right after an update, or if it was stopped). With `wait`, waits for it
/// to have opened the firewall for the home network: pairing needs that.
pub fn ensure_running(wait: bool) {
    match lock() {
        // Not running: let go of the lock for the drive to take.
        Some(l) => drop(l),
        None => return,
    }
    let _ = std::fs::remove_file(status_file());
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = Command::new(exe);
    cmd.arg("run").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid in the child before exec: it outlives this command.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    if cmd.spawn().is_err() || !wait {
        return;
    }
    // The status is first written once the firewall's been seen to.
    let until = Instant::now() + Duration::from_secs(8);
    while !status_file().exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn run() -> io::Result<()> {
    // Running already: nothing to do.
    let Some(_lock) = lock() else { return Ok(()) };
    // SAFETY: handlers that only set a flag.
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    // Nothing shared, paired or marked as home yet: no drive, nothing
    // listening, until there is.
    loop {
        if STOP.load(Ordering::Relaxed) {
            return Ok(());
        }
        let c = Config::load();
        if !c.shares.is_empty() || !c.peers.is_empty() || !c.homes.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    let m = mountpoint();
    unmount_stale(&m);
    std::fs::create_dir_all(&m)?;
    let me = Arc::new(store::identity()?);
    let d = Drive::new();
    let handle = d.handle();
    let opts = [
        fuser::MountOption::FSName("ferro-shared".into()),
        fuser::MountOption::Subtype("ferro-shared".into()),
        fuser::MountOption::NoDev,
        fuser::MountOption::NoSuid,
        // Nothing on another PC runs here by being opened.
        fuser::MountOption::NoExec,
        fuser::MountOption::NoAtime,
        fuser::MountOption::DefaultPermissions,
    ];
    // Where FUSE isn't there (no /dev/fuse), this PC can't show the drive,
    // but it still shares its own folders with the others.
    let session = fuser::spawn_mount2(d, &m, &opts).ok();
    if session.is_none() {
        let _ = std::fs::remove_dir(&m);
    }
    let mut st = State {
        cfg: Config::default(),
        me: me.clone(),
        local: None,
        remotes: Arc::new(RwLock::new(Vec::new())),
        server: None,
        next_try: Vec::new(),
        last_ask: Instant::now() - Duration::from_secs(60),
    };
    let finder: Arc<Mutex<Option<Arc<Finder>>>> = Arc::new(Mutex::new(None));
    let heard = Arc::new(AtomicBool::new(false));
    {
        // Answers paired PCs looking for this one, and hears the answers.
        let (finder, remotes, heard) = (finder.clone(), st.remotes.clone(), heard.clone());
        std::thread::spawn(move || loop {
            let f = finder.lock().unwrap().clone();
            let Some(f) = f else {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            };
            let list = remotes.read().unwrap().clone();
            let secrets: Vec<[u8; 32]> = list.iter().map(|r| r.peer.lock().unwrap().secret).collect();
            if let Some(h) = f.listen(&secrets) {
                if let Some(r) = list.get(h.index) {
                    let addr = SocketAddr::new(h.addr, crate::link::PORT);
                    if r.addr() != Some(addr) || !r.online.load(Ordering::Relaxed) {
                        r.peer.lock().unwrap().addr = Some(addr);
                        heard.store(true, Ordering::Relaxed);
                    }
                }
            }
        });
    }
    let mut last_refresh = Instant::now();
    let mut was_home = None;
    let mut gate_iface: Option<String> = None;
    let mut last_status = String::new();
    let mut shown: Vec<(String, String)> = Vec::new();
    let mut renew = None;
    while !STOP.load(Ordering::Relaxed) {
        // Updated: the drive starts again, as the new version.
        if let Some(new) = replaced() {
            renew = Some(new);
            break;
        }
        let cfg = Config::load();
        // Addresses (from older versions, which kept them) change nothing.
        let without_addrs = |c: &Config| {
            let mut c = c.clone();
            c.peers.iter_mut().for_each(|p| p.addr = None);
            c
        };
        let changed = without_addrs(&cfg) != without_addrs(&st.cfg);
        if changed {
            st.apply(cfg);
        } else {
            st.cfg = cfg;
        }
        let home = at_home(&st.cfg);
        let iface = if home { net::home_network().map(|(_, i)| i) } else { None };
        if was_home != Some(home) || (home && iface != gate_iface) {
            gate(iface.as_deref());
            gate_iface = iface.clone();
            if !home {
                stop(&mut st.server);
                *finder.lock().unwrap() = None;
                for r in st.remotes.read().unwrap().iter() {
                    r.gone();
                }
            }
            was_home = Some(home);
        }
        if home {
            if finder.lock().unwrap().is_none() {
                *finder.lock().unwrap() = Finder::bind_on(SocketAddr::new(bind_ip(), crate::link::PORT)).ok().map(Arc::new);
            }
            let serving = st.server.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
            if !serving && !st.cfg.shares.is_empty() && !st.cfg.peers.is_empty() {
                st.server = start_server().ok();
            }
            let remotes = st.remotes.read().unwrap().clone();
            let force = heard.swap(false, Ordering::Relaxed);
            let refresh_all = last_refresh.elapsed() > Duration::from_secs(15);
            let mut missing = Vec::new();
            for (i, r) in remotes.iter().enumerate() {
                let online = r.online.load(Ordering::Relaxed);
                let due = st.next_try.get(i).is_some_and(|t| Instant::now() >= *t);
                if (online && refresh_all) || (!online && (due || force)) {
                    let ok = r.refresh();
                    if let Some(t) = st.next_try.get_mut(i) {
                        *t = Instant::now() + Duration::from_secs(if ok { 0 } else { 5 });
                    }
                }
                if !r.online.load(Ordering::Relaxed) {
                    missing.push(r.peer.lock().unwrap().secret);
                }
            }
            if refresh_all {
                last_refresh = Instant::now();
            }
            if !missing.is_empty() && st.last_ask.elapsed() > Duration::from_secs(10) {
                if let Some(f) = finder.lock().unwrap().as_ref() {
                    f.ask(&missing);
                }
                st.last_ask = Instant::now();
            }
        }
        let there: String =
            st.remotes.read().unwrap().iter().filter(|r| r.online.load(Ordering::Relaxed)).map(|r| format!("{}\n", r.name())).collect();
        let there = format!("{}\n{there}", if home { "home" } else { "away" });
        if there != last_status {
            let _ = store::write_private(&status_file(), there.as_bytes());
            last_status = there;
        }
        let sources = st.sources(home);
        let now: Vec<(String, String)> = sources.iter().map(|s| (s.id.clone(), s.shown.clone())).collect();
        if now != shown || changed {
            handle.set_sources(sources);
            shown = now;
        }
        for _ in 0..10 {
            if STOP.load(Ordering::Relaxed) || heard.load(Ordering::Relaxed) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    stop(&mut st.server);
    if gate_iface.is_some() {
        gate(None);
    }
    drop(session);
    let _ = std::fs::remove_dir(&m);
    let _ = std::fs::remove_file(status_file());
    if let Some(new) = renew {
        use std::os::unix::process::CommandExt;
        // The lock goes with this program (it's closed on exec), for the
        // new one to take.
        drop(_lock);
        return Err(Command::new(new).arg("run").exec());
    }
    Ok(())
}
