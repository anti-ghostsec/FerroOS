//! What paired PCs say to each other, once the link is up: a request, then
//! its answer, each a length then that many bytes.
//!
//! Paths are relative to a shared folder, `/` between names, `""` for the
//! folder itself. Whoever serves checks them again ([`check_path`]); the
//! drive only makes paths out of names the kernel gave it.

use std::io::{self, Read, Write};

/// The most one message may hold: a read's answer of [`MAX_READ`] and room.
pub const MAX_MESSAGE: usize = MAX_READ as usize + 4096;
/// The most one read or write asks for.
pub const MAX_READ: u32 = 1024 * 1024;
const MAX_PATH: usize = 4096;
const MAX_LIST: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attr {
    pub kind: Kind,
    pub size: u64,
    pub mtime: i64,
    pub mtime_ns: u32,
    /// The permission bits (`0o644`).
    pub perm: u16,
}

/// A folder a PC shares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareInfo {
    /// The name it's shown by.
    pub name: String,
    /// Whether others may change and delete what's in it.
    pub writable: bool,
    /// Where it is on that PC (for Properties).
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Shares,
    Stat { share: String, path: String },
    List { share: String, path: String },
    Read { share: String, path: String, offset: u64, len: u32 },
    Write { share: String, path: String, offset: u64, data: Vec<u8> },
    Create { share: String, path: String },
    Mkdir { share: String, path: String },
    Unlink { share: String, path: String },
    Rmdir { share: String, path: String },
    Rename { share: String, from: String, to: String },
    Truncate { share: String, path: String, len: u64 },
    SetMtime { share: String, path: String, secs: i64, nsecs: u32 },
    Statfs { share: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    /// An errno (`libc::ENOENT`...).
    Err(i32),
    Shares(Vec<ShareInfo>),
    Attr(Attr),
    List(Vec<(String, Attr)>),
    Data(Vec<u8>),
    Written(u32),
    Done,
    Statfs {
        blocks: u64,
        bfree: u64,
        bavail: u64,
        bsize: u32,
    },
}

/// Whether `path` names something inside a shared folder: relative, no
/// `.` or `..`, no empty names, no NUL. The folder itself is `""`.
pub fn check_path(path: &str) -> bool {
    path.len() <= MAX_PATH && !path.contains('\0') && (path.is_empty() || path.split('/').all(|c| !c.is_empty() && c != "." && c != ".."))
}

/// Whether `name` will do as one name in a folder.
pub fn check_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/') && !name.contains('\0') && name.len() <= 255
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// The folder a path is in, and its last name.
pub fn split(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    }
}

// ---- encoding ------------------------------------------------------------------------

#[derive(Default)]
pub struct Out(pub Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
    }
    fn str(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }
    fn attr(&mut self, a: &Attr) {
        self.u8(match a.kind {
            Kind::File => 1,
            Kind::Dir => 2,
        });
        self.u64(a.size);
        self.u64(a.mtime as u64);
        self.u32(a.mtime_ns);
        self.u16(a.perm);
    }
}

pub struct In<'a>(&'a [u8]);

fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "a message that doesn't make sense")
}

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(bad());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn str(&mut self) -> io::Result<String> {
        String::from_utf8(self.bytes()?.to_vec()).map_err(|_| bad())
    }
    fn path(&mut self) -> io::Result<String> {
        let p = self.str()?;
        if check_path(&p) {
            Ok(p)
        } else {
            Err(bad())
        }
    }
    fn attr(&mut self) -> io::Result<Attr> {
        let kind = match self.u8()? {
            1 => Kind::File,
            2 => Kind::Dir,
            _ => return Err(bad()),
        };
        Ok(Attr { kind, size: self.u64()?, mtime: self.u64()? as i64, mtime_ns: self.u32()?, perm: self.u16()? })
    }
    fn end(&self) -> io::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(bad())
        }
    }
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Out::default();
        match self {
            Request::Shares => o.u8(1),
            Request::Stat { share, path } => {
                o.u8(2);
                o.str(share);
                o.str(path);
            }
            Request::List { share, path } => {
                o.u8(3);
                o.str(share);
                o.str(path);
            }
            Request::Read { share, path, offset, len } => {
                o.u8(4);
                o.str(share);
                o.str(path);
                o.u64(*offset);
                o.u32(*len);
            }
            Request::Write { share, path, offset, data } => {
                o.u8(5);
                o.str(share);
                o.str(path);
                o.u64(*offset);
                o.bytes(data);
            }
            Request::Create { share, path } => {
                o.u8(6);
                o.str(share);
                o.str(path);
            }
            Request::Mkdir { share, path } => {
                o.u8(7);
                o.str(share);
                o.str(path);
            }
            Request::Unlink { share, path } => {
                o.u8(8);
                o.str(share);
                o.str(path);
            }
            Request::Rmdir { share, path } => {
                o.u8(9);
                o.str(share);
                o.str(path);
            }
            Request::Rename { share, from, to } => {
                o.u8(10);
                o.str(share);
                o.str(from);
                o.str(to);
            }
            Request::Truncate { share, path, len } => {
                o.u8(11);
                o.str(share);
                o.str(path);
                o.u64(*len);
            }
            Request::SetMtime { share, path, secs, nsecs } => {
                o.u8(12);
                o.str(share);
                o.str(path);
                o.u64(*secs as u64);
                o.u32(*nsecs);
            }
            Request::Statfs { share } => {
                o.u8(13);
                o.str(share);
            }
        }
        o.0
    }

    pub fn decode(b: &[u8]) -> io::Result<Request> {
        let mut i = In(b);
        let r = match i.u8()? {
            1 => Request::Shares,
            2 => Request::Stat { share: i.str()?, path: i.path()? },
            3 => Request::List { share: i.str()?, path: i.path()? },
            4 => Request::Read { share: i.str()?, path: i.path()?, offset: i.u64()?, len: i.u32()?.min(MAX_READ) },
            5 => Request::Write { share: i.str()?, path: i.path()?, offset: i.u64()?, data: i.bytes()?.to_vec() },
            6 => Request::Create { share: i.str()?, path: i.path()? },
            7 => Request::Mkdir { share: i.str()?, path: i.path()? },
            8 => Request::Unlink { share: i.str()?, path: i.path()? },
            9 => Request::Rmdir { share: i.str()?, path: i.path()? },
            10 => Request::Rename { share: i.str()?, from: i.path()?, to: i.path()? },
            11 => Request::Truncate { share: i.str()?, path: i.path()?, len: i.u64()? },
            12 => Request::SetMtime { share: i.str()?, path: i.path()?, secs: i.u64()? as i64, nsecs: i.u32()? },
            13 => Request::Statfs { share: i.str()? },
            _ => return Err(bad()),
        };
        i.end()?;
        Ok(r)
    }
}

impl Response {
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Out::default();
        match self {
            Response::Err(e) => {
                o.u8(0);
                o.u32(*e as u32);
            }
            Response::Shares(list) => {
                o.u8(1);
                o.u32(list.len() as u32);
                for s in list {
                    o.str(&s.name);
                    o.u8(s.writable as u8);
                    o.str(&s.path);
                }
            }
            Response::Attr(a) => {
                o.u8(2);
                o.attr(a);
            }
            Response::List(list) => {
                o.u8(3);
                o.u32(list.len() as u32);
                for (name, a) in list {
                    o.str(name);
                    o.attr(a);
                }
            }
            Response::Data(d) => {
                o.u8(4);
                o.bytes(d);
            }
            Response::Written(n) => {
                o.u8(5);
                o.u32(*n);
            }
            Response::Done => o.u8(6),
            Response::Statfs { blocks, bfree, bavail, bsize } => {
                o.u8(7);
                o.u64(*blocks);
                o.u64(*bfree);
                o.u64(*bavail);
                o.u32(*bsize);
            }
        }
        o.0
    }

    pub fn decode(b: &[u8]) -> io::Result<Response> {
        let mut i = In(b);
        let r = match i.u8()? {
            0 => Response::Err(i.u32()? as i32),
            1 => {
                let n = i.u32()? as usize;
                if n > 4096 {
                    return Err(bad());
                }
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push(ShareInfo { name: i.str()?, writable: i.u8()? != 0, path: i.str()? });
                }
                Response::Shares(list)
            }
            2 => Response::Attr(i.attr()?),
            3 => {
                let n = i.u32()? as usize;
                if n > MAX_LIST {
                    return Err(bad());
                }
                let mut list = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    let name = i.str()?;
                    if !check_name(&name) {
                        return Err(bad());
                    }
                    list.push((name, i.attr()?));
                }
                Response::List(list)
            }
            4 => Response::Data(i.bytes()?.to_vec()),
            5 => Response::Written(i.u32()?),
            6 => Response::Done,
            7 => Response::Statfs { blocks: i.u64()?, bfree: i.u64()?, bavail: i.u64()?, bsize: i.u32()? },
            _ => return Err(bad()),
        };
        i.end()?;
        Ok(r)
    }
}

/// Sends one message.
pub fn send<W: Write>(w: &mut W, msg: &[u8]) -> io::Result<()> {
    if msg.len() > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "message too big"));
    }
    let mut buf = Vec::with_capacity(4 + msg.len());
    buf.extend_from_slice(&(msg.len() as u32).to_le_bytes());
    buf.extend_from_slice(msg);
    w.write_all(&buf)?;
    w.flush()
}

/// Receives one message.
pub fn recv<R: Read>(r: &mut R) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(bad());
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert!(check_path(""));
        assert!(check_path("Movies/a b.mkv"));
        assert!(!check_path("/etc"));
        assert!(!check_path("a/../b"));
        assert!(!check_path(".."));
        assert!(!check_path("a//b"));
        assert!(!check_path("a/"));
        assert!(!check_path("./a"));
        assert!(!check_path("a\0b"));
        assert_eq!(split("a/b/c"), ("a/b", "c"));
        assert_eq!(split("c"), ("", "c"));
        assert_eq!(join("", "c"), "c");
    }

    #[test]
    fn round_trips() {
        let a = Attr { kind: Kind::File, size: 5, mtime: -3, mtime_ns: 7, perm: 0o644 };
        for r in [
            Request::Shares,
            Request::Read { share: "Movies".into(), path: "x/y.mkv".into(), offset: 9, len: 100 },
            Request::Write { share: "M".into(), path: "a".into(), offset: 1, data: vec![1, 2] },
            Request::Rename { share: "M".into(), from: "a".into(), to: "b/c".into() },
            Request::SetMtime { share: "M".into(), path: "a".into(), secs: -5, nsecs: 3 },
        ] {
            assert_eq!(Request::decode(&r.encode()).unwrap(), r);
        }
        for r in [
            Response::Err(libc::ENOENT),
            Response::Shares(vec![ShareInfo { name: "Movies".into(), writable: true, path: "/home/a/Movies".into() }]),
            Response::Attr(a),
            Response::List(vec![("a".into(), a)]),
            Response::Data(vec![1, 2, 3]),
            Response::Done,
        ] {
            assert_eq!(Response::decode(&r.encode()).unwrap(), r);
        }
    }

    #[test]
    fn refuses_paths_out() {
        let r = Request::Stat { share: "M".into(), path: "../etc".into() };
        assert!(Request::decode(&r.encode()).is_err());
        let r = Response::List(vec![("../x".into(), Attr { kind: Kind::File, size: 0, mtime: 0, mtime_ns: 0, perm: 0 })]);
        assert!(Response::decode(&r.encode()).is_err());
        assert!(Request::decode(&[2, 0]).is_err());
    }
}
