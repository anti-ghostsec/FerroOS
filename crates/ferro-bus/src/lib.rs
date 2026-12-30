//! The session bus (D-Bus) as far as FerroOS's own programs need it: saying
//! who we are, and messages in and out. No library, so they stay static.

use std::io::{Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;

/// Longer than any message that makes sense here.
const LONGEST: usize = 4 << 20;
/// The longest the bus itself lets by.
const BUS_LONGEST: usize = 128 << 20;

/// `%20` and the like as the bytes they stand for.
pub fn unescaped(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: Option<&u8>| c.and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// The session bus, not logged in to yet.
pub fn connect() -> std::io::Result<UnixStream> {
    let missing = || std::io::Error::new(std::io::ErrorKind::NotFound, "no session bus");
    let addresses = match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        Ok(a) => a,
        // Where it is when nothing says otherwise.
        Err(_) => format!("unix:path={}/bus", std::env::var("XDG_RUNTIME_DIR").map_err(|_| missing())?),
    };
    for address in addresses.split(';') {
        let Some(keys) = address.strip_prefix("unix:") else { continue };
        for (key, value) in keys.split(',').filter_map(|k| k.split_once('=')) {
            let value = unescaped(value);
            let stream = match key {
                "path" => UnixStream::connect(std::ffi::OsString::from_vec(value)),
                "abstract" => abstract_stream(&value),
                _ => continue,
            };
            if stream.is_ok() {
                return stream;
            }
        }
    }
    Err(missing())
}

#[cfg(target_os = "linux")]
fn abstract_stream(name: &[u8]) -> std::io::Result<UnixStream> {
    use std::os::linux::net::SocketAddrExt;
    UnixStream::connect_addr(&std::os::unix::net::SocketAddr::from_abstract_name(name)?)
}

#[cfg(not(target_os = "linux"))]
fn abstract_stream(_name: &[u8]) -> std::io::Result<UnixStream> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Says who we are: the kernel tells the bus the same.
pub fn login(bus: &mut UnixStream) -> std::io::Result<()> {
    // SAFETY: geteuid only reads this process's user.
    let uid = unsafe { libc::geteuid() }.to_string();
    let hex: String = uid.bytes().map(|b| format!("{b:02x}")).collect();
    bus.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
    let mut line = Vec::new();
    let mut byte = [0u8];
    while !line.ends_with(b"\r\n") && line.len() < 512 {
        bus.read_exact(&mut byte)?;
        line.push(byte[0]);
    }
    if !line.starts_with(b"OK ") {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "the session bus refused"));
    }
    bus.write_all(b"BEGIN\r\n")
}

/// One message on the bus (1 a call, 2 its answer, 3 an error, 4 a signal).
#[derive(Default, Debug, PartialEq)]
pub struct Message {
    pub kind: u8,
    pub flags: u8,
    pub serial: u32,
    pub big_endian: bool,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub error: Option<String>,
    pub reply_to: Option<u32>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    pub signature: &'static str,
    pub body: Vec<u8>,
}

/// Zeros until `out` lines up.
pub fn pad(out: &mut Vec<u8>, to: usize) {
    out.resize(out.len().next_multiple_of(to), 0);
}

/// `s` as the bus writes text.
pub fn put_text(out: &mut Vec<u8>, s: &str) {
    pad(out, 4);
    out.extend((s.len() as u32).to_le_bytes());
    out.extend(s.as_bytes());
    out.push(0);
}

/// A call of the bus's own (`Hello`, and asking for a name).
pub fn call_daemon(interface: &str, member: &str, signature: &'static str, body: Vec<u8>) -> Message {
    Message {
        kind: 1,
        path: Some("/org/freedesktop/DBus".into()),
        interface: Some(interface.into()),
        member: Some(member.into()),
        destination: Some("org.freedesktop.DBus".into()),
        signature,
        body,
        ..Message::default()
    }
}

impl Message {
    pub fn bytes(&self, serial: u32) -> Vec<u8> {
        // From the header's start, so what's padded lines up as it must.
        let mut out = vec![b'l', self.kind, self.flags, 1];
        out.extend((self.body.len() as u32).to_le_bytes());
        out.extend(serial.to_le_bytes());
        out.extend([0; 4]);
        let texts = [(1, "o", &self.path), (2, "s", &self.interface), (3, "s", &self.member), (4, "s", &self.error), (6, "s", &self.destination)];
        for (code, signature, value) in texts {
            if let Some(v) = value {
                pad(&mut out, 8);
                out.extend([code, 1, signature.as_bytes()[0], 0]);
                put_text(&mut out, v);
            }
        }
        if let Some(n) = self.reply_to {
            pad(&mut out, 8);
            out.extend([5, 1, b'u', 0]);
            out.extend(n.to_le_bytes());
        }
        if !self.signature.is_empty() {
            pad(&mut out, 8);
            out.extend([8, 1, b'g', 0, self.signature.len() as u8]);
            out.extend(self.signature.as_bytes());
            out.push(0);
        }
        let fields = (out.len() - 16) as u32;
        out[12..16].copy_from_slice(&fields.to_le_bytes());
        pad(&mut out, 8);
        out.extend(&self.body);
        out
    }
}

/// The number at `at`.
pub fn number(b: &[u8], at: usize, big: bool) -> Option<u32> {
    let b: [u8; 4] = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
}

/// The text at `at` (lined up first), and where it ends.
pub fn text(b: &[u8], at: usize, big: bool) -> Option<(String, usize)> {
    let at = at.next_multiple_of(4);
    let len = number(b, at, big)? as usize;
    let end = (at + 4).checked_add(len)?;
    Some((String::from_utf8(b.get(at + 4..end)?.to_vec()).ok()?, end + 1))
}

/// The list of texts a body starts with.
pub fn text_list(body: &[u8], big: bool) -> Option<Vec<String>> {
    let end = 4usize.checked_add(number(body, 0, big)? as usize)?;
    let list = body.get(..end)?;
    let (mut at, mut out) = (4, Vec::new());
    while at < end {
        let (s, next) = text(list, at, big)?;
        out.push(s);
        at = next;
    }
    Some(out)
}

/// The next message, refused if it's longer than makes sense.
pub fn read_message(from: &mut impl Read) -> std::io::Result<Message> {
    read(from, LONGEST, LONGEST)
}

/// The next message, with only the first `keep` bytes of what it says.
pub fn read_start(from: &mut impl Read, keep: usize) -> std::io::Result<Message> {
    read(from, BUS_LONGEST, keep)
}

fn read(from: &mut impl Read, longest: usize, keep: usize) -> std::io::Result<Message> {
    let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not a bus message");
    let mut head = [0u8; 16];
    from.read_exact(&mut head)?;
    let big = match head[0] {
        b'l' => false,
        b'B' => true,
        _ => return Err(bad()),
    };
    let size = |at| number(&head, at, big).map(|n| n as usize).filter(|n| *n <= longest).ok_or_else(bad);
    let (body, fields) = (size(4)?, size(12)?);
    let kept = body.min(keep);
    let mut rest = vec![0u8; fields.next_multiple_of(8) + kept];
    from.read_exact(&mut rest)?;
    let over = (body - kept) as u64;
    if std::io::copy(&mut from.take(over), &mut std::io::sink())? != over {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    let mut m = Message { kind: head[1], flags: head[2], serial: number(&head, 8, big).ok_or_else(bad)?, big_endian: big, ..Message::default() };
    m.body = rest.split_off(fields.next_multiple_of(8));
    let mut at = 0;
    // The header is 16 long, so its fields line up the same counted from here.
    while at < fields {
        let field = (|| {
            let code = *rest.get(at)?;
            let kind = *rest.get(at + 2).filter(|_| rest.get(at + 1) == Some(&1))?;
            Some(match kind {
                b's' | b'o' => {
                    let (s, end) = text(&rest, at + 4, big)?;
                    match code {
                        1 => m.path = Some(s),
                        2 => m.interface = Some(s),
                        3 => m.member = Some(s),
                        4 => m.error = Some(s),
                        6 => m.destination = Some(s),
                        7 => m.sender = Some(s),
                        _ => {}
                    }
                    end
                }
                b'u' => {
                    let n = number(&rest, at + 4, big)?;
                    if code == 5 {
                        m.reply_to = Some(n);
                    }
                    at + 8
                }
                b'g' => at + 4 + *rest.get(at + 4)? as usize + 2,
                _ => return None,
            })
        })();
        at = field.ok_or_else(bad)?.next_multiple_of(8);
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_back_as_sent() {
        let mut body = Vec::new();
        put_text(&mut body, "file:///a b");
        put_text(&mut body, "file:///c");
        let mut list = (body.len() as u32).to_le_bytes().to_vec();
        list.extend(&body);
        let m = Message {
            kind: 1,
            path: Some("/org/freedesktop/FileManager1".into()),
            interface: Some("org.freedesktop.FileManager1".into()),
            member: Some("ShowItems".into()),
            destination: Some("org.freedesktop.FileManager1".into()),
            reply_to: Some(7),
            signature: "as",
            body: list,
            ..Message::default()
        };
        let bytes = m.bytes(9);
        let back = read_message(&mut bytes.as_slice()).unwrap();
        assert_eq!(text_list(&back.body, false).unwrap(), ["file:///a b", "file:///c"]);
        assert_eq!(back, Message { serial: 9, signature: "", ..m });
        // Only its start, and then the next one whole.
        let two = [bytes.clone(), bytes.clone()].concat();
        let mut from = two.as_slice();
        assert_eq!(read_start(&mut from, 6).unwrap().body, back.body[..6]);
        assert_eq!(read_message(&mut from).unwrap(), back);
        assert!(read_start(&mut &bytes[..bytes.len() - 1], 6).is_err());
        // Cut short or spoiled anywhere, it's refused, never a crash.
        for n in 0..bytes.len() {
            assert!(read_message(&mut &bytes[..n]).is_err());
            let mut spoiled = bytes.clone();
            spoiled[n] = 0xff;
            if let Ok(m) = read_message(&mut spoiled.as_slice()) {
                let _ = text_list(&m.body, m.big_endian);
            }
        }
    }
}
