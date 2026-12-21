//! A paired PC, as the drive sees it: links to it kept open (a few at once,
//! so a film playing doesn't wait behind a folder being listed), what it
//! shares, and whether it's there.

use crate::link::{self, ClientStream};
use crate::store::Peer;
use crate::wire::{self, Request, Response, ShareInfo};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Links kept open to one PC.
const POOL: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);

pub struct Remote {
    pub peer: Mutex<Peer>,
    me: Arc<Vec<u8>>,
    pool: Mutex<Vec<ClientStream>>,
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
        for _ in 0..2 {
            let s = self.pool.lock().unwrap().pop();
            let mut s = match s {
                Some(s) => s,
                None => match self.connect() {
                    Ok(s) => s,
                    Err(_) => break,
                },
            };
            let answer = wire::send(&mut s, &msg).and_then(|_| wire::recv(&mut s)).and_then(|b| Response::decode(&b));
            match answer {
                Ok(r) => {
                    let mut pool = self.pool.lock().unwrap();
                    if pool.len() < POOL {
                        pool.push(s);
                    }
                    return r;
                }
                // A link kept open may have been closed at the other end
                // meanwhile: one more try on a new one.
                Err(_) => continue,
            }
        }
        self.gone();
        Response::Err(libc::EHOSTUNREACH)
    }

    /// Checks it's there and what it shares, with a new link. True when it
    /// answered.
    pub fn refresh(&self) -> bool {
        let answer = self.connect().and_then(|mut s| {
            wire::send(&mut s, &Request::Shares.encode())?;
            let r = Response::decode(&wire::recv(&mut s)?)?;
            Ok((s, r))
        });
        match answer {
            Ok((s, Response::Shares(list))) => {
                *self.shares.lock().unwrap() = list.into_iter().filter(|s| crate::store::check_display_name(&s.name).is_ok()).collect();
                let mut pool = self.pool.lock().unwrap();
                if pool.len() < POOL {
                    pool.push(s);
                }
                self.online.store(true, Ordering::Relaxed);
                true
            }
            _ => {
                self.gone();
                false
            }
        }
    }

    pub fn gone(&self) {
        self.online.store(false, Ordering::Relaxed);
        self.pool.lock().unwrap().clear();
    }
}
