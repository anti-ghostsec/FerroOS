//! A paired PC, as the drive sees it: links to it kept open (a few at once,
//! so a film playing doesn't wait behind a folder being listed), what it
//! shares, and whether it's there.

use crate::link::{self, ClientStream};
use crate::store::Peer;
use crate::wire::{self, Request, Response, ShareInfo};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Links kept open to one PC.
const POOL: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
/// The other PC closes a link after 20 seconds without a question
/// (link::tune): one quiet for longer than this isn't used again.
const KEEP_IDLE: Duration = Duration::from_secs(15);

pub struct Remote {
    pub peer: Mutex<Peer>,
    me: Arc<Vec<u8>>,
    /// Links kept open, with when each was last used.
    pool: Mutex<Vec<(ClientStream, Instant)>>,
    pub online: AtomicBool,
    pub shares: Mutex<Vec<ShareInfo>>,
}

impl Remote {
    pub fn new(peer: Peer, me: Arc<Vec<u8>>) -> Remote {
        Remote { peer: Mutex::new(peer), me, pool: Mutex::new(Vec::new()), online: AtomicBool::new(false), shares: Mutex::new(Vec::new()) }
    }

    pub fn name(&self) -> String {
        self.peer.lock().unwrap().name.clone()
    }

    pub fn key(&self) -> [u8; 32] {
        self.peer.lock().unwrap().key
    }

    pub fn addr(&self) -> Option<SocketAddr> {
        self.peer.lock().unwrap().addr
    }

    fn connect(&self) -> std::io::Result<ClientStream> {
        let peer = self.peer.lock().unwrap().clone();
        let addr = peer.addr.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not found yet"))?;
        link::connect(addr, &self.me, &peer, CONNECT_TIMEOUT)
    }

    /// Asks it something. A link that fails is dropped and the PC counted
    /// as away until it answers again.
    pub fn call(&self, req: &Request) -> Response {
        if !self.online.load(Ordering::Relaxed) {
            return Response::Err(libc::EHOSTUNREACH);
        }
        let msg = req.encode();
        // Links kept open first (any of them may have been closed at the
        // other end meanwhile), then a new link, and for what only looks a
        // second one (Wi-Fi drops the odd packet, and one lost shouldn't
        // fail a comic): only if that fails too is the PC away.
        let looks = matches!(req, Request::Shares | Request::Stat { .. } | Request::List { .. } | Request::Read { .. } | Request::Statfs { .. });
        let mut fresh_left = if looks { 2 } else { 1 };
        loop {
            let kept = self.pooled();
            let fresh = kept.is_none();
            if fresh {
                if fresh_left == 0 {
                    break;
                }
                fresh_left -= 1;
            }
            let mut s = match kept {
                Some(s) => s,
                None => match self.connect() {
                    Ok(s) => s,
                    Err(_) => continue,
                },
            };
            let answer = wire::send(&mut s, &msg).and_then(|_| wire::recv(&mut s)).and_then(|b| Response::decode(&b));
            match answer {
                Ok(r) => {
                    self.keep(s);
                    return r;
                }
                Err(_) => continue,
            }
        }
        self.gone();
        Response::Err(libc::EHOSTUNREACH)
    }

    /// Checks it's there and what it shares, with a new link. True when it
    /// answered. (One that was there is asked twice before it's away.)
    pub fn refresh(&self) -> bool {
        let ask = || {
            self.connect().and_then(|mut s| {
                wire::send(&mut s, &Request::Shares.encode())?;
                let r = Response::decode(&wire::recv(&mut s)?)?;
                Ok((s, r))
            })
        };
        let mut answer = ask();
        if answer.is_err() && self.online.load(Ordering::Relaxed) {
            answer = ask();
        }
        match answer {
            Ok((s, Response::Shares(list))) => {
                *self.shares.lock().unwrap() = list.into_iter().filter(|s| crate::store::check_display_name(&s.name).is_ok()).collect();
                self.keep(s);
                self.online.store(true, Ordering::Relaxed);
                true
            }
            _ => {
                self.gone();
                false
            }
        }
    }

    /// A link kept open and used lately, if there is one (those quiet too
    /// long are closed here: the other end has, or soon will).
    fn pooled(&self) -> Option<ClientStream> {
        let mut pool = self.pool.lock().unwrap();
        pool.retain(|(_, used)| used.elapsed() < KEEP_IDLE);
        pool.pop().map(|(s, _)| s)
    }

    fn keep(&self, s: ClientStream) {
        let mut pool = self.pool.lock().unwrap();
        if pool.len() < POOL {
            pool.push((s, Instant::now()));
        }
    }

    pub fn gone(&self) {
        self.online.store(false, Ordering::Relaxed);
        self.pool.lock().unwrap().clear();
    }
}
