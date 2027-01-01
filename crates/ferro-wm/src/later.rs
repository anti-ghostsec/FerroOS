//! The window manager's own settings files, written by a thread of their own.
//!
//! When programs keep the disk busy (several compilers at once), writing even
//! a small file can take many seconds. Done where windows are moved and
//! drawn, that stopped the whole desktop after each window let go: nothing
//! could be moved or clicked until the disk was free.
//!
//! Only the newest text of each file is written, and `read` gives that text
//! while it's still waiting. With the disk full the old file stays as it is,
//! and the new text is tried again now and then.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How long until the next try when the disk is full.
const AGAIN: Duration = Duration::from_secs(30);

/// A file's new text, or `None` to remove it, and its number in the order asked.
type Wanted = (u64, Option<String>);

#[derive(Default)]
struct Queue {
    /// Each stays here until it's on the disk.
    files: BTreeMap<PathBuf, Wanted>,
    asked: u64,
    /// The disk was full: nothing is tried before this.
    again: Option<Instant>,
    /// What went wrong last, and has been said: once, not at every change.
    said: Option<io::ErrorKind>,
    /// Folders with something new in them, not yet made sure of on the disk.
    /// That's only done before ending.
    folders: BTreeSet<PathBuf>,
    ending: bool,
}

#[derive(Default)]
struct Writer {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Writer {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ask(&self, path: &Path, text: Option<String>) {
        let mut q = self.queue();
        q.asked += 1;
        let number = q.asked;
        q.files.insert(path.to_owned(), (number, text));
        self.changed.notify_all();
    }

    fn read(&self, path: &Path) -> io::Result<String> {
        if let Some((_, text)) = self.queue().files.get(path) {
            return text.clone().ok_or_else(|| io::ErrorKind::NotFound.into());
        }
        std::fs::read_to_string(path)
    }

    fn finish(&self, most: Duration) -> bool {
        let mut q = self.queue();
        // One more try now, if the disk was full.
        q.again = None;
        q.ending = true;
        self.changed.notify_all();
        let busy = |q: &mut Queue| (!q.files.is_empty() || !q.folders.is_empty()) && q.again.is_none();
        let (mut q, _) = self.changed.wait_timeout_while(q, most, busy).unwrap_or_else(PoisonError::into_inner);
        q.ending = false;
        q.files.is_empty()
    }

    /// The thread's work: the one asked for longest ago, then the next.
    fn work(&self) {
        let mut q = self.queue();
        loop {
            if let Some(wait) = q.again.map(|t| t.saturating_duration_since(Instant::now())).filter(|w| !w.is_zero()) {
                q = self.changed.wait_timeout(q, wait).unwrap_or_else(PoisonError::into_inner).0;
                continue;
            }
            q.again = None;
            let next = q.files.iter().min_by_key(|(_, w)| w.0).map(|(p, w)| (p.clone(), w.clone()));
            let Some((path, (number, text))) = next else {
                if let Some(dir) = q.folders.first().filter(|_| q.ending).cloned() {
                    drop(q);
                    let _ = std::fs::File::open(&dir).and_then(|d| d.sync_all());
                    q = self.queue();
                    q.folders.remove(&dir);
                    self.changed.notify_all();
                    continue;
                }
                q = self.changed.wait(q).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            drop(q);
            let done = put(&path, text.as_deref());
            q = self.queue();
            match done {
                Err(e) if matches!(e.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded) => {
                    if q.said != Some(e.kind()) {
                        eprintln!("ferro-wm: {}: {e}; trying again every {} seconds", path.display(), AGAIN.as_secs());
                    }
                    q.said = Some(e.kind());
                    q.again = Some(Instant::now() + AGAIN);
                    self.changed.notify_all();
                    continue;
                }
                Err(e) => {
                    if q.said != Some(e.kind()) {
                        eprintln!("ferro-wm: {} isn't saved: {e}", path.display());
                    }
                    q.said = Some(e.kind());
                }
                Ok(()) => {
                    q.said = None;
                    q.folders.extend(path.parent().map(Path::to_owned));
                }
            }
            // Asked for again meanwhile: that one is still to be written.
            if q.files.get(&path).is_some_and(|w| w.0 == number) {
                q.files.remove(&path);
            }
            self.changed.notify_all();
        }
    }
}

fn put(path: &Path, text: Option<&str>) -> io::Result<()> {
    let Some(text) = text else {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Beside it first, then in its place: cut short (the computer stops, the
    // window manager restarts), the old one is still whole. A link stays one.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let old = std::fs::metadata(&path).ok().map(|m| m.permissions());
    // Made read-only to keep it as it is: it's kept, as writing to it would.
    if old.as_ref().is_some_and(std::fs::Permissions::readonly) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let new = beside(&path);
    let done = write_through(&new, text).and_then(|()| {
        if let Some(old) = old {
            std::fs::set_permissions(&new, old)?;
        }
        std::fs::rename(&new, &path)
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

/// Writes a file and waits until it's on the disk itself: put in the old one's
/// place before that, it could be found empty after a crash.
fn write_through(path: &Path, text: &str) -> io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(text.as_bytes())?;
    match file.sync_all() {
        // Not something that can be waited for there.
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => Ok(()),
        done => done,
    }
}

/// `put` without a thread for it.
fn put_now(path: &Path, text: Option<&str>) {
    if let Err(e) = put(path, text) {
        eprintln!("ferro-wm: {} isn't saved: {e}", path.display());
    }
}

/// `.NAME.new`, in the same folder.
fn beside(path: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".new");
    path.with_file_name(name)
}

/// The one writer, its thread started the first time. `None` if it can't be.
fn writer() -> Option<&'static Writer> {
    static WRITER: OnceLock<Option<&'static Writer>> = OnceLock::new();
    *WRITER.get_or_init(|| {
        let w: &'static Writer = Box::leak(Box::default());
        std::thread::Builder::new().name("settings".into()).spawn(move || w.work()).ok().map(|_| w)
    })
}

/// Writes `text` to `path` (its folder made if need be), without waiting.
pub fn write(path: &Path, text: String) {
    match writer() {
        Some(w) => w.ask(path, Some(text)),
        None => put_now(path, Some(&text)),
    }
}

/// Removes `path`, without waiting.
pub fn remove(path: &Path) {
    match writer() {
        Some(w) => w.ask(path, None),
        None => put_now(path, None),
    }
}

/// What's in `path`, or what's about to be.
pub fn read(path: &Path) -> io::Result<String> {
    match writer() {
        Some(w) => w.read(path),
        None => std::fs::read_to_string(path),
    }
}

/// Before the window manager ends: waits for what's still to be written, a
/// few seconds at most.
pub fn finish() {
    if let Some(w) = writer() {
        if !w.finish(Duration::from_secs(5)) {
            let left: Vec<String> = w.queue().files.keys().map(|p| p.display().to_string()).collect();
            eprintln!("ferro-wm: ending without having saved {}: the disk is full or doesn't answer", left.join(", "));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ferro-later-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn started() -> &'static Writer {
        let w: &'static Writer = Box::leak(Box::default());
        std::thread::spawn(move || w.work());
        w
    }

    #[test]
    fn a_stuck_disk_holds_nobody_up() {
        let dir = folder("stuck");
        // A pipe nobody reads: opening it to write waits, as a busy disk does.
        let file = dir.join("windows.conf");
        let stuck = beside(&file);
        assert!(std::process::Command::new("mkfifo").arg(&stuck).status().unwrap().success());
        let w = started();
        let before = Instant::now();
        for i in 0..100 {
            w.ask(&file, Some(format!("{i}\n")));
        }
        assert_eq!(w.read(&file).unwrap(), "99\n", "what's about to be written is what's read");
        assert!(!w.finish(Duration::from_millis(200)), "still waiting for the disk");
        assert!(before.elapsed() < Duration::from_secs(2));
        // The disk is free again: the newest text arrives last.
        let mut first = String::new();
        std::fs::File::open(&stuck).unwrap().read_to_string(&mut first).unwrap();
        assert_eq!(first.lines().count(), 1);
        assert!(w.finish(Duration::from_secs(5)));
        assert!(std::fs::metadata(&file).unwrap().is_file() || first == "99\n");
        if first != "99\n" {
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "99\n");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_disk_keeps_the_old_file_and_is_tried_again() {
        let dir = folder("full");
        let file = dir.join("windows.conf");
        std::fs::write(&file, "old\n").unwrap();
        // What's written beside it goes to a disk that's always full.
        std::os::unix::fs::symlink("/dev/full", beside(&file)).unwrap();
        let w = started();
        w.ask(&file, Some("new\n".into()));
        let full = Instant::now();
        while w.queue().again.is_none() {
            assert!(full.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old\n");
        assert!(std::fs::symlink_metadata(beside(&file)).is_err(), "nothing half-written is left");
        assert_eq!(w.read(&file).unwrap(), "new\n");
        // There's room now, but more changes don't each try the disk.
        w.ask(&file, Some("newer\n".into()));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old\n");
        // Before ending, it's tried once more.
        assert!(w.finish(Duration::from_secs(30)));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "newer\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_is_whole_at_every_moment() {
        let dir = folder("whole");
        let file = dir.join("windows.conf");
        let text = |i: usize| format!("{}end {i}\n", "x = 1\n".repeat(i * 50));
        let w = started();
        w.ask(&file, Some(text(1)));
        assert!(w.finish(Duration::from_secs(5)));
        for i in 2..60 {
            w.ask(&file, Some(text(i)));
            for _ in 0..20 {
                let now = std::fs::read_to_string(&file).unwrap();
                let n: usize = now.lines().last().unwrap().strip_prefix("end ").unwrap().parse().unwrap();
                assert_eq!(now, text(n));
            }
        }
        assert!(w.finish(Duration::from_secs(60)));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text(59));
        assert!(w.queue().folders.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_read_only_file_is_left_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = folder("kept");
        let file = dir.join("windows.conf");
        std::fs::write(&file, "mine\n").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        let w = started();
        w.ask(&file, Some("new\n".into()));
        assert!(w.finish(Duration::from_secs(30)), "it isn't tried for ever");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
        assert!(std::fs::symlink_metadata(beside(&file)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_removes_and_makes_the_folder() {
        let dir = folder("plain");
        let file = dir.join("new/start-hidden");
        let w = started();
        w.ask(&file, Some("a\n".into()));
        assert!(w.finish(Duration::from_secs(5)));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\n");
        assert_eq!(w.read(&file).unwrap(), "a\n");
        w.ask(&file, None);
        assert!(w.read(&file).is_err());
        assert!(w.finish(Duration::from_secs(5)));
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
