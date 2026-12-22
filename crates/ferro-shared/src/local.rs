//! The folders this PC shares, answering requests (from paired PCs through
//! the server, and from this PC's own drive).
//!
//! Every path is opened from the shared folder with `openat2` and
//! `RESOLVE_BENEATH`: the kernel refuses anything whose way there leaves
//! the folder, `..` or a link pointing out alike, at the moment it's
//! opened (no gap between checking and opening). Links that stay inside
//! work. Links leading out, and sockets, devices and pipes, aren't listed.

use crate::wire::{self, Attr, Kind, Request, Response, ShareInfo};
use std::collections::HashMap;
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
const RESOLVE_BENEATH: u64 = 0x08;

#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}

/// One shared folder, open.
pub struct Share {
    pub name: String,
    pub writable: bool,
    pub path: PathBuf,
    root: OwnedFd,
}

impl Share {
    pub fn open(name: &str, path: &std::path::Path, writable: bool) -> io::Result<Share> {
        let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
        // SAFETY: a valid C string; the fd returned is ours.
        let fd = unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fd was just opened and is owned by nobody else.
        Ok(Share { name: name.to_owned(), writable, path: path.to_owned(), root: unsafe { OwnedFd::from_raw_fd(fd) } })
    }

    /// Opens `path` inside the folder (`""` is the folder itself).
    fn open_at(&self, path: &str, flags: i32) -> io::Result<OwnedFd> {
        open_beneath(self.root.as_raw_fd(), if path.is_empty() { "." } else { path }, flags)
    }

    /// The folder `path` is in, open, and its last name.
    fn parent(&self, path: &str) -> io::Result<(OwnedFd, CString)> {
        let (dir, name) = wire::split(path);
        if !wire::check_name(name) {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        let fd = self.open_at(dir, libc::O_PATH | libc::O_DIRECTORY)?;
        Ok((fd, CString::new(name).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?))
    }

    pub fn stat(&self, path: &str) -> io::Result<Attr> {
        let fd = self.open_at(path, libc::O_PATH)?;
        fstat_attr(fd.as_raw_fd())?.ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))
    }

    pub fn list(&self, path: &str) -> io::Result<Vec<(String, Attr)>> {
        let fd = self.open_at(path, libc::O_RDONLY | libc::O_DIRECTORY)?;
        let mut out = Vec::new();
        for name in read_dir_names(fd)? {
            let Ok(name) = String::from_utf8(name) else { continue };
            if !wire::check_name(&name) {
                continue;
            }
            // Each one opened from the folder's top, as any request would
            // be: a link out of the folder fails here and isn't listed.
            let Ok(efd) = self.open_at(&wire::join(path, &name), libc::O_PATH) else { continue };
            if let Ok(Some(a)) = fstat_attr(efd.as_raw_fd()) {
                out.push((name, a));
            }
        }
        Ok(out)
    }

    fn statfs(&self) -> io::Result<Response> {
        // SAFETY: zeroed is a valid statvfs; the fd is ours.
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatvfs(self.root.as_raw_fd(), &mut s) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Response::Statfs { blocks: s.f_blocks, bfree: s.f_bfree, bavail: s.f_bavail, bsize: s.f_frsize as u32 })
    }
}

fn open_beneath(dirfd: RawFd, path: &str, flags: i32) -> io::Result<OwnedFd> {
    // Read without the time it was last read being changed on this PC's
    // disk: that would be a record of when another PC looked. (Only the
    // file's owner may ask that: for anything else, opened as it is. And
    // not with O_PATH, which reads nothing and takes no other flag.)
    if flags & (libc::O_WRONLY | libc::O_RDWR | libc::O_PATH) == 0 {
        match open_how(dirfd, path, flags | libc::O_NOATIME) {
            Err(e) if e.raw_os_error() == Some(libc::EPERM) => {}
            r => return r,
        }
    }
    open_how(dirfd, path, flags)
}

fn open_how(dirfd: RawFd, path: &str, flags: i32) -> io::Result<OwnedFd> {
    let c = CString::new(path).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let how = OpenHow { flags: (flags | libc::O_CLOEXEC) as u64, mode: 0, resolve: RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS };
    // SAFETY: `how` is the open_how the kernel expects, sized as passed.
    let fd = unsafe { libc::syscall(libc::SYS_openat2, dirfd, c.as_ptr(), &how as *const OpenHow, std::mem::size_of::<OpenHow>()) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the kernel just gave us this fd.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

/// What a file or folder is, or `None` for what isn't shown (sockets,
/// devices, pipes).
fn fstat_attr(fd: RawFd) -> io::Result<Option<Attr>> {
    // SAFETY: zeroed is a valid stat; the fd is open.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let kind = match st.st_mode & libc::S_IFMT {
        libc::S_IFREG => Kind::File,
        libc::S_IFDIR => Kind::Dir,
        _ => return Ok(None),
    };
    Ok(Some(Attr { kind, size: st.st_size as u64, mtime: st.st_mtime, mtime_ns: st.st_mtime_nsec as u32, perm: (st.st_mode & 0o777) as u16 }))
}

fn read_dir_names(fd: OwnedFd) -> io::Result<Vec<Vec<u8>>> {
    // SAFETY: fdopendir takes over the fd; closedir closes it.
    let dir = unsafe { libc::fdopendir(fd.as_raw_fd()) };
    if dir.is_null() {
        return Err(io::Error::last_os_error());
    }
    std::mem::forget(fd);
    let mut names = Vec::new();
    loop {
        // SAFETY: dir is open; the entry is valid until the next readdir.
        let e = unsafe { libc::readdir(dir) };
        if e.is_null() {
            break;
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*e).d_name.as_ptr()) }.to_bytes();
        if name != b"." && name != b".." {
            names.push(name.to_vec());
        }
    }
    // SAFETY: closing the stream we opened.
    unsafe { libc::closedir(dir) };
    Ok(names)
}

fn errno(e: io::Error) -> Response {
    Response::Err(e.raw_os_error().unwrap_or(libc::EIO))
}

fn check(r: libc::c_int) -> io::Result<()> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The folders shared, and files kept open between reads (a film is read
/// in many pieces).
pub struct Shares {
    shares: Vec<Share>,
    open: HashMap<(String, String, bool), File>,
}

/// Files kept open at once.
const KEEP_OPEN: usize = 16;

impl Shares {
    pub fn new(shares: Vec<Share>) -> Shares {
        Shares { shares, open: HashMap::new() }
    }

    pub fn infos(&self) -> Vec<ShareInfo> {
        self.shares.iter().map(|s| ShareInfo { name: s.name.clone(), writable: s.writable, path: s.path.to_string_lossy().into_owned() }).collect()
    }

    fn share(&self, name: &str) -> io::Result<&Share> {
        self.shares.iter().find(|s| s.name == name).ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))
    }

    fn writable(&self, name: &str) -> io::Result<&Share> {
        let s = self.share(name)?;
        if s.writable {
            Ok(s)
        } else {
            Err(io::Error::from_raw_os_error(libc::EROFS))
        }
    }

    fn file(&mut self, share: &str, path: &str, write: bool) -> io::Result<&File> {
        let key = (share.to_owned(), path.to_owned(), write);
        if !self.open.contains_key(&key) {
            let s = if write { self.writable(share)? } else { self.share(share)? };
            let fd = s.open_at(path, if write { libc::O_WRONLY } else { libc::O_RDONLY })?;
            let f = File::from(fd);
            if !f.metadata()?.is_file() {
                return Err(io::Error::from_raw_os_error(libc::EISDIR));
            }
            if self.open.len() >= KEEP_OPEN {
                self.open.clear();
            }
            self.open.insert(key.clone(), f);
        }
        Ok(&self.open[&key])
    }

    /// Forgets files kept open in `share` (after a rename or delete, so a
    /// new file of the same name isn't read through the old one).
    fn forget(&mut self, share: &str) {
        self.open.retain(|k, _| k.0 != share);
    }

    pub fn handle(&mut self, req: Request) -> Response {
        match self.try_handle(req) {
            Ok(r) => r,
            Err(e) => errno(e),
        }
    }

    fn try_handle(&mut self, req: Request) -> io::Result<Response> {
        Ok(match req {
            Request::Shares => Response::Shares(self.infos()),
            Request::Stat { share, path } => Response::Attr(self.share(&share)?.stat(&path)?),
            Request::List { share, path } => Response::List(self.share(&share)?.list(&path)?),
            Request::Read { share, path, offset, len } => {
                let f = self.file(&share, &path, false)?;
                let mut buf = vec![0u8; len.min(wire::MAX_READ) as usize];
                let mut got = 0;
                while got < buf.len() {
                    match f.read_at(&mut buf[got..], offset + got as u64) {
                        Ok(0) => break,
                        Ok(n) => got += n,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(e),
                    }
                }
                buf.truncate(got);
                Response::Data(buf)
            }
            Request::Write { share, path, offset, data } => {
                let f = self.file(&share, &path, true)?;
                f.write_all_at(&data, offset)?;
                Response::Written(data.len() as u32)
            }
            Request::Create { share, path } => {
                let s = self.writable(&share)?;
                let (dir, name) = s.parent(&path)?;
                // SAFETY: valid fd and C string; the new fd is closed at once.
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                        0o644,
                    )
                };
                check(fd)?;
                unsafe { libc::close(fd) };
                Response::Attr(s.stat(&path)?)
            }
            Request::Mkdir { share, path } => {
                let s = self.writable(&share)?;
                let (dir, name) = s.parent(&path)?;
                check(unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o755) })?;
                Response::Attr(s.stat(&path)?)
            }
            Request::Unlink { share, path } => {
                let (dir, name) = self.writable(&share)?.parent(&path)?;
                check(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })?;
                self.forget(&share);
                Response::Done
            }
            Request::Rmdir { share, path } => {
                let (dir, name) = self.writable(&share)?.parent(&path)?;
                check(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) })?;
                Response::Done
            }
            Request::Rename { share, from, to } => {
                let s = self.writable(&share)?;
                let (d1, n1) = s.parent(&from)?;
                let (d2, n2) = s.parent(&to)?;
                check(unsafe { libc::renameat(d1.as_raw_fd(), n1.as_ptr(), d2.as_raw_fd(), n2.as_ptr()) })?;
                self.forget(&share);
                Response::Done
            }
            Request::Truncate { share, path, len } => {
                let s = self.writable(&share)?;
                let f = File::from(s.open_at(&path, libc::O_WRONLY)?);
                f.set_len(len)?;
                Response::Attr(s.stat(&path)?)
            }
            Request::SetMtime { share, path, secs, nsecs } => {
                let s = self.writable(&share)?;
                if path.is_empty() {
                    return Err(io::Error::from_raw_os_error(libc::EPERM));
                }
                let (dir, name) = s.parent(&path)?;
                let times = [
                    libc::timespec { tv_sec: 0, tv_nsec: libc::UTIME_OMIT },
                    libc::timespec { tv_sec: secs as libc::time_t, tv_nsec: (nsecs as libc::c_long).min(999_999_999) },
                ];
                check(unsafe { libc::utimensat(dir.as_raw_fd(), name.as_ptr(), times.as_ptr(), libc::AT_SYMLINK_NOFOLLOW) })?;
                Response::Attr(s.stat(&path)?)
            }
            Request::Statfs { share } => self.share(&share)?.statfs()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ferro-shared-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn stays_inside() {
        let d = tmp("inside");
        let shared = d.join("Movies");
        std::fs::create_dir_all(shared.join("sub")).unwrap();
        std::fs::write(shared.join("sub/film.mkv"), b"film").unwrap();
        std::fs::write(d.join("secret"), b"secret").unwrap();
        std::os::unix::fs::symlink("../secret", shared.join("out")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", shared.join("abs")).unwrap();
        std::os::unix::fs::symlink("sub/film.mkv", shared.join("in")).unwrap();
        let mut s = Shares::new(vec![Share::open("Movies", &shared, false).unwrap()]);
        let read = |s: &mut Shares, p: &str| s.handle(Request::Read { share: "Movies".into(), path: p.into(), offset: 0, len: 100 });
        assert_eq!(read(&mut s, "sub/film.mkv"), Response::Data(b"film".to_vec()));
        assert_eq!(read(&mut s, "in"), Response::Data(b"film".to_vec()));
        assert!(matches!(read(&mut s, "out"), Response::Err(_)));
        assert!(matches!(read(&mut s, "abs"), Response::Err(_)));
        let Response::List(l) = s.handle(Request::List { share: "Movies".into(), path: "".into() }) else { panic!() };
        let mut names: Vec<_> = l.iter().map(|(n, _)| n.as_str()).collect();
        names.sort();
        assert_eq!(names, ["in", "sub"]);
        // Read-only: nothing changes.
        assert_eq!(s.handle(Request::Unlink { share: "Movies".into(), path: "sub/film.mkv".into() }), Response::Err(libc::EROFS));
        assert_eq!(s.handle(Request::Create { share: "Movies".into(), path: "new".into() }), Response::Err(libc::EROFS));
        assert!(shared.join("sub/film.mkv").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn changes_where_allowed() {
        let d = tmp("rw");
        let mut s = Shares::new(vec![Share::open("Pictures", &d, true).unwrap()]);
        let sh = || "Pictures".to_string();
        assert!(matches!(s.handle(Request::Mkdir { share: sh(), path: "a".into() }), Response::Attr(_)));
        assert!(matches!(s.handle(Request::Create { share: sh(), path: "a/x".into() }), Response::Attr(_)));
        assert_eq!(s.handle(Request::Write { share: sh(), path: "a/x".into(), offset: 0, data: b"hello".to_vec() }), Response::Written(5));
        assert_eq!(s.handle(Request::Rename { share: sh(), from: "a/x".into(), to: "y".into() }), Response::Done);
        assert_eq!(std::fs::read(d.join("y")).unwrap(), b"hello");
        assert!(matches!(s.handle(Request::Truncate { share: sh(), path: "y".into(), len: 2 }), Response::Attr(Attr { size: 2, .. })));
        assert_eq!(s.handle(Request::Unlink { share: sh(), path: "y".into() }), Response::Done);
        assert_eq!(s.handle(Request::Rmdir { share: sh(), path: "a".into() }), Response::Done);
        assert_eq!(s.handle(Request::Stat { share: "Other".into(), path: "".into() }), Response::Err(libc::ENOENT));
        let _ = std::fs::remove_dir_all(&d);
    }
}
