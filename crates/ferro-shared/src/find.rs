//! Finding paired PCs that have moved (a new address from the router).
//!
//! A PC looking sends one packet to the home network: a random value and,
//! for each PC it's looking for, a tag made from that value and the secret
//! the two share. Only that PC can tell its tag from random bytes, and only
//! it answers, with a tag of its own. To anyone else both packets are
//! noise: nothing says what sent them, what for, or which PCs are paired.

use crate::link::{random, same};
use crate::net;
use ring::hmac;
use std::net::{IpAddr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::Mutex;
use std::time::Duration;

const ASK: &[u8; 4] = b"FSF1";
const HERE: &[u8; 4] = b"FSR1";
const TAG: usize = 16;
const NONCE: usize = 16;
/// The most PCs one packet looks for: more are asked for in more packets.
const MAX_ASKED: usize = 32;

fn tag(secret: &[u8; 32], what: &[u8], nonce: &[u8]) -> [u8; TAG] {
    let k = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let mut ctx = hmac::Context::with_key(&k);
    ctx.update(what);
    ctx.update(nonce);
    ctx.sign().as_ref()[..TAG].try_into().unwrap()
}

pub struct Finder {
    sock: UdpSocket,
    /// The last question asked, to know answers to it.
    asked: Mutex<[u8; NONCE]>,
}

/// Something heard: a paired PC (by its secret's place in `secrets`) is at
/// this address.
pub struct Heard {
    pub index: usize,
    pub addr: IpAddr,
}

impl Finder {
    pub fn bind_on(addr: SocketAddr) -> std::io::Result<Finder> {
        let sock = UdpSocket::bind(addr)?;
        sock.set_broadcast(true)?;
        sock.set_read_timeout(Some(Duration::from_millis(500)))?;
        Ok(Finder { sock, asked: Mutex::new(random()) })
    }

    /// Asks the home network for these PCs (their secrets).
    pub fn ask(&self, secrets: &[[u8; 32]]) {
        self.ask_to(secrets, &net::lans().iter().map(|l| SocketAddr::V4(SocketAddrV4::new(l.broadcast, crate::link::PORT))).collect::<Vec<_>>());
    }

    pub fn ask_to(&self, secrets: &[[u8; 32]], to: &[SocketAddr]) {
        if secrets.is_empty() {
            return;
        }
        // One question, in as many packets as it takes: any number of PCs.
        let nonce: [u8; NONCE] = random();
        *self.asked.lock().unwrap() = nonce;
        for group in secrets.chunks(MAX_ASKED) {
            let mut pkt = ASK.to_vec();
            pkt.extend_from_slice(&nonce);
            for s in group {
                pkt.extend_from_slice(&tag(s, b"find", &nonce));
            }
            for a in to {
                let _ = self.sock.send_to(&pkt, a);
            }
        }
    }

    /// Waits a little for one packet: answers questions meant for this PC
    /// (`secrets`: the PCs paired with it), and says who was heard from,
    /// asking or answering.
    pub fn listen(&self, secrets: &[[u8; 32]]) -> Option<Heard> {
        let mut buf = [0u8; 4 + NONCE + TAG * MAX_ASKED];
        let (n, from) = self.sock.recv_from(&mut buf).ok()?;
        let ok_from = match from {
            SocketAddr::V4(a) => net::is_private(*a.ip()) || a.ip().is_loopback(),
            SocketAddr::V6(_) => false,
        };
        if !ok_from || n < 4 + NONCE {
            return None;
        }
        let (kind, rest) = buf[..n].split_at(4);
        let (nonce, tags) = rest.split_at(NONCE);
        if kind == ASK {
            for t in tags.as_chunks::<TAG>().0 {
                if let Some(index) = secrets.iter().position(|s| same(&tag(s, b"find", nonce), t)) {
                    let mut reply = HERE.to_vec();
                    reply.extend_from_slice(nonce);
                    reply.extend_from_slice(&tag(&secrets[index], b"here", nonce));
                    let _ = self.sock.send_to(&reply, from);
                    return Some(Heard { index, addr: from.ip() });
                }
            }
        } else if kind == HERE && tags.len() == TAG {
            let asked = *self.asked.lock().unwrap();
            if !same(nonce, &asked) {
                return None;
            }
            if let Some(index) = secrets.iter().position(|s| same(&tag(s, b"here", nonce), tags)) {
                return Some(Heard { index, addr: from.ip() });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_paired_answer() {
        let a = Finder::bind_on("127.0.0.1:0".parse().unwrap()).unwrap();
        let b = Finder::bind_on("127.0.0.1:0".parse().unwrap()).unwrap();
        let c = Finder::bind_on("127.0.0.1:0".parse().unwrap()).unwrap();
        let ab = [1u8; 32];
        let ac = [2u8; 32];
        let b_addr = b.sock.local_addr().unwrap();
        let c_addr = c.sock.local_addr().unwrap();
        // a looks for b only.
        a.ask_to(&[ab], &[b_addr, c_addr]);
        let heard = b.listen(&[ab]).expect("b hears a");
        assert_eq!(heard.index, 0);
        assert!(c.listen(&[ac]).is_none(), "c isn't asked for and stays quiet");
        let answer = a.listen(&[ab]).expect("a hears b answer");
        assert_eq!(answer.index, 0);
        assert!(a.listen(&[ab]).is_none(), "nothing from c");
    }

    /// However many PCs are paired, each is asked for and answers.
    #[test]
    fn any_number_of_pcs() {
        let a = Finder::bind_on("127.0.0.1:0".parse().unwrap()).unwrap();
        let b = Finder::bind_on("127.0.0.1:0".parse().unwrap()).unwrap();
        let many: Vec<[u8; 32]> = (0..100u8).map(|i| [i; 32]).collect();
        // b is the 90th PC a looks for: in the third packet.
        a.ask_to(&many, &[b.sock.local_addr().unwrap()]);
        let mut heard = None;
        for _ in 0..4 {
            if let Some(h) = b.listen(&[[89u8; 32]]) {
                heard = Some(h);
                break;
            }
        }
        assert!(heard.is_some(), "the 90th PC hears it's being looked for");
        assert_eq!(a.listen(&many).map(|h| h.index), Some(89));
    }
}
