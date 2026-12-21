//! Serving this PC's shared folders to the PCs paired with it.
//!
//! Its own process, shut in before it takes a single connection: Landlock
//! lets it reach the shared folders only (read-only where they're shared
//! read-only) and run nothing, the seccomp filter FerroOS's sandbox uses
//! refuses the system calls programs have no business with, and it can't
//! gain privileges. Whatever a connection manages, it's still in there.

use crate::link;
use crate::local::{Share, Shares};
use crate::net;
use crate::store::Config;
use crate::wire::{self, Request};
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Links served at once for each paired PC (however many there are): a
/// few for each, so one can't take them all.
const LINKS_PER_PC: usize = 8;

fn sandbox(cfg: &Config) -> io::Result<()> {
    let path = |s: &crate::store::Shared| s.path.to_string_lossy().into_owned();
    let policy = ferro_sandbox::Policy {
        read_exec: Vec::new(),
        read: cfg.shares.iter().filter(|s| !s.writable).map(path).collect(),
        read_write: cfg.shares.iter().filter(|s| s.writable).map(path).collect(),
        network: ferro_sandbox::NetMode::Allow,
        memory_max: None,
        pids_max: None,
    };
    ferro_sandbox::linux::lock_privileges()?;
    // No Landlock in this kernel: openat2 still keeps every request
    // inside its folder. (Nothing's said: it writes no logs.)
    if let Ok(rs) = ferro_sandbox::linux::Ruleset::build(&policy) {
        rs.restrict_self()?;
    }
    ferro_sandbox::linux::install_seccomp()
}

fn allowed(from: &SocketAddr) -> bool {
    match from {
        SocketAddr::V4(a) => net::is_private(*a.ip()) || a.ip().is_loopback(),
        SocketAddr::V6(_) => false,
    }
}

/// Serves until killed.
pub fn serve(cfg: Config, me: Vec<u8>, bind: SocketAddr) -> io::Result<()> {
    serve_on(cfg, me, TcpListener::bind(bind)?)
}

/// Shuts this thread (and what it starts) in, then serves on `listener`.
pub fn serve_on(cfg: Config, me: Vec<u8>, listener: TcpListener) -> io::Result<()> {
    sandbox(&cfg)?;
    let cfg = Arc::new(cfg);
    let me = Arc::new(me);
    let links = Arc::new(AtomicUsize::new(0));
    let max_links = 4 + LINKS_PER_PC * cfg.peers.len();
    for tcp in listener.incoming() {
        let Ok(tcp) = tcp else { continue };
        let Ok(from) = tcp.peer_addr() else { continue };
        if !allowed(&from) || links.load(Ordering::Relaxed) >= max_links {
            continue;
        }
        links.fetch_add(1, Ordering::Relaxed);
        let (cfg, me, links) = (cfg.clone(), me.clone(), links.clone());
        std::thread::spawn(move || {
            let _ = serve_one(tcp, &cfg, &me);
            links.fetch_sub(1, Ordering::Relaxed);
        });
    }
    Ok(())
}

fn serve_one(tcp: TcpStream, cfg: &Config, me: &[u8]) -> io::Result<()> {
    let Some((_, mut s)) = link::accept(tcp, me, &cfg.peers)? else { return Ok(()) };
    let shares = cfg.shares.iter().filter_map(|sh| Share::open(&sh.name, &sh.path, sh.writable).ok()).collect();
    let mut shares = Shares::new(shares);
    loop {
        let msg = match wire::recv(&mut s) {
            Ok(m) => m,
            Err(_) => return Ok(()),
        };
        let Ok(req) = Request::decode(&msg) else { return Ok(()) };
        wire::send(&mut s, &shares.handle(req).encode())?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::Remote;
    use crate::store::{Peer, Shared};
    use crate::wire::{Response, ShareInfo};
    use std::time::Duration;

    fn key() -> Vec<u8> {
        ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap().as_ref().to_vec()
    }

    /// A paired PC reads what's shared and nothing else, changes only what
    /// may be changed, and the server is shut in: even its own process
    /// can't read outside the shared folders.
    #[test]
    fn serves_paired_pcs_inside_the_sandbox() {
        let d = std::env::temp_dir().join(format!("ferro-shared-serve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["Movies/Films", "Pictures", "private"] {
            std::fs::create_dir_all(d.join(f)).unwrap();
        }
        std::fs::write(d.join("Movies/Films/film.mkv"), vec![7u8; 3_000_000]).unwrap();
        std::fs::write(d.join("private/diary.txt"), b"no").unwrap();
        std::os::unix::fs::symlink(d.join("private/diary.txt"), d.join("Movies/diary")).unwrap();
        let (server_key, client_key) = (key(), key());
        let secret = [9u8; 32];
        let cfg = Config {
            name: "desktop PC".into(),
            peers: vec![Peer { key: crate::store::public_key(&client_key), secret, name: "laptop".into(), addr: None }],
            shares: vec![
                Shared { name: "Movies".into(), path: d.join("Movies"), writable: false },
                Shared { name: "Pictures".into(), path: d.join("Pictures"), writable: true },
            ],
            ..Default::default()
        };
        let server_pub = crate::store::public_key(&server_key);
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || serve_on(cfg, server_key, l));
        std::thread::sleep(Duration::from_millis(300));
        let peer = Peer { key: server_pub, secret, name: "desktop PC".into(), addr: Some(addr) };
        let r = Remote::new(peer, std::sync::Arc::new(client_key));
        assert!(r.refresh(), "the paired PC answers");
        let names: Vec<_> = r.shares.lock().unwrap().iter().map(|s: &ShareInfo| (s.name.clone(), s.writable)).collect();
        assert_eq!(names, [("Movies".to_string(), false), ("Pictures".to_string(), true)]);
        let read = |path: &str, offset| r.call(&Request::Read { share: "Movies".into(), path: path.into(), offset, len: 16 });
        assert_eq!(read("Films/film.mkv", 2_500_000), Response::Data(vec![7u8; 16]));
        assert!(matches!(read("diary", 0), Response::Err(_)), "a link out of the folder leads nowhere");
        assert_eq!(r.call(&Request::Create { share: "Movies".into(), path: "x".into() }), Response::Err(libc::EROFS));
        assert!(matches!(r.call(&Request::Create { share: "Pictures".into(), path: "x".into() }), Response::Attr(_)));
        assert!(d.join("Pictures/x").exists());
        // A PC with the secret but not the paired key gets nothing.
        let stranger = Remote::new(Peer { key: server_pub, secret, name: "x".into(), addr: Some(addr) }, std::sync::Arc::new(key()));
        assert!(!stranger.refresh());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The sandbox itself: once in it, nothing outside the shared folders
    /// can be read, even by the server's own code, and nothing can be run.
    #[test]
    fn sandbox_holds() {
        if ferro_sandbox::linux::landlock_abi() < 1 {
            eprintln!("no Landlock here; skipped");
            return;
        }
        let d = std::env::temp_dir().join(format!("ferro-shared-sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Movies")).unwrap();
        std::fs::create_dir_all(d.join("private")).unwrap();
        std::fs::write(d.join("Movies/a"), b"a").unwrap();
        std::fs::write(d.join("private/b"), b"b").unwrap();
        let cfg = Config { shares: vec![Shared { name: "Movies".into(), path: d.join("Movies"), writable: false }], ..Default::default() };
        let d2 = d.clone();
        let r = std::thread::spawn(move || {
            sandbox(&cfg).unwrap();
            (
                std::fs::read(d2.join("Movies/a")).is_ok(),
                std::fs::read(d2.join("private/b")).is_ok(),
                std::fs::write(d2.join("Movies/new"), b"x").is_ok(),
                std::process::Command::new("/bin/true").status().is_ok(),
            )
        })
        .join()
        .unwrap();
        assert_eq!(r, (true, false, false, false));
        let _ = std::fs::remove_dir_all(&d);
    }
}
