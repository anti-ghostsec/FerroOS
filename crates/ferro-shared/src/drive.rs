//! The Shared Drive itself: a FUSE file system holding every shared folder
//! of every paired PC that's there, this PC's own among them, side by side
//! under their own names. Where one really is (which PC, which folder
//! there) is in its `user.ferro.location` attribute, which Properties
//! shows. Two folders of the same name both show: the second gets its PC's
//! name added.
//!
//! Requests are answered on a few threads of their own, so a slow PC or a
//! big read doesn't hold up the rest. What's read from other PCs is read
//! ahead a megabyte at a time and kept a moment, in memory only.

use crate::local::Shares;
use crate::remote::Remote;
use crate::wire::{self, Attr, Kind, Request, Response};
use fuser::{
    FileAttr, FileType, Filesystem, KernelConfig, ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyStatfs,
    ReplyWrite, ReplyXattr, Request as FuseRequest, TimeOrNow,
};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const LOCATION_XATTR: &str = "user.ferro.location";
const TTL: Duration = Duration::from_secs(1);
const ROOT: u64 = 1;
/// How much is read from another PC at once.
const CHUNK: u64 = 1024 * 1024;
/// Chunks kept in memory, for all files together.
const CHUNKS_KEPT: usize = 16;
/// How long a chunk read is trusted.
const CHUNK_LIFE: Duration = Duration::from_secs(5);
const THREADS: usize = 8;

#[derive(Clone)]
pub enum Backend {
    /// This PC's own folders.
    Local(Arc<Mutex<Shares>>),
    Remote(Arc<Remote>),
}

impl Backend {
    fn call(&self, req: &Request) -> Response {
        match self {
            Backend::Local(s) => s.lock().unwrap().handle(req.clone()),
            Backend::Remote(r) => r.call(req),
        }
    }
    fn is_remote(&self) -> bool {
        matches!(self, Backend::Remote(_))
    }
}

/// A shared folder in the drive.
#[derive(Clone)]
pub struct Source {
    /// Which PC and folder: stays the same while the drive runs.
    pub id: String,
    /// The name it's shown by.
    pub shown: String,
    pub share: String,
    pub pc: String,
    pub path_there: String,
    pub writable: bool,
    pub backend: Backend,
}

/// The names shown at the top: each folder's own, and where two are the
/// same, the PC's name added to the second (and a number, should that
/// clash too).
pub fn shown_names(list: &[(String, String)]) -> Vec<String> {
    // A name more than one PC shares gets the PC's name on each of them,
    // so "Music (laptop)" is the same folder on every PC's drive.
    let twice = |name: &str| list.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).count() > 1;
    let mut used: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (name, pc) in list {
        let first = if twice(name) { format!("{name} ({pc})") } else { name.clone() };
        let mut n = first.clone();
        let mut i = 2;
        while used.iter().any(|u| u.eq_ignore_ascii_case(&n)) {
            n = if twice(name) { format!("{name} ({pc} {i})") } else { format!("{name} ({pc})") };
            i += 1;
        }
        used.push(n.clone());
        out.push(n);
    }
    out
}

#[derive(Default)]
struct Inodes {
    by_ino: HashMap<u64, (String, String)>,
    by_key: HashMap<(String, String), u64>,
    next: u64,
}

impl Inodes {
    fn get(&mut self, src: &str, path: &str) -> u64 {
        let key = (src.to_owned(), path.to_owned());
        if let Some(&i) = self.by_key.get(&key) {
            return i;
        }
        self.next = self.next.max(ROOT) + 1;
        let i = self.next;
        self.by_key.insert(key.clone(), i);
        self.by_ino.insert(i, key);
        i
    }
}

struct Chunk {
    ino: u64,
    start: u64,
    data: std::sync::Arc<Vec<u8>>,
    at: Instant,
}

struct Inner {
    sources: RwLock<Vec<Source>>,
    inodes: Mutex<Inodes>,
    chunks: Mutex<Vec<Chunk>>,
    uid: u32,
    gid: u32,
}

/// The drive. Its sources are changed while it runs ([`Drive::handle`]).
pub struct Drive {
    inner: Arc<Inner>,
    jobs: mpsc::Sender<Box<dyn FnOnce() + Send>>,
}

#[derive(Clone)]
pub struct Handle(Arc<Inner>);

impl Handle {
    pub fn set_sources(&self, list: Vec<Source>) {
        *self.0.sources.write().unwrap() = list;
        self.0.chunks.lock().unwrap().clear();
    }
}

fn time(secs: i64, ns: u32) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::new(secs as u64, ns.min(999_999_999))
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
    }
}

impl Inner {
    fn attr(&self, ino: u64, a: &Attr, writable: bool) -> FileAttr {
        let t = time(a.mtime, a.mtime_ns);
        let (kind, nlink) = match a.kind {
            Kind::File => (FileType::RegularFile, 1),
            Kind::Dir => (FileType::Directory, 2),
        };
        let mut perm = a.perm & 0o777;
        if !writable {
            perm &= 0o555;
        }
        FileAttr {
            ino,
            size: a.size,
            blocks: a.size.div_ceil(512),
            atime: t,
            mtime: t,
            ctime: t,
            crtime: t,
            kind,
            perm,
            nlink,
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: 128 * 1024,
            flags: 0,
        }
    }

    fn root_attr(&self) -> FileAttr {
        let a = Attr { kind: Kind::Dir, size: 0, mtime: 0, mtime_ns: 0, perm: 0o555 };
        self.attr(ROOT, &a, false)
    }

    fn source(&self, id: &str) -> Option<Source> {
        self.sources.read().unwrap().iter().find(|s| s.id == id).cloned()
    }

    /// The folder and path behind an inode, if its folder is still there.
    fn node(&self, ino: u64) -> Result<(Source, String), i32> {
        let (src, path) = self.inodes.lock().unwrap().by_ino.get(&ino).cloned().ok_or(libc::ENOENT)?;
        let s = self.source(&src).ok_or(libc::ENOENT)?;
        Ok((s, path))
    }

    /// Where a name in a folder of the drive leads.
    fn child(&self, parent: u64, name: &OsStr) -> Result<(Source, String), i32> {
        let name = name.to_str().ok_or(libc::ENOENT)?;
        if parent == ROOT {
            let s = self.sources.read().unwrap().iter().find(|s| s.shown == name).cloned().ok_or(libc::ENOENT)?;
            return Ok((s, String::new()));
        }
        if !wire::check_name(name) {
            return Err(libc::EINVAL);
        }
        let (s, dir) = self.node(parent)?;
        Ok((s, wire::join(&dir, name)))
    }

    fn stat(&self, s: &Source, path: &str) -> Result<FileAttr, i32> {
        let ino = self.inodes.lock().unwrap().get(&s.id, path);
        // A shared folder itself is a folder, whatever the other PC says
        // or doesn't just now (slow to answer, or reconnecting): asked
        // only for its time, and shown as a folder either way.
        let top = |mtime: i64, mtime_ns: u32| Attr { kind: Kind::Dir, size: 0, mtime, mtime_ns, perm: if s.writable { 0o755 } else { 0o555 } };
        match s.backend.call(&Request::Stat { share: s.share.clone(), path: path.to_owned() }) {
            Response::Attr(a) if path.is_empty() => Ok(self.attr(ino, &top(a.mtime, a.mtime_ns), s.writable)),
            Response::Attr(a) => Ok(self.attr(ino, &a, s.writable)),
            _ if path.is_empty() => Ok(self.attr(ino, &top(0, 0), s.writable)),
            Response::Err(e) => Err(e),
            _ => Err(libc::EIO),
        }
    }

    fn forget_chunks(&self, ino: u64) {
        self.chunks.lock().unwrap().retain(|c| c.ino != ino);
    }

    fn read(&self, ino: u64, offset: u64, size: u32) -> Result<Vec<u8>, i32> {
        let (s, path) = self.node(ino)?;
        let want = offset..offset + size as u64;
        if s.backend.is_remote() {
            // From whole chunks (kept a moment, or asked for): a read may
            // run over from one chunk into the next.
            let mut out = Vec::with_capacity(size as usize);
            let mut pos = want.start;
            while pos < want.end {
                let start = pos - pos % CHUNK;
                let data = match self.chunk(&s, &path, ino, start) {
                    Ok(d) => d,
                    Err(e) if out.is_empty() => return Err(e),
                    Err(_) => break,
                };
                let from = ((pos - start) as usize).min(data.len());
                let to = ((want.end - start) as usize).min(data.len());
                out.extend_from_slice(&data[from..to]);
                // The file ends in this chunk.
                if (data.len() as u64) < CHUNK {
                    break;
                }
                pos = start + CHUNK;
            }
            return Ok(out);
        }
        match s.backend.call(&Request::Read { share: s.share.clone(), path, offset, len: size }) {
            Response::Data(d) => Ok(d),
            Response::Err(e) => Err(e),
            _ => Err(libc::EIO),
        }
    }

    /// The chunk of a remote file starting at `start` (a multiple of CHUNK):
    /// kept from a moment ago, or asked for.
    fn chunk(&self, s: &Source, path: &str, ino: u64, start: u64) -> Result<std::sync::Arc<Vec<u8>>, i32> {
        {
            let mut chunks = self.chunks.lock().unwrap();
            chunks.retain(|c| c.at.elapsed() < CHUNK_LIFE);
            if let Some(c) = chunks.iter().find(|c| c.ino == ino && c.start == start) {
                return Ok(c.data.clone());
            }
        }
        let data = match s.backend.call(&Request::Read { share: s.share.clone(), path: path.to_owned(), offset: start, len: CHUNK as u32 }) {
            Response::Data(d) => std::sync::Arc::new(d),
            Response::Err(e) => return Err(e),
            _ => return Err(libc::EIO),
        };
        let mut chunks = self.chunks.lock().unwrap();
        if chunks.len() >= CHUNKS_KEPT {
            chunks.remove(0);
        }
        chunks.push(Chunk { ino, start, data: data.clone(), at: Instant::now() });
        Ok(data)
    }

    fn location(&self, ino: u64) -> Result<String, i32> {
        if ino == ROOT {
            return Err(libc::ENODATA);
        }
        let (s, path) = self.node(ino)?;
        let there = if path.is_empty() { s.path_there.clone() } else { format!("{}/{}", s.path_there.trim_end_matches('/'), path) };
        Ok(format!("{}\n{}", s.pc, there))
    }
}

impl Drive {
    pub fn new() -> Drive {
        // SAFETY: plain getters.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let inner =
            Arc::new(Inner { sources: RwLock::new(Vec::new()), inodes: Mutex::new(Inodes::default()), chunks: Mutex::new(Vec::new()), uid, gid });
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..THREADS {
            let rx = rx.clone();
            std::thread::spawn(move || loop {
                let job = rx.lock().unwrap().recv();
                match job {
                    Ok(j) => j(),
                    Err(_) => return,
                }
            });
        }
        Drive { inner, jobs: tx }
    }

    pub fn handle(&self) -> Handle {
        Handle(self.inner.clone())
    }

    fn run(&self, f: impl FnOnce(&Inner) + Send + 'static) {
        let inner = self.inner.clone();
        let _ = self.jobs.send(Box::new(move || f(&inner)));
    }
}

impl Default for Drive {
    fn default() -> Self {
        Drive::new()
    }
}

fn entry(reply: ReplyEntry, r: Result<FileAttr, i32>) {
    match r {
        Ok(a) => reply.entry(&TTL, &a, 0),
        Err(e) => reply.error(e),
    }
}

fn done(reply: ReplyEmpty, r: Response) {
    match r {
        Response::Done => reply.ok(),
        Response::Err(e) => reply.error(e),
        _ => reply.error(libc::EIO),
    }
}

impl Filesystem for Drive {
    fn init(&mut self, _req: &FuseRequest<'_>, config: &mut KernelConfig) -> Result<(), libc::c_int> {
        let _ = config.set_max_readahead(CHUNK as u32);
        Ok(())
    }

    fn lookup(&mut self, _req: &FuseRequest<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let name = name.to_owned();
        self.run(move |d| {
            let r = d.child(parent, &name).and_then(|(s, path)| d.stat(&s, &path));
            entry(reply, r);
        });
    }

    fn getattr(&mut self, _req: &FuseRequest<'_>, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        if ino == ROOT {
            return reply.attr(&TTL, &self.inner.root_attr());
        }
        self.run(move |d| match d.node(ino).and_then(|(s, p)| d.stat(&s, &p)) {
            Ok(a) => reply.attr(&TTL, &a),
            Err(e) => reply.error(e),
        });
    }

    fn setattr(
        &mut self,
        _req: &FuseRequest<'_>,
        ino: u64,
        _mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        _fh: Option<u64>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<u32>,
        reply: ReplyAttr,
    ) {
        if ino == ROOT {
            return reply.error(libc::EPERM);
        }
        self.run(move |d| {
            let r = (|| {
                let (s, path) = d.node(ino)?;
                if (size.is_some() || mtime.is_some()) && !s.writable {
                    return Err(libc::EROFS);
                }
                if let Some(len) = size {
                    d.forget_chunks(ino);
                    if let Response::Err(e) = s.backend.call(&Request::Truncate { share: s.share.clone(), path: path.clone(), len }) {
                        return Err(e);
                    }
                }
                if let Some(t) = mtime {
                    let t = match t {
                        TimeOrNow::SpecificTime(t) => t,
                        TimeOrNow::Now => SystemTime::now(),
                    };
                    let (secs, nsecs) = match t.duration_since(UNIX_EPOCH) {
                        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
                        Err(e) => (-(e.duration().as_secs() as i64), 0),
                    };
                    if !path.is_empty() {
                        if let Response::Err(e) = s.backend.call(&Request::SetMtime { share: s.share.clone(), path: path.clone(), secs, nsecs }) {
                            return Err(e);
                        }
                    }
                }
                d.stat(&s, &path)
            })();
            match r {
                Ok(a) => reply.attr(&TTL, &a),
                Err(e) => reply.error(e),
            }
        });
    }

    fn mkdir(&mut self, _req: &FuseRequest<'_>, parent: u64, name: &OsStr, _mode: u32, _umask: u32, reply: ReplyEntry) {
        if parent == ROOT {
            return reply.error(libc::EPERM);
        }
        let name = name.to_owned();
        self.run(move |d| {
            let r = d.child(parent, &name).and_then(|(s, path)| {
                if !s.writable {
                    return Err(libc::EROFS);
                }
                match s.backend.call(&Request::Mkdir { share: s.share.clone(), path: path.clone() }) {
                    Response::Attr(_) => d.stat(&s, &path),
                    Response::Err(e) => Err(e),
                    _ => Err(libc::EIO),
                }
            });
            entry(reply, r);
        });
    }

    fn unlink(&mut self, _req: &FuseRequest<'_>, parent: u64, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent, name, false, reply);
    }

    fn rmdir(&mut self, _req: &FuseRequest<'_>, parent: u64, name: &OsStr, reply: ReplyEmpty) {
        self.remove(parent, name, true, reply);
    }

    fn rename(&mut self, _req: &FuseRequest<'_>, parent: u64, name: &OsStr, newparent: u64, newname: &OsStr, flags: u32, reply: ReplyEmpty) {
        if parent == ROOT || newparent == ROOT {
            return reply.error(libc::EPERM);
        }
        // RENAME_EXCHANGE and RENAME_NOREPLACE aren't offered.
        if flags != 0 {
            return reply.error(libc::EINVAL);
        }
        let (name, newname) = (name.to_owned(), newname.to_owned());
        self.run(move |d| {
            let r = (|| {
                let (s, from) = d.child(parent, &name)?;
                let (s2, to) = d.child(newparent, &newname)?;
                if s.id != s2.id {
                    return Err(libc::EXDEV);
                }
                if !s.writable {
                    return Err(libc::EROFS);
                }
                d.chunks.lock().unwrap().clear();
                Ok(s.backend.call(&Request::Rename { share: s.share.clone(), from, to }))
            })();
            match r {
                Ok(resp) => done(reply, resp),
                Err(e) => reply.error(e),
            }
        });
    }

    fn open(&mut self, _req: &FuseRequest<'_>, ino: u64, flags: i32, reply: ReplyOpen) {
        if ino == ROOT {
            return reply.opened(0, 0);
        }
        self.run(move |d| match d.node(ino) {
            Ok((s, _)) => {
                if flags & libc::O_ACCMODE != libc::O_RDONLY && !s.writable {
                    reply.error(libc::EROFS)
                } else {
                    if flags & libc::O_TRUNC != 0 {
                        d.forget_chunks(ino);
                    }
                    reply.opened(0, 0)
                }
            }
            Err(e) => reply.error(e),
        });
    }

    fn read(&mut self, _req: &FuseRequest<'_>, ino: u64, _fh: u64, offset: i64, size: u32, _flags: i32, _lock: Option<u64>, reply: ReplyData) {
        if offset < 0 {
            return reply.error(libc::EINVAL);
        }
        self.run(move |d| match d.read(ino, offset as u64, size) {
            Ok(data) => reply.data(&data),
            Err(e) => reply.error(e),
        });
    }

    fn write(
        &mut self,
        _req: &FuseRequest<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        data: &[u8],
        _wf: u32,
        _flags: i32,
        _lock: Option<u64>,
        reply: ReplyWrite,
    ) {
        if offset < 0 {
            return reply.error(libc::EINVAL);
        }
        let data = data.to_vec();
        self.run(move |d| {
            let r = d.node(ino).and_then(|(s, path)| {
                if !s.writable {
                    return Err(libc::EROFS);
                }
                d.forget_chunks(ino);
                match s.backend.call(&Request::Write { share: s.share.clone(), path, offset: offset as u64, data }) {
                    Response::Written(n) => Ok(n),
                    Response::Err(e) => Err(e),
                    _ => Err(libc::EIO),
                }
            });
            match r {
                Ok(n) => reply.written(n),
                Err(e) => reply.error(e),
            }
        });
    }

    fn opendir(&mut self, _req: &FuseRequest<'_>, _ino: u64, _flags: i32, reply: ReplyOpen) {
        reply.opened(0, 0);
    }

    fn readdir(&mut self, _req: &FuseRequest<'_>, ino: u64, _fh: u64, offset: i64, reply: ReplyDirectory) {
        self.run(move |d| {
            let mut list: Vec<(u64, FileType, String)> = vec![(ino, FileType::Directory, ".".into()), (ROOT, FileType::Directory, "..".into())];
            if ino == ROOT {
                let sources = d.sources.read().unwrap().clone();
                let mut inodes = d.inodes.lock().unwrap();
                for s in sources {
                    list.push((inodes.get(&s.id, ""), FileType::Directory, s.shown.clone()));
                }
            } else {
                let (s, path) = match d.node(ino) {
                    Ok(n) => n,
                    Err(e) => return reply.error(e),
                };
                match s.backend.call(&Request::List { share: s.share.clone(), path: path.clone() }) {
                    Response::List(entries) => {
                        let mut inodes = d.inodes.lock().unwrap();
                        for (name, a) in entries {
                            let kind = if a.kind == Kind::Dir { FileType::Directory } else { FileType::RegularFile };
                            list.push((inodes.get(&s.id, &wire::join(&path, &name)), kind, name));
                        }
                    }
                    Response::Err(e) => return reply.error(e),
                    _ => return reply.error(libc::EIO),
                }
            }
            let mut reply = reply;
            for (i, (ino, kind, name)) in list.into_iter().enumerate().skip(offset.max(0) as usize) {
                if reply.add(ino, (i + 1) as i64, kind, &name) {
                    break;
                }
            }
            reply.ok();
        });
    }

    fn statfs(&mut self, _req: &FuseRequest<'_>, ino: u64, reply: ReplyStatfs) {
        self.run(move |d| {
            let r = d.node(ino).map(|(s, _)| s.backend.call(&Request::Statfs { share: s.share.clone() }));
            match r {
                Ok(Response::Statfs { blocks, bfree, bavail, bsize }) => reply.statfs(blocks, bfree, bavail, 0, 0, bsize, 255, bsize),
                _ => reply.statfs(0, 0, 0, 0, 0, 4096, 255, 4096),
            }
        });
    }

    fn getxattr(&mut self, _req: &FuseRequest<'_>, ino: u64, name: &OsStr, size: u32, reply: ReplyXattr) {
        if name != LOCATION_XATTR {
            return reply.error(libc::ENODATA);
        }
        match self.inner.location(ino) {
            Ok(v) => {
                if size == 0 {
                    reply.size(v.len() as u32)
                } else if (size as usize) < v.len() {
                    reply.error(libc::ERANGE)
                } else {
                    reply.data(v.as_bytes())
                }
            }
            Err(e) => reply.error(e),
        }
    }

    fn listxattr(&mut self, _req: &FuseRequest<'_>, ino: u64, size: u32, reply: ReplyXattr) {
        let names = if ino == ROOT { Vec::new() } else { format!("{LOCATION_XATTR}\0").into_bytes() };
        if size == 0 {
            reply.size(names.len() as u32)
        } else if (size as usize) < names.len() {
            reply.error(libc::ERANGE)
        } else {
            reply.data(&names)
        }
    }

    fn access(&mut self, _req: &FuseRequest<'_>, _ino: u64, _mask: i32, reply: ReplyEmpty) {
        reply.ok();
    }

    fn create(&mut self, _req: &FuseRequest<'_>, parent: u64, name: &OsStr, _mode: u32, _umask: u32, _flags: i32, reply: ReplyCreate) {
        if parent == ROOT {
            return reply.error(libc::EPERM);
        }
        let name = name.to_owned();
        self.run(move |d| {
            let r = d.child(parent, &name).and_then(|(s, path)| {
                if !s.writable {
                    return Err(libc::EROFS);
                }
                match s.backend.call(&Request::Create { share: s.share.clone(), path: path.clone() }) {
                    Response::Attr(_) => d.stat(&s, &path),
                    Response::Err(e) => Err(e),
                    _ => Err(libc::EIO),
                }
            });
            match r {
                Ok(a) => reply.created(&TTL, &a, 0, 0, 0),
                Err(e) => reply.error(e),
            }
        });
    }
}

impl Drive {
    fn remove(&mut self, parent: u64, name: &OsStr, dir: bool, reply: ReplyEmpty) {
        if parent == ROOT {
            return reply.error(libc::EPERM);
        }
        let name = name.to_owned();
        self.run(move |d| {
            let r = d.child(parent, &name).and_then(|(s, path)| {
                if !s.writable {
                    return Err(libc::EROFS);
                }
                d.chunks.lock().unwrap().clear();
                let req = if dir { Request::Rmdir { share: s.share.clone(), path } } else { Request::Unlink { share: s.share.clone(), path } };
                Ok(s.backend.call(&req))
            });
            match r {
                Ok(resp) => done(reply, resp),
                Err(e) => reply.error(e),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_names_both_show() {
        let l = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(shown_names(&l(&[("Movies", "desktop PC"), ("Pictures", "laptop")])), ["Movies", "Pictures"]);
        assert_eq!(
            shown_names(&l(&[("Music", "desktop PC"), ("Music", "laptop"), ("music", "laptop")])),
            ["Music (desktop PC)", "Music (laptop)", "music (laptop 2)"]
        );
    }
}
