//! The gate itself: programs connect to it as if it were the display (`:0`)
//! and it connects each to the real one (`:5`, which only root can reach),
//! handing the real cookie over for them. What goes each way is passed on
//! request by request, reply by reply; what a program may not do (policy.rs)
//! is changed on the way into something harmless, and what it may only do
//! with the person's yes waits for their answer (popup.rs).

use crate::policy::{self, Action, Atoms, Deny, Expect, Opcodes, Read, World};
use crate::wire::{self, Order, Req, Setup};
use crate::{popup, run, sock, trust};
use std::collections::HashMap;
use std::io::{self, Read as _, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, PropMode};
use x11rb::protocol::Event;
use x11rb::rust_connection::{DefaultStream, RustConnection};
use x11rb::wrapper::ConnectionExt as _;

/// How long Allow once lasts: a screenshot may be taken in several pieces.
const ONCE_FOR: Duration = Duration::from_secs(3);
/// After Don't allow, it isn't asked again at once (a program asking in a loop).
const REFUSED_FOR: Duration = Duration::from_secs(5);

/// Which process: its number and when it started, since numbers are used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Proc {
    pub pid: u32,
    pub start: u64,
}

#[derive(Default)]
struct State {
    /// Each connection's ids (its base) and whose they are.
    owners: HashMap<u32, Proc>,
    /// The connections (by base) of the programs the gate trusts (the
    /// window manager, the taskbar's menus, the lock): no program counts as
    /// their family, though what they start descends from them.
    trusted: std::collections::HashSet<u32>,
    /// May see the screen until it quits, and what it's called (for the taskbar's light).
    always: HashMap<Proc, String>,
    once: HashMap<Proc, Instant>,
    refused: HashMap<Proc, Instant>,
    /// How many keys each has grabbed on windows not its own (global
    /// shortcuts), over all its connections.
    key_grabs: HashMap<Proc, usize>,
}

pub struct Gate {
    upstream: PathBuf,
    cookie: Vec<u8>,
    /// The person whose session it is; root may connect too.
    uid: u32,
    /// The gate's own connection to the display.
    control: RustConnection,
    screen_num: usize,
    mask: u32,
    root: u32,
    /// _NET_ACTIVE_WINDOW: the window the desktop says is in use.
    active_atom: u32,
    ops: Opcodes,
    atoms: Atoms,
    background: AtomicU32,
    background_atom: u32,
    utf8: u32,
    state: Mutex<State>,
    /// One question at a time.
    asking: Mutex<()>,
    /// The programs the gate started that haven't ended (by process
    /// number): the ones it doesn't look at, and whether each says it
    /// can't be debugged (trust.rs).
    started: Mutex<HashMap<u32, bool>>,
    /// The person's own list of more such programs.
    extra: PathBuf,
    /// The lock screen's own account (uid, gid), when there is one: see
    /// [`lock_account`].
    lock_as: Option<(u32, u32)>,
}

/// The lock screen's account (trust.rs), when it's there and the password
/// checker answers it (harden.sh's sudo rule names it). Otherwise the lock
/// runs as the person, as it did: a lock that couldn't check the password
/// would never let them back in.
fn lock_account() -> Option<(u32, u32)> {
    let name = std::ffi::CString::new(trust::LOCK_ACCOUNT).ok()?;
    // SAFETY: getpwnam's answer is read at once, before anything else could ask
    // (the gate is starting: no other thread yet).
    let (uid, gid) = unsafe {
        let pw = libc::getpwnam(name.as_ptr());
        if pw.is_null() {
            return None;
        }
        ((*pw).pw_uid, (*pw).pw_gid)
    };
    let rule = std::path::Path::new("/etc/sudoers.d/60-ferro-lock");
    let answered = std::fs::metadata(rule).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
        && std::fs::read_to_string(rule).is_ok_and(|t| t.lines().any(|l| l.split_whitespace().next() == Some(trust::LOCK_ACCOUNT)));
    (uid != 0 && answered).then_some((uid, gid))
}

/// The lock's own folder: root makes it, it's the lock's alone. And whose
/// screen it locks (`person`), for the password checker.
fn lock_dir(uid: u32, gid: u32, person: u32) -> io::Result<()> {
    let note = format!("{}.new", trust::LOCK_PERSON);
    let _ = std::fs::remove_file(&note);
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&note)?.write_all(format!("{person}\n").as_bytes())?;
    std::fs::rename(&note, trust::LOCK_PERSON)?;
    let dir = std::path::Path::new(trust::LOCK_DIR);
    match std::fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    // What's there must be a folder (not a link to somewhere else).
    if !std::fs::symlink_metadata(dir)?.is_dir() {
        return Err(io::Error::other("not a folder"));
    }
    std::os::unix::fs::lchown(dir, Some(uid), Some(gid))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

fn connect(path: &PathBuf, cookie: &[u8]) -> Result<RustConnection, Box<dyn std::error::Error>> {
    let (stream, _) = DefaultStream::from_unix_stream(UnixStream::connect(path)?)?;
    Ok(RustConnection::connect_to_stream_with_auth_info(stream, 0, b"MIT-MAGIC-COOKIE-1".to_vec(), cookie.to_vec())?)
}

impl Gate {
    pub fn new(upstream: PathBuf, cookie: Vec<u8>, uid: u32, extra: PathBuf) -> Result<Arc<Self>, Box<dyn std::error::Error>> {
        let control = connect(&upstream, &cookie)?;
        let screen = &control.setup().roots[0];
        let (root, mask) = (screen.root, control.setup().resource_id_mask);
        let ext = |name: &str| -> Option<u8> {
            let r = control.query_extension(name.as_bytes()).ok()?.reply().ok()?;
            r.present.then_some(r.major_opcode)
        };
        let ops = Opcodes {
            shm: ext("MIT-SHM"),
            composite: ext("Composite"),
            render: ext("RENDER"),
            xinput: ext("XInputExtension"),
            hidden: policy::HIDDEN.iter().filter_map(|n| ext(std::str::from_utf8(n).unwrap_or_default())).collect(),
            dri2: ext("DRI2"),
            dri3: ext("DRI3"),
            glx: ext("GLX"),
            big_requests: ext("BIG-REQUESTS"),
        };
        let atom = |name: &str| -> Result<u32, Box<dyn std::error::Error>> { Ok(control.intern_atom(false, name.as_bytes())?.reply()?.atom) };
        let messages = ["_NET_SYSTEM_TRAY_OPCODE", "_XEMBED", "_FERRO_REFRESH", "_FERRO_CLIPBOARD_PICK", "WM_PROTOCOLS"];
        let xdnd = ["XdndEnter", "XdndPosition", "XdndStatus", "XdndLeave", "XdndDrop", "XdndFinished"];
        let atoms = Atoms {
            screen_in_use: atom("_FERRO_SCREEN")?,
            guarded: policy::GUARDED.iter().map(|n| atom(n)).collect::<Result<_, _>>()?,
            open: policy::OPEN.iter().map(|n| atom(n)).collect::<Result<_, _>>()?,
            plain: policy::PLAIN_TYPES.into_iter().map(Ok).chain(policy::PLAIN_TYPE_NAMES.iter().map(|n| atom(n))).collect::<Result<_, _>>()?,
            messages: messages.iter().map(|n| atom(n)).collect::<Result<_, _>>()?,
            xdnd: xdnd.iter().map(|n| atom(n)).collect::<Result<_, _>>()?,
            // WM_COMMAND, WM_ICON_NAME, WM_NAME, and EWMH's.
            private: [34, 37, 39]
                .into_iter()
                .map(Ok)
                .chain(["_NET_WM_NAME", "_NET_WM_ICON_NAME", "_NET_WM_VISIBLE_NAME", "_NET_WM_VISIBLE_ICON_NAME"].iter().map(|n| atom(n)))
                .collect::<Result<_, _>>()?,
            // (And where the folders in it are drawn: their names.)
            dirs: vec![atom("_FERRO_CURRENT_DIR")?, atom("_FERRO_FOLDERS")?],
            selections: vec![atom("CLIPBOARD")?, 1, 2],
            selection_info: vec![atom("TARGETS")?, atom("TIMESTAMP")?],
        };
        let background_atom = atom("_XROOTPMAP_ID")?;
        let active_atom = atom("_NET_ACTIVE_WINDOW")?;
        let utf8 = atom("UTF8_STRING")?;
        // Told when the desktop's background changes.
        control.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE))?;
        // Nobody may see the screen yet; a light left by a gate before this one goes.
        control.delete_property(root, atoms.screen_in_use)?;
        control.flush()?;
        let gate = Arc::new(Gate {
            upstream,
            cookie,
            uid,
            control,
            screen_num: 0,
            mask,
            root,
            active_atom,
            ops,
            atoms,
            background: AtomicU32::new(0),
            background_atom,
            utf8,
            state: Mutex::default(),
            asking: Mutex::new(()),
            started: Mutex::default(),
            extra,
            lock_as: lock_account(),
        });
        if !trust::strangers_cant_debug() {
            eprintln!("ferro-xgate: kernel.yama.ptrace_scope is 0: any program of the person's can debug the ones started here");
        }
        gate.read_background();
        Ok(gate)
    }

    fn read_background(&self) {
        let id = self
            .control
            .get_property(false, self.root, self.background_atom, AtomEnum::PIXMAP, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut v| v.next()))
            .unwrap_or(0);
        self.background.store(id, Ordering::Relaxed);
    }

    /// Watches the display for the gate's lifetime: when it goes, so does the gate.
    pub fn watch(self: &Arc<Self>) -> ! {
        loop {
            match self.control.wait_for_event() {
                Ok(Event::PropertyNotify(p)) if p.atom == self.background_atom => self.read_background(),
                Ok(_) => {}
                Err(_) => std::process::exit(0),
            }
        }
    }

    pub fn serve(self: &Arc<Self>, listener: UnixListener) {
        for client in listener.incoming().flatten() {
            let gate = Arc::clone(self);
            std::thread::spawn(move || {
                let _ = gate.handle(client);
            });
        }
    }

    fn publish(&self, state: &State) {
        let mut names: Vec<&str> = state.always.values().map(String::as_str).collect();
        names.sort_unstable();
        names.dedup();
        let _ = if names.is_empty() {
            self.control.delete_property(self.root, self.atoms.screen_in_use).map(drop)
        } else {
            self.control.change_property8(PropMode::REPLACE, self.root, self.atoms.screen_in_use, self.utf8, names.join("\n").as_bytes()).map(drop)
        };
        let _ = self.control.flush();
    }

    /// Allowed to see the screen right now (without asking).
    fn may_see(&self, who: Proc) -> bool {
        let s = self.state.lock().unwrap();
        s.always.contains_key(&who) || s.once.get(&who).is_some_and(|&t| t > Instant::now())
    }

    /// The person's answer (or one they gave a moment ago) to whether `who` may see the screen.
    fn allowed(&self, who: Proc) -> bool {
        let known = |s: &State| -> Option<bool> {
            let now = Instant::now();
            if s.always.contains_key(&who) || s.once.get(&who).is_some_and(|&t| t > now) {
                Some(true)
            } else if s.refused.get(&who).is_some_and(|&t| t > now) {
                Some(false)
            } else {
                None
            }
        };
        if let Some(yes) = known(&self.state.lock().unwrap()) {
            return yes;
        }
        let _turn = self.asking.lock().unwrap();
        // Answered while it waited its turn (another of its connections asked).
        if let Some(yes) = known(&self.state.lock().unwrap()) {
            return yes;
        }
        let name = trust::name(who.pid);
        let answer = match connect(&self.upstream, &self.cookie) {
            Ok(conn) => popup::ask(&conn, self.screen_num, &name, who.pid),
            Err(_) => popup::Answer::No,
        };
        let mut s = self.state.lock().unwrap();
        // Gone while the question was up.
        if !s.owners.values().any(|&p| p == who) {
            return false;
        }
        match answer {
            popup::Answer::Once => {
                s.once.insert(who, Instant::now() + ONCE_FOR);
                true
            }
            popup::Answer::UntilQuit => {
                s.always.insert(who, name);
                self.publish(&s);
                true
            }
            popup::Answer::No => {
                s.refused.insert(who, Instant::now() + REFUSED_FOR);
                false
            }
        }
    }

    fn handle(self: &Arc<Self>, client: UnixStream) -> io::Result<()> {
        let Some((pid, uid, gid)) = sock::peer(&client) else { return Ok(()) };
        // The lock screen's account: on the display, only what the gate
        // started as it; asking to start a program (its password box, which
        // it asks for through `ferro-xgate run`), start() says what's let.
        let lock = self.lock_as.is_some_and(|(u, _)| u == uid);
        if uid != self.uid && uid != 0 && !lock {
            return Ok(());
        }
        let mut head = [0u8; 12];
        (&client).read_exact(&mut head)?;
        if &head == run::MAGIC {
            return self.start(client, pid, uid, gid);
        }
        if lock && !self.started.lock().unwrap().contains_key(&pid) {
            return Ok(());
        }
        let (order, major, minor, len) = wire::setup_request(&head).ok_or(io::ErrorKind::InvalidData)?;
        // What it offered as a cookie doesn't matter: who it is, is known.
        let mut offered = vec![0u8; len - 12];
        (&client).read_exact(&mut offered)?;
        let up = UnixStream::connect(&self.upstream)?;
        (&up).write_all(&wire::setup_request_with(order, major, minor, &self.cookie))?;
        let mut reply = vec![0u8; 8];
        (&up).read_exact(&mut reply)?;
        reply.resize(wire::setup_reply_len(order, &reply), 0);
        (&up).read_exact(&mut reply[8..])?;
        (&client).write_all(&reply)?;
        let Some(setup) = wire::parse_setup(order, &reply) else { return Ok(()) };

        let who = Proc { pid, start: trust::started(pid) };
        self.state.lock().unwrap().owners.insert(setup.base, who);
        // Root may do all this and more without the gate. Of the person's
        // programs, the ones the gate started itself: the process that
        // connected is one of them, still running (its number can't have
        // gone to another before the gate has seen it end).
        let why = if uid == 0 {
            Ok(())
        } else {
            match self.started.lock().unwrap().get(&pid) {
                Some(&undebuggable) => trust::untouched(pid, undebuggable),
                None => Err("not started by the gate"),
            }
        };
        let trusted = why.is_ok();
        if trusted {
            self.state.lock().unwrap().trusted.insert(setup.base);
        }
        eprintln!(
            "ferro-xgate: {} (process {pid}) connected, {}",
            trust::name(pid),
            why.map_or_else(|e| format!("looked at: {e}"), |()| "trusted".into())
        );
        let base = setup.base;
        let link = Arc::new(Link { order, setup, who, uid, pending: Mutex::default(), longest: AtomicU32::new(0) });
        let (c2, u2) = (client.try_clone()?, up.try_clone()?);
        let back = {
            let (gate, link) = (Arc::clone(self), Arc::clone(&link));
            std::thread::spawn(move || {
                let _ = if trusted { pump(&u2, &c2) } else { gate.replies(&u2, &c2, &link) };
                let _ = c2.shutdown(std::net::Shutdown::Both);
                let _ = u2.shutdown(std::net::Shutdown::Both);
            })
        };
        let _ = if trusted { pump(&client, &up) } else { self.requests(&client, &up, &link) };
        let _ = client.shutdown(std::net::Shutdown::Both);
        let _ = up.shutdown(std::net::Shutdown::Both);
        let _ = back.join();

        let mut s = self.state.lock().unwrap();
        s.owners.remove(&base);
        s.trusted.remove(&base);
        if !s.owners.values().any(|&p| p == who) {
            s.once.remove(&who);
            s.refused.remove(&who);
            s.key_grabs.remove(&who);
            if s.always.remove(&who).is_some() {
                self.publish(&s);
            }
        }
        Ok(())
    }

    /// `ferro-xgate run`: starts one of the programs the gate doesn't look
    /// at (run.rs), for process `pid` of the person's, and remembers it.
    fn start(self: &Arc<Self>, mut client: UnixStream, pid: u32, uid: u32, gid: u32) -> io::Result<()> {
        let refuse = |mut client: &UnixStream, why: &str| -> io::Result<()> {
            eprintln!("ferro-xgate: asked to start a program by process {pid}: {why}");
            writeln!(client, "no {why}")
        };
        // Root's programs aren't looked at wherever they start. The lock
        // screen (as its own account) may start its password box.
        let from_lock = self.lock_as.is_some_and(|(u, _)| u == uid);
        if uid != self.uid && !from_lock {
            return refuse(&client, "only for the person's own programs");
        }
        let Some(mut request) = run::read_request(&mut client) else { return refuse(&client, "not understood") };
        let task_manager = !from_lock && trust::is_task_manager(&request.args[0], &request.args[1..]);
        let undebuggable = match trust::listed(&request.args[0], &request.args[1..], &self.extra) {
            Ok(u) => u,
            Err(_) if task_manager => false,
            Err(why) => return refuse(&client, why),
        };
        let lock = trust::is_lock(&request.args[0]);
        if from_lock && !lock {
            return refuse(&client, "the lock screen starts only its password box");
        }
        // The lock screen and its password box: as the lock's own account,
        // so none of the person's programs can end them, and with none of
        // the asker's limits (a program could set itself a second of CPU
        // time and ask for the lock). Without that account, as the person.
        let who = match self.lock_as.filter(|_| lock) {
            Some((u, g)) => {
                if let Err(e) = lock_dir(u, g, self.uid) {
                    return refuse(&client, &format!("the lock's folder couldn't be made ({e})"));
                }
                // Its note in its own folder, and that as its runtime folder
                // (the person's is closed to it).
                if request.args[0] == "/usr/local/bin/ferro-logon" {
                    if let Some(note) = request.args.get_mut(2) {
                        *note = format!("{}/ferro-lock-name", trust::LOCK_DIR);
                    }
                }
                request.env.retain(|e| !e.starts_with("XDG_RUNTIME_DIR=") && !e.starts_with("HOME="));
                request.env.push(format!("XDG_RUNTIME_DIR={}", trust::LOCK_DIR));
                request.env.push(format!("HOME={}", trust::LOCK_DIR));
                // (The asker's folder may be closed to it.)
                request.dir = trust::LOCK_DIR.into();
                run::As { uid: u, gid: g, groups: vec![g], ..run::As::default() }
            }
            None if lock => run::As { limits: Vec::new(), ..run::As::of(pid, uid, gid) },
            // The Task Manager stays with the gate, in the desktop's own share
            // of memory, not with the person's programs: theirs may be full.
            None if task_manager => run::As { share: run::Share::Desktop, ahead: true, ..run::As::of(pid, uid, gid) },
            None => {
                run::As { ahead: trust::is_window_manager(&request.args[0]), share: trust::share(&request.args[0]), ..run::As::of(pid, uid, gid) }
            }
        };
        // Held from before it exists until it's remembered: its first
        // connection waits here to be known.
        let mut started = self.started.lock().unwrap();
        let mut child = match run::start(&request, who, !undebuggable) {
            Ok(c) => c,
            Err(e) => return refuse(&client, &format!("couldn't be started ({e})")),
        };
        let id = child.id();
        // (The Task Manager isn't remembered: it's looked at as any program.)
        if !task_manager {
            started.insert(id, undebuggable);
        }
        drop(started);
        eprintln!("ferro-xgate: started {} (process {id}) for process {pid}", request.args[0]);
        writeln!(client, "ok {id}")?;
        let (gate, told) = (Arc::clone(self), client.try_clone()?);
        std::thread::spawn(move || {
            // SAFETY: waitid fills `info`; WNOWAIT leaves the process for `wait` below.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                while libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT) != 0
                    && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
                {}
            }
            // Forgotten before its number is free for another process.
            gate.started.lock().unwrap().remove(&id);
            let code = child.wait().map_or(1, run::exit_code);
            let _ = writeln!(&told, "exit {code}");
            let _ = told.shutdown(std::net::Shutdown::Both);
        });
        if !request.detach {
            // Whoever asked has gone (the session ended): so does the
            // program. Not the lock: the person's program that asked for it
            // could be ended to unlock the screen. It ends with the display.
            let mut rest = [0u8; 64];
            while client.read(&mut rest).is_ok_and(|n| n > 0) {}
            if !lock && self.started.lock().unwrap().contains_key(&id) {
                // SAFETY: a process the gate started and hasn't yet waited for.
                unsafe { libc::kill(id as i32, libc::SIGTERM) };
            }
        }
        Ok(())
    }

    /// The program's requests on their way to the display.
    fn requests(&self, client: &UnixStream, up: &UnixStream, link: &Link) -> io::Result<()> {
        let Link { order, ref setup, who, uid, ref pending, ref longest } = *link;
        let for_program = trust::clipboard_helper_for(who.pid).map(|(pid, start)| Proc { pid, start });
        let world = Seen { gate: self, who, uid, for_program };
        let mut rules = policy::Client::new(trust::is_file_manager(who.pid), setup.base, setup.mask);
        let (mut buf, mut have, mut fds) = (vec![0u8; 64 * 1024], Vec::new(), Vec::<OwnedFd>::new());
        let mut seq: u16 = 0;
        loop {
            let n = sock::recv(client, &mut buf, &mut fds)?;
            if n == 0 {
                return Ok(());
            }
            have.extend_from_slice(&buf[..n]);
            let (mut out, mut at) = (Vec::with_capacity(have.len()), 0);
            // A length the display would read otherwise ends the connection.
            while let Some((len, big)) =
                wire::request_len(order, &have[at..], setup.max_request, longest.load(Ordering::Acquire)).map_err(|_| io::ErrorKind::InvalidData)?
            {
                if have.len() - at < len {
                    break;
                }
                seq = seq.wrapping_add(1);
                let bytes = &have[at..at + len];
                at += len;
                let r = Req { order, bytes, big };
                match rules.classify(&world, &self.ops, &self.atoms, &r) {
                    Action::Pass => out.extend_from_slice(bytes),
                    Action::Watch(e) => {
                        let property = matches!(e, Expect::Private | Expect::Others | Expect::Absent);
                        pending.lock().unwrap().insert(seq, Pending::Watch(e));
                        let from = out.len();
                        out.extend_from_slice(bytes);
                        // What may not be read isn't deleted by the reading either.
                        if property {
                            out[from + 1] = 0;
                        }
                    }
                    Action::NoDelete => {
                        let from = out.len();
                        out.extend_from_slice(bytes);
                        out[from + 1] = 0;
                    }
                    Action::StripKeys => {
                        let mut b = bytes.to_vec();
                        policy::strip_keys(&mut b, order, big);
                        out.extend_from_slice(&b);
                    }
                    Action::StripEvents => {
                        let mut b = bytes.to_vec();
                        policy::strip_events(&mut b, order, big);
                        out.extend_from_slice(&b);
                    }
                    Action::Refuse(deny) => out.extend_from_slice(&denied(&r, deny, None, seq, pending)),
                    Action::Ask(read, deny) => {
                        // What came before it is drawn first: the screen as the program left it.
                        sock::send(up, &out, &mut fds)?;
                        out.clear();
                        if self.allowed(who) {
                            out.extend_from_slice(bytes);
                        } else {
                            out.extend_from_slice(&denied(&r, deny, Some(read), seq, pending));
                        }
                    }
                }
            }
            have.drain(..at);
            sock::send(up, &out, &mut fds)?;
        }
    }

    /// The display's replies, errors and events on their way to the program.
    fn replies(&self, up: &UnixStream, client: &UnixStream, link: &Link) -> io::Result<()> {
        let Link { order, ref setup, who, ref pending, ref longest, .. } = *link;
        let (mut buf, mut have, mut fds) = (vec![0u8; 64 * 1024], Vec::new(), Vec::<OwnedFd>::new());
        loop {
            let n = sock::recv(up, &mut buf, &mut fds)?;
            if n == 0 {
                return Ok(());
            }
            have.extend_from_slice(&buf[..n]);
            let (mut out, mut at) = (Vec::with_capacity(have.len()), 0);
            while have.len() - at >= 32 {
                let len = wire::packet_len(order, &have[at..at + 32]);
                if have.len() - at < len {
                    break;
                }
                let p = &have[at..at + len];
                at += len;
                let waiting = if p[0] <= 1 { wire::sequence(order, p).and_then(|s| pending.lock().unwrap().remove(&s)) } else { None };
                match waiting {
                    // From here on the program may send long requests, up
                    // to the length the display says (in the answer at 8).
                    Some(Pending::Watch(Expect::BigRequests)) if p[0] == 1 => {
                        longest.store(order.u32(p, 8), Ordering::Release);
                        out.extend_from_slice(p);
                    }
                    // An error stays one.
                    Some(w) if p[0] == 1 => out.extend_from_slice(&self.answer(w, p, order, setup, who)),
                    // KeymapNotify, sent as the pointer or the keyboard
                    // comes to a window: which keys are down, as QueryKeymap says.
                    _ if p[0] & 0x7f == 11 && !self.has_keyboard(who) => {
                        out.push(p[0]);
                        out.resize(out.len() + 31, 0);
                    }
                    _ => out.extend_from_slice(p),
                }
            }
            have.drain(..at);
            sock::send(client, &out, &mut fds)?;
        }
    }

    /// The reply the program gets in place of the display's.
    fn answer(&self, w: Pending, p: &[u8], order: Order, setup: &Setup, who: Proc) -> Vec<u8> {
        match w {
            Pending::Black { shm, format, w, h, plane_mask } => black(setup, order, p, shm, format, w, h, plane_mask),
            Pending::Grabbed(minor) => already_grabbed(p, minor),
            Pending::Watch(Expect::Extension(name)) if policy::HIDDEN.contains(&name.as_slice()) => {
                let mut r = p.to_vec();
                r[8..12].fill(0);
                r
            }
            Pending::Watch(Expect::Extension(_)) => p.to_vec(),
            Pending::Watch(Expect::Extensions) => without_hidden(order, p),
            Pending::Watch(Expect::Private) if self.may_see(who) => p.to_vec(),
            // As if the window had no such property.
            Pending::Watch(Expect::Private) => no_property(p),
            // As if the property weren't there, unless it's a plain kind
            // (its type is at 8; 0: there's none anyway).
            Pending::Watch(Expect::Others) if order.u32(p, 8) == 0 || self.atoms.plain.contains(&order.u32(p, 8)) => p.to_vec(),
            Pending::Watch(Expect::Others | Expect::Absent) => no_property(p),
            Pending::Watch(Expect::Keymap) => {
                let mut r = p.to_vec();
                if !self.has_keyboard(who) {
                    let end = r.len().min(40);
                    r[8..end].fill(0);
                }
                r
            }
            Pending::Watch(Expect::DeviceState) if self.has_keyboard(who) => p.to_vec(),
            Pending::Watch(Expect::DeviceState) => policy::without_keys_down(p),
            // (Taken where the answer came in: see `replies`.)
            Pending::Watch(Expect::BigRequests) => p.to_vec(),
        }
    }

    /// Which keys are down is for whoever has the keyboard: the focus is
    /// on one of its windows.
    fn has_keyboard(&self, who: Proc) -> bool {
        let focus = self.control.get_input_focus().ok().and_then(|c| c.reply().ok()).map_or(0, |r| r.focus);
        focus > 1 && self.state.lock().unwrap().owners.get(&(focus & !self.mask)).copied() == Some(who)
    }
}

/// A grab's answer, AlreadyGrabbed, in place of `p` (GetInputFocus's):
/// the core's has the status at 1; XInput's, its request there and the
/// status at 8.
fn already_grabbed(p: &[u8], minor: u8) -> Vec<u8> {
    const ALREADY_GRABBED: u8 = 1;
    let mut r = vec![0u8; 32];
    r[0] = 1;
    r[2..4].copy_from_slice(&p[2..4]);
    if minor == 0 {
        r[1] = ALREADY_GRABBED;
    } else {
        r[1] = minor;
        r[8] = ALREADY_GRABBED;
    }
    r
}

/// GetProperty's answer for a property that isn't there, in place of `p`.
fn no_property(p: &[u8]) -> Vec<u8> {
    let mut r = vec![0u8; 32];
    r[0] = 1;
    r[2..4].copy_from_slice(&p[2..4]);
    r
}

/// One program's connection, as both ways through the gate know it.
struct Link {
    order: Order,
    setup: Setup,
    who: Proc,
    uid: u32,
    /// Requests whose answers are looked at or made up, by their number.
    pending: Mutex<HashMap<u16, Pending>>,
    /// The longest request it may send with BIG-REQUESTS' header (4-byte
    /// units): 0 until it has turned that on and the display has answered.
    longest: AtomicU32,
}

/// Programs the gate doesn't need to look at: everything passed on, files too.
fn pump(from: &UnixStream, to: &UnixStream) -> io::Result<()> {
    let (mut buf, mut fds) = (vec![0u8; 64 * 1024], Vec::<OwnedFd>::new());
    loop {
        let n = sock::recv(from, &mut buf, &mut fds)?;
        if n == 0 {
            return Ok(());
        }
        sock::send(to, &buf[..n], &mut fds)?;
    }
}

/// A request's answer the gate makes up or changes.
#[derive(Debug, PartialEq, Eq)]
pub enum Pending {
    /// A black picture, its size from the drawable's depth (GetGeometry's reply).
    Black {
        shm: bool,
        format: u8,
        w: u16,
        h: u16,
        plane_mask: u32,
    },
    Watch(Expect),
    /// A grab refused: the answer says someone else has it (see
    /// `Deny::Grabbed`).
    Grabbed(u8),
}

/// What's sent instead of a request that may not go through.
fn denied(r: &Req, deny: Deny, read: Option<Read>, seq: u16, pending: &Mutex<HashMap<u16, Pending>>) -> Vec<u8> {
    let mut b = r.bytes.to_vec();
    match (deny, read) {
        (Deny::Black, Some(Read::Image { shm, drawable, format, w, h, plane_mask })) => {
            pending.lock().unwrap().insert(seq, Pending::Black { shm, format, w, h, plane_mask });
            // Its depth, under the same number: the made-up picture's reply.
            b = vec![xproto::GET_GEOMETRY_REQUEST, 0, 0, 0, 0, 0, 0, 0];
            r.order.put_u16(&mut b, 2, 2);
            r.order.put_u32(&mut b, 4, drawable);
        }
        (Deny::Clear(at), _) => {
            let at = r.at(at);
            if b.len() >= at + 4 {
                r.order.put_u32(&mut b, at, 0);
            }
        }
        (Deny::Grabbed(minor), _) => {
            // GetInputFocus in its place, for an answer under the same
            // number, which becomes the grab's (see `answer`).
            pending.lock().unwrap().insert(seq, Pending::Grabbed(minor));
            b = vec![xproto::GET_INPUT_FOCUS_REQUEST, 0, 0, 0];
            r.order.put_u16(&mut b, 2, 1);
        }
        (Deny::NothingCopied, _) => {
            // SendEvent of SelectionNotify, property None, to its own window,
            // as an owner with nothing to give would send.
            let (requestor, selection, target, time) = (r.u32(4).unwrap_or(0), r.u32(8).unwrap_or(0), r.u32(12).unwrap_or(0), r.u32(20).unwrap_or(0));
            b = vec![0u8; 44];
            b[0] = xproto::SEND_EVENT_REQUEST;
            r.order.put_u16(&mut b, 2, 11);
            r.order.put_u32(&mut b, 4, requestor);
            b[12] = xproto::SELECTION_NOTIFY_EVENT;
            r.order.put_u32(&mut b, 16, time);
            r.order.put_u32(&mut b, 20, requestor);
            r.order.put_u32(&mut b, 24, selection);
            r.order.put_u32(&mut b, 28, target);
        }
        _ => b[0] = policy::NO_OPERATION,
    }
    b
}

/// A black GetImage (or MIT-SHM GetImage) reply in place of `geometry`, GetGeometry's.
#[allow(clippy::too_many_arguments)]
pub fn black(setup: &Setup, order: Order, geometry: &[u8], shm: bool, format: u8, w: u16, h: u16, plane_mask: u32) -> Vec<u8> {
    let depth = geometry[1];
    let bytes = wire::image_bytes(setup, format, depth, plane_mask, w, h);
    let visual = setup.roots.first().filter(|r| r.2 == depth).map_or(0, |r| r.1);
    let mut r = vec![0u8; 32];
    r[0] = 1;
    r[1] = depth;
    r[2..4].copy_from_slice(&geometry[2..4]);
    order.put_u32(&mut r, 8, visual);
    if shm {
        // The picture would be in the program's shared memory: it's left as it was.
        order.put_u32(&mut r, 12, bytes as u32);
    } else {
        let padded = wire::pad4(bytes);
        order.put_u32(&mut r, 4, (padded / 4) as u32);
        r.resize(32 + padded, 0);
    }
    r
}

/// ListExtensions' reply without the hidden ones.
pub fn without_hidden(order: Order, p: &[u8]) -> Vec<u8> {
    let mut names = Vec::new();
    let mut at = 32;
    for _ in 0..p[1] {
        let Some(&n) = p.get(at) else { break };
        let Some(name) = p.get(at + 1..at + 1 + usize::from(n)) else { break };
        if !policy::HIDDEN.contains(&name) {
            names.push(name);
        }
        at += 1 + usize::from(n);
    }
    let mut r = p[..32].to_vec();
    r[1] = names.len() as u8;
    for n in &names {
        r.push(n.len() as u8);
        r.extend_from_slice(n);
    }
    r.resize(32 + wire::pad4(r.len() - 32), 0);
    let units = ((r.len() - 32) / 4) as u32;
    order.put_u32(&mut r, 4, units);
    r
}

/// The display as one program's requests see it.
struct Seen<'a> {
    gate: &'a Gate,
    who: Proc,
    uid: u32,
    /// For xclip, the program that started it (see `trust::clipboard_helper_for`):
    /// it pastes for that one, while that one is in use.
    for_program: Option<Proc>,
}

impl World for Seen<'_> {
    fn mine(&self, id: u32) -> bool {
        id != 0 && self.gate.state.lock().unwrap().owners.get(&(id & !self.gate.mask)) == Some(&self.who)
    }

    fn root(&self) -> u32 {
        self.gate.root
    }

    fn background(&self) -> u32 {
        self.gate.background.load(Ordering::Relaxed)
    }

    fn may_use_shm(&self, shmid: u32) -> bool {
        // SAFETY: shmid_ds is plain data, filled by IPC_STAT.
        let mut ds: libc::shmid_ds = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        if unsafe { libc::shmctl(shmid as i32, libc::IPC_STAT, &mut ds) } != 0 {
            return false;
        }
        let (perm, mode) = (&ds.shm_perm, u32::from(ds.shm_perm.mode as u16));
        // Its own, or anyone's.
        perm.uid == self.uid || perm.cuid == self.uid || mode & 0o006 == 0o006
    }

    /// Being used by the person: it has the keyboard, or the desktop says
    /// its window is the one in use (the keyboard may still be on its way
    /// there after a click), or it's under the mouse pointer (a right-click
    /// menu's Paste: the program asks what there is to paste while it
    /// builds the menu, before focus has moved). Not: a program in the
    /// background the person isn't using or pointing at.
    fn key_grab(&self) -> bool {
        let mut s = self.gate.state.lock().unwrap();
        let n = s.key_grabs.entry(self.who).or_insert(0);
        *n += 1;
        *n <= policy::MOST_KEY_GRABS
    }

    fn may_take_input(&self) -> bool {
        // Not from a password box (or the lock or logon screen) that has
        // the keyboard: whatever the pointer's over, as a window kept under
        // it could be.
        let focus = self.gate.control.get_input_focus().ok().and_then(|c| c.reply().ok()).map_or(0, |r| r.focus);
        let holder = (focus > 1).then(|| self.gate.state.lock().unwrap().owners.get(&(focus & !self.gate.mask)).copied()).flatten();
        if holder.is_some_and(|h| h != self.who && trust::takes_passwords(h.pid)) {
            return false;
        }
        // The keyboard or the desktop's say, not the pointer: a window of
        // its own laid over another program's (a see-through one, or a
        // look-alike) is under the pointer wherever the person clicks, and
        // would let it take what they type there.
        self.in_use(self.who, false) || self.for_program.is_some_and(|p| self.in_use(p, false))
    }

    fn kin(&self, id: u32) -> bool {
        if id == 0 {
            return false;
        }
        let base = id & !self.gate.mask;
        let (owner, owner_trusted) = {
            let s = self.gate.state.lock().unwrap();
            let Some(&owner) = s.owners.get(&base) else { return false };
            (owner, s.trusted.contains(&base))
        };
        kin_of(self.who, owner, owner_trusted, trust::started_by)
    }

    fn focused(&self) -> bool {
        if self.in_use(self.who, true) {
            return true;
        }
        self.for_program.is_some_and(|p| self.in_use(p, true))
    }
}

/// Whether a window of `owner`'s is `who`'s, or its family's: a program
/// that started it (a player drawing in the window of the program that
/// started it, `mpv --wid`), or one it started. Never through a program the
/// gate trusts: the window manager owns every window's frame, and
/// everything started from the Start menu descends from it, so through it
/// any program would be family of every other program's window.
fn kin_of(who: Proc, owner: Proc, owner_trusted: bool, started_by: impl Fn(u32, (u32, u64)) -> bool) -> bool {
    owner == who || (!owner_trusted && (started_by(who.pid, (owner.pid, owner.start)) || started_by(owner.pid, (who.pid, who.start))))
}

impl Seen<'_> {
    /// One of `who`'s windows has the keyboard, is the active one, or (with
    /// `pointer`) is under the pointer: it's the program being used.
    fn in_use(&self, who: Proc, pointer: bool) -> bool {
        let owns = |id: u32| id != 0 && self.gate.state.lock().unwrap().owners.get(&(id & !self.gate.mask)) == Some(&who);
        let c = &self.gate.control;
        let focus = c.get_input_focus().ok().and_then(|c| c.reply().ok()).map_or(0, |r| r.focus);
        if focus > 1 && owns(focus) {
            return true;
        }
        let active = c
            .get_property(false, self.gate.root, self.gate.active_atom, AtomEnum::WINDOW, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut v| v.next()))
            .unwrap_or(0);
        if active != 0 && owns(active) {
            return true;
        }
        if !pointer {
            return false;
        }
        // Down from the screen through the desktop's frames to the window
        // the pointer is over.
        let mut win = self.gate.root;
        for _ in 0..8 {
            let Some(r) = c.query_pointer(win).ok().and_then(|c| c.reply().ok()) else { break };
            if r.child == 0 {
                break;
            }
            if owns(r.child) {
                return true;
            }
            win = r.child;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LE: Order = Order(true);

    /// A family of processes: the window manager (10) started a shell (20),
    /// which started a player (30); a menu program (40) is the window
    /// manager's too.
    #[test]
    fn family_never_through_a_trusted_program() {
        let p = |pid| Proc { pid, start: u64::from(pid) * 7 };
        let parents = |pid: u32| match pid {
            30 => Some(20),
            20 | 40 => Some(10),
            _ => None,
        };
        let started_by = |pid: u32, older: (u32, u64)| {
            let mut q = pid;
            while let Some(up) = parents(q) {
                if up == older.0 {
                    return p(up).start == older.1;
                }
                q = up;
            }
            false
        };
        let (wm, shell, player, menu_program) = (p(10), p(20), p(30), p(40));
        assert!(kin_of(menu_program, menu_program, false, started_by), "its own");
        assert!(kin_of(player, shell, false, started_by), "the program that started it");
        assert!(kin_of(shell, player, false, started_by), "one it started");
        assert!(!kin_of(menu_program, wm, true, started_by), "not the window manager's frames, around every window");
        assert!(!kin_of(menu_program, shell, false, started_by), "not another program the window manager started");
        assert!(kin_of(menu_program, wm, false, started_by), "(were the window manager not trusted, it would be)");
    }

    #[test]
    fn a_black_picture_the_right_size() {
        let setup = Setup { bitmap_pad: 32, formats: vec![(24, 32, 32)], roots: vec![(0x100, 0x21, 24)], ..Default::default() };
        let mut geometry = [0u8; 32];
        geometry[0] = 1;
        geometry[1] = 24;
        geometry[2] = 7;
        let r = black(&setup, LE, &geometry, false, 2, 10, 5, !0);
        assert_eq!(r.len(), 32 + 10 * 5 * 4);
        assert_eq!((r[0], r[1], LE.u16(&r, 2)), (1, 24, 7));
        assert_eq!(LE.u32(&r, 4), 50);
        assert_eq!(LE.u32(&r, 8), 0x21, "the screen's visual");
        assert!(r[32..].iter().all(|&b| b == 0));
        let s = black(&setup, LE, &geometry, true, 2, 10, 5, !0);
        assert_eq!((s.len(), LE.u32(&s, 4), LE.u32(&s, 12)), (32, 0, 200));
    }

    #[test]
    fn denied_requests() {
        let pending = Mutex::new(HashMap::new());
        let mut get = vec![73u8, 2, 5, 0];
        get.extend_from_slice(&0x100u32.to_le_bytes());
        get.extend_from_slice(&[0, 0, 0, 0, 10, 0, 5, 0, 255, 255, 255, 255]);
        let r = Req { order: LE, bytes: &get, big: false };
        let read = Read::Image { shm: false, drawable: 0x100, format: 2, w: 10, h: 5, plane_mask: !0 };
        let b = denied(&r, Deny::Black, Some(read), 9, &pending);
        assert_eq!(b, [14, 0, 2, 0, 0, 1, 0, 0], "GetGeometry of the same drawable");
        assert!(matches!(pending.lock().unwrap().get(&9), Some(Pending::Black { w: 10, h: 5, .. })));
        assert_eq!(denied(&r, Deny::NoOp, None, 10, &pending)[0], 127);
        assert_eq!(&denied(&r, Deny::Clear(4), None, 11, &pending)[4..8], [0, 0, 0, 0]);
        // Pasting from the background: told nothing was copied.
        let mut paste = vec![24u8, 0, 6, 0];
        for v in [0x0400_0001u32, 0x99, 0x1f, 0x4d, 1234] {
            paste.extend_from_slice(&v.to_le_bytes());
        }
        let b = denied(&Req { order: LE, bytes: &paste, big: false }, Deny::NothingCopied, None, 12, &pending);
        assert_eq!((b.len(), b[0], LE.u16(&b, 2), LE.u32(&b, 4)), (44, 25, 11, 0x0400_0001), "SendEvent to its own window");
        assert_eq!(
            (b[12], LE.u32(&b, 16), LE.u32(&b, 20), LE.u32(&b, 24), LE.u32(&b, 28), LE.u32(&b, 32)),
            (31, 1234, 0x0400_0001, 0x99, 0x1f, 0),
            "SelectionNotify, no property"
        );
    }

    #[test]
    fn a_property_that_isnt_there() {
        let mut p = vec![1u8, 8, 0x34, 0x12, 2, 0, 0, 0, 31, 0, 0, 0];
        p.resize(40, b's');
        let r = no_property(&p);
        assert_eq!(r.len(), 32);
        assert_eq!((r[0], r[1], LE.u16(&r, 2), LE.u32(&r, 4), LE.u32(&r, 8)), (1, 0, 0x1234, 0, 0), "no format, no type, nothing after");
        assert!(r[8..].iter().all(|&b| b == 0));
    }

    #[test]
    fn hides_extensions_from_the_list() {
        let mut p = vec![1u8, 3, 1, 0, 0, 0, 0, 0];
        p.resize(32, 0);
        for n in [&b"RENDER"[..], b"XTEST", b"SHAPE"] {
            p.push(n.len() as u8);
            p.extend_from_slice(n);
        }
        p.resize(32 + wire::pad4(p.len() - 32), 0);
        let r = without_hidden(LE, &p);
        assert_eq!(r[1], 2);
        assert_eq!(&r[32..45], b"\x06RENDER\x05SHAPE");
        assert_eq!(r.len() % 4, 0);
        assert_eq!(LE.u32(&r, 4) as usize * 4, r.len() - 32);
    }
}
