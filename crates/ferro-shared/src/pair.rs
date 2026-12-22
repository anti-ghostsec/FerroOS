//! Pairing two PCs: one shows a code, the other's user types it.
//!
//! The code is checked with SPAKE2, a password-authenticated key exchange:
//! someone watching the network learns nothing that helps guess it, and
//! someone pretending to be the other PC gets one guess, after which the
//! code is used up. With the key both ends then share, each sends the
//! other its public key, its name and half of the secret the two will keep
//! (see `link.rs`), encrypted.
//!
//! Finding the PC showing the code: the other asks the home network once,
//! on the pairing port, which is open only while a code is shown; only a PC
//! showing a code answers.

use crate::link::{random, PAIR_PORT};
use crate::net;
use crate::store::{self, Peer};
use crate::wire;
use ring::aead;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

const ASK: &[u8] = b"ferro-shared pair? v1";
const HERE: &[u8] = b"ferro-shared pair! v1";
const SPAKE_ID: &[u8] = b"ferro-shared pairing v1";
/// How long a code is good for.
pub const CODE_LIFE: Duration = Duration::from_secs(5 * 60);

/// A new code: eight digits, shown as `1234 5678`.
pub fn new_code() -> String {
    let n = u64::from_le_bytes(random::<8>()) % 100_000_000;
    format!("{n:08}")
}

pub fn show_code(code: &str) -> String {
    format!("{} {}", &code[..4], &code[4..])
}

/// A code as typed: digits only, spaces and dashes left out.
pub fn read_code(typed: &str) -> Option<String> {
    let d: String = typed.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    (d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit())).then_some(d)
}

fn key_for(shared: &[u8], label: &[u8]) -> aead::LessSafeKey {
    let prk = ring::hkdf::Salt::new(ring::hkdf::HKDF_SHA256, b"ferro-shared pair keys").extract(shared);
    let labels = [label];
    let okm = prk.expand(&labels, &aead::CHACHA20_POLY1305).expect("a 32-byte key");
    aead::LessSafeKey::new(aead::UnboundKey::from(okm))
}

/// What each side sends once the code checks out.
struct Card {
    key: [u8; 32],
    half: [u8; 32],
    name: String,
}

fn seal(k: &aead::LessSafeKey, c: &Card) -> Vec<u8> {
    let mut b = c.key.to_vec();
    b.extend_from_slice(&c.half);
    b.extend_from_slice(c.name.as_bytes());
    // Each key seals one message only, so a fixed nonce is safe.
    k.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::empty(), &mut b).expect("sealing");
    b
}

fn open(k: &aead::LessSafeKey, mut b: Vec<u8>) -> io::Result<Card> {
    let wrong = || io::Error::new(io::ErrorKind::PermissionDenied, "the code didn't match");
    let plain = k.open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::empty(), &mut b).map_err(|_| wrong())?;
    if plain.len() < 64 {
        return Err(wrong());
    }
    let name = String::from_utf8(plain[64..].to_vec()).map_err(|_| wrong())?;
    store::check_display_name(&name).map_err(|_| wrong())?;
    Ok(Card { key: plain[..32].try_into().unwrap(), half: plain[32..64].try_into().unwrap(), name })
}

fn secret(host_half: &[u8; 32], join_half: &[u8; 32]) -> [u8; 32] {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(b"ferro-shared pair secret");
    ctx.update(host_half);
    ctx.update(join_half);
    ctx.finish().as_ref().try_into().unwrap()
}

fn exchange(tcp: &mut TcpStream, code: &str, mine: &Card, host: bool) -> io::Result<Peer> {
    let (state, msg) = Spake2::<Ed25519Group>::start_symmetric(&Password::new(code.as_bytes()), &Identity::new(SPAKE_ID));
    wire::send(tcp, &msg)?;
    let theirs = wire::recv(tcp)?;
    let shared = state.finish(&theirs).map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "the code didn't match"))?;
    let (my_label, their_label): (&[u8], &[u8]) = if host { (b"host", b"join") } else { (b"join", b"host") };
    wire::send(tcp, &seal(&key_for(&shared, my_label), mine))?;
    let card = open(&key_for(&shared, their_label), wire::recv(tcp)?)?;
    if card.key == mine.key {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "that's this PC"));
    }
    let s = if host { secret(&mine.half, &card.half) } else { secret(&card.half, &mine.half) };
    let addr = tcp.peer_addr().ok().map(|a| SocketAddr::new(a.ip(), crate::link::PORT));
    Ok(Peer { key: card.key, secret: s, name: card.name, addr })
}

/// Shows `code` to the network: waits (until `cancel` says stop, or the
/// code runs out) for one PC to come with it. Either way the code is then
/// used up.
pub fn host(code: &str, me: &[u8], my_name: &str, cancel: &dyn Fn() -> bool) -> io::Result<Peer> {
    let listener = TcpListener::bind(("0.0.0.0", PAIR_PORT))?;
    listener.set_nonblocking(true)?;
    let udp = UdpSocket::bind(("0.0.0.0", PAIR_PORT))?;
    udp.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mine = Card { key: store::public_key(me), half: random(), name: my_name.to_owned() };
    let until = Instant::now() + CODE_LIFE;
    loop {
        if cancel() || Instant::now() > until {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "no PC came with the code"));
        }
        let mut buf = [0u8; 64];
        if let Ok((n, from)) = udp.recv_from(&mut buf) {
            if &buf[..n] == ASK && is_lan(&from) {
                let _ = udp.send_to(HERE, from);
            }
        }
        match listener.accept() {
            Ok((mut tcp, from)) => {
                if !is_lan(&from) {
                    continue;
                }
                tcp.set_nonblocking(false)?;
                tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
                return exchange(&mut tcp, code, &mine, true);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
}

fn is_lan(a: &SocketAddr) -> bool {
    match a {
        SocketAddr::V4(v) => net::is_private(*v.ip()) || v.ip().is_loopback(),
        SocketAddr::V6(_) => false,
    }
}

/// Looks for a PC showing a code on the home network.
pub fn find_host() -> io::Result<SocketAddr> {
    let udp = UdpSocket::bind(("0.0.0.0", 0))?;
    udp.set_broadcast(true)?;
    udp.set_read_timeout(Some(Duration::from_millis(300)))?;
    let lans = net::lans();
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        for l in &lans {
            let _ = udp.send_to(ASK, SocketAddrV4::new(l.broadcast, PAIR_PORT));
        }
        // Some networks pass only the all-ones broadcast on.
        let _ = udp.send_to(ASK, SocketAddrV4::new(Ipv4Addr::BROADCAST, PAIR_PORT));
        let mut buf = [0u8; 64];
        if let Ok((n, from)) = udp.recv_from(&mut buf) {
            if &buf[..n] == HERE && is_lan(&from) {
                return Ok(SocketAddr::new(from.ip(), PAIR_PORT));
            }
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "no PC on this network is showing a code: check the other PC still shows one, and is on this network too (or type its address after the code)"))
}

/// Pairs with the PC at `host` showing `code`.
pub fn join(host: SocketAddr, code: &str, me: &[u8], my_name: &str) -> io::Result<Peer> {
    let mut tcp = TcpStream::connect_timeout(&host, Duration::from_secs(5))?;
    tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
    let mine = Card { key: store::public_key(me), half: random(), name: my_name.to_owned() };
    exchange(&mut tcp, code, &mine, false)
}

/// The loopback address, for tests.
#[allow(dead_code)]
pub fn local() -> SocketAddr {
    SocketAddr::new(Ipv4Addr::LOCALHOST.into(), PAIR_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap().as_ref().to_vec()
    }

    #[test]
    fn codes() {
        let c = new_code();
        assert_eq!(c.len(), 8);
        assert_eq!(read_code(&show_code(&c)).unwrap(), c);
        assert_eq!(read_code(" 1234-5678 ").unwrap(), "12345678");
        assert!(read_code("1234567").is_none());
        assert!(read_code("1234567a").is_none());
    }

    #[test]
    fn pairs_with_the_right_code_only() {
        let (a, b) = (key(), key());
        // Right code: both end with the other's key and the same secret.
        let a2 = a.clone();
        let h = std::thread::spawn(move || host("12345678", &a2, "desktop PC", &|| false));
        std::thread::sleep(Duration::from_millis(300));
        let got_b = join(local(), "12345678", &b, "laptop").unwrap();
        let got_a = h.join().unwrap().unwrap();
        assert_eq!(got_b.key, store::public_key(&a));
        assert_eq!(got_a.key, store::public_key(&b));
        assert_eq!(got_a.secret, got_b.secret);
        assert_eq!((got_a.name.as_str(), got_b.name.as_str()), ("laptop", "desktop PC"));
        // Wrong code: both fail, and the host's code is used up.
        let a2 = a.clone();
        let h = std::thread::spawn(move || host("12345678", &a2, "desktop PC", &|| false));
        std::thread::sleep(Duration::from_millis(300));
        assert!(join(local(), "87654321", &b, "laptop").is_err());
        assert!(h.join().unwrap().is_err());
    }
}
