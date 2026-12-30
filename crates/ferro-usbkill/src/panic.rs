//! The panic key from under the display, and the disks' keys wiped before
//! the power goes.
//!
//! Ctrl+Alt+End powers off at once. The desktop, the screensaver and the
//! logon screen each catch it, but they're programs on the display: if the
//! display hangs, they never see it. This reads the keyboards themselves
//! (as root, from the kernel), so it works with the display hung, on a
//! text console, anywhere. Only those three keys are looked at; nothing
//! typed is kept, written or sent anywhere.
//!
//! Powering off leaves the encrypted disks' keys in memory until the power
//! is gone, and memory holds what it had for a few seconds after (longer,
//! cooled). So first each encrypted disk is paused and the kernel told to
//! wipe its key (`cryptsetup luksSuspend` does the same). That's given
//! 300 ms; the power goes off then whatever happened, so a disk that
//! won't pause can't hold it up.
//!
//! What runs after the disks are paused can't read anything from them, so
//! the whole program is kept in memory from the start (`lock_in_memory`).

use std::fs::File;
use std::io::Read as _;
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Keeps all of this program in memory, now and as it grows: nothing it
/// does at the end needs the disk.
pub fn lock_in_memory() {
    // SAFETY: mlockall has no memory-safety preconditions.
    unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) };
}

/// This thread before every ordinary program, however many are running
/// (real-time, SCHED_RR): it looks for a moment and waits again, so it
/// takes next to nothing from them. What it starts is ordinary.
pub fn go_first() {
    // The kernel's own struct sched_param is this one number. Asked of the
    // kernel itself: musl's sched_setscheduler only ever says it can't.
    let priority: libc::c_int = 50;
    let how = libc::SCHED_RR | libc::SCHED_RESET_ON_FORK;
    // SAFETY: the kernel reads one int, which outlives the call.
    if unsafe { libc::syscall(libc::SYS_sched_setscheduler, 0, how, &raw const priority) } != 0 {
        eprintln!("ferro-usbkill: no real-time priority: {}", std::io::Error::last_os_error());
    }
}

/// The device-mapper's ioctl header (struct dm_ioctl, linux/dm-ioctl.h).
const DM_SIZE: usize = 312;
const DM_SUSPEND_FLAG: u32 = 1 << 1;
const DM_SKIP_LOCKFS_FLAG: u32 = 1 << 10;
const DM_NOFLUSH_FLAG: u32 = 1 << 11;

/// _IOWR(0xfd, nr, struct dm_ioctl)
const fn dm_ioctl(nr: u64) -> u64 {
    (3 << 30) | ((DM_SIZE as u64) << 16) | (0xfd << 8) | nr
}
const DM_DEV_SUSPEND: u64 = dm_ioctl(6);
const DM_TARGET_MSG: u64 = dm_ioctl(14);

/// A dm_ioctl for the device `name`, with `extra` bytes after the header.
fn dm_header(name: &str, flags: u32, extra: usize) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() >= 128 {
        return None;
    }
    let mut b = vec![0u8; DM_SIZE + extra];
    let put = |b: &mut Vec<u8>, at: usize, v: u32| {
        if let Some(s) = b.get_mut(at..at + 4) {
            s.copy_from_slice(&v.to_ne_bytes());
        }
    };
    put(&mut b, 0, 4); // version 4.0.0
    put(&mut b, 12, (DM_SIZE + extra) as u32); // data_size
    put(&mut b, 16, DM_SIZE as u32); // data_start
    put(&mut b, 28, flags);
    b.get_mut(48..48 + name.len())?.copy_from_slice(name.as_bytes());
    Some(b)
}

/// The "key wipe" message for `name` (struct dm_target_msg: sector 0, then
/// the text).
fn wipe_message(name: &str) -> Option<Vec<u8>> {
    let text = b"key wipe\0";
    let mut b = dm_header(name, 0, 8 + text.len())?;
    b.get_mut(DM_SIZE + 8..DM_SIZE + 8 + text.len())?.copy_from_slice(text);
    Some(b)
}

/// The encrypted disks (dm-crypt devices), by their device-mapper names.
pub fn crypt_devices(sys_block: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(sys_block) else { return Vec::new() };
    dir.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("dm-"))
        .filter_map(|e| {
            let uuid = std::fs::read_to_string(e.path().join("dm/uuid")).ok()?;
            let name = std::fs::read_to_string(e.path().join("dm/name")).ok()?;
            uuid.starts_with("CRYPT-").then(|| name.trim().to_owned()).filter(|n| !n.is_empty())
        })
        .collect()
}

fn ioctl(control: &File, request: u64, buf: &mut [u8]) -> bool {
    // SAFETY: buf is a dm_ioctl of the size its data_size says, and lives
    // for the call.
    unsafe { libc::ioctl(control.as_raw_fd(), request as _, buf.as_mut_ptr()) == 0 }
}

/// Pauses each encrypted disk and has its key wiped, within `within`. How
/// many keys were wiped (by then).
pub fn wipe_disk_keys(within: Duration) -> usize {
    let names = crypt_devices(Path::new("/sys/block"));
    if names.is_empty() {
        return 0;
    }
    let Ok(control) = File::options().read(true).write(true).open("/dev/mapper/control") else { return 0 };
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().stack_size(64 << 10).spawn(move || {
        go_first();
        for name in names {
            // Paused without waiting for the file system or for writes in
            // flight: they wait in memory, and the power is going anyway.
            let Some(mut suspend) = dm_header(&name, DM_SUSPEND_FLAG | DM_SKIP_LOCKFS_FLAG | DM_NOFLUSH_FLAG, 0) else { continue };
            let Some(mut wipe) = wipe_message(&name) else { continue };
            if ioctl(&control, DM_DEV_SUSPEND, &mut suspend) && ioctl(&control, DM_TARGET_MSG, &mut wipe) {
                let _ = tx.send(());
            }
        }
    });
    if spawned.is_err() {
        return 0;
    }
    let end = Instant::now() + within;
    let mut wiped = 0;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(()) => wiped += 1,
            Err(_) => break,
        }
    }
    wiped
}

// ---- the keyboards ----

const EV_KEY: u16 = 1;
const KEY_LEFTCTRL: u16 = 29;
const KEY_LEFTALT: u16 = 56;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_RIGHTALT: u16 = 100;
const KEY_END: u16 = 107;
/// struct input_event on 64-bit: the time (16 bytes), type, code, value.
const EVENT_SIZE: usize = 24;

/// Whether a device's key capabilities (sysfs: hex words, the highest
/// first, each as wide as a long) include `key`.
pub fn has_key(caps: &str, key: u16) -> bool {
    let words: Vec<&str> = caps.split_whitespace().collect();
    let bits = usize::BITS as usize;
    let (word, bit) = (key as usize / bits, key as usize % bits);
    words.len() > word && words.get(words.len() - 1 - word).and_then(|w| u64::from_str_radix(w, 16).ok()).is_some_and(|w| (w >> bit) & 1 == 1)
}

/// Ctrl and Alt held on one keyboard.
#[derive(Default)]
pub struct Held {
    ctrl: [bool; 2],
    alt: [bool; 2],
}

impl Held {
    /// One key event: whether it's End pressed with Ctrl and Alt held.
    pub fn panic(&mut self, code: u16, value: i32) -> bool {
        let down = value != 0;
        match code {
            KEY_LEFTCTRL => self.ctrl[0] = down,
            KEY_RIGHTCTRL => self.ctrl[1] = down,
            KEY_LEFTALT => self.alt[0] = down,
            KEY_RIGHTALT => self.alt[1] = down,
            KEY_END => return value == 1 && self.ctrl.iter().any(|&b| b) && self.alt.iter().any(|&b| b),
            _ => {}
        }
        false
    }
}

struct Keyboard {
    path: PathBuf,
    file: File,
    held: Held,
}

/// The keyboards there are now (anything with an End key), but those
/// already open.
fn keyboards(open: &[Keyboard]) -> Vec<Keyboard> {
    let Ok(dir) = std::fs::read_dir("/sys/class/input") else { return Vec::new() };
    dir.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("event"))
        .filter(|e| std::fs::read_to_string(e.path().join("device/capabilities/key")).is_ok_and(|c| has_key(&c, KEY_END)))
        .map(|e| Path::new("/dev/input").join(e.file_name()))
        .filter(|p| !open.iter().any(|k| &k.path == p))
        .filter_map(|path| {
            use std::os::unix::fs::OpenOptionsExt as _;
            let file = File::options().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(&path).ok()?;
            Some(Keyboard { path, file, held: Held::default() })
        })
        .collect()
}

/// Watches the keyboards, for good, calling `panic` on Ctrl+Alt+End.
/// Keyboards plugged in later are found within two seconds.
pub fn watch_keys(panic: impl Fn() + Send + 'static) {
    let _ = std::thread::Builder::new().name("panic-key".into()).stack_size(128 << 10).spawn(move || {
        go_first();
        let mut open: Vec<Keyboard> = Vec::new();
        let mut buf = [0u8; EVENT_SIZE * 64];
        let mut looked: Option<Instant> = None;
        loop {
            // Every two seconds, not at every key.
            if looked.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
                let found = keyboards(&open);
                open.extend(found);
                looked = Some(Instant::now());
            }
            let mut fds: Vec<libc::pollfd> = open.iter().map(|k| libc::pollfd { fd: k.file.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
            // SAFETY: fds is a valid array of fds.len() pollfds.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 2000) };
            if n <= 0 {
                if fds.is_empty() {
                    std::thread::sleep(Duration::from_secs(2));
                }
                continue;
            }
            let mut gone = Vec::new();
            for (i, (k, p)) in open.iter_mut().zip(&fds).enumerate() {
                if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                    gone.push(i);
                    continue;
                }
                if p.revents & libc::POLLIN == 0 {
                    continue;
                }
                let Ok(len) = k.file.read(&mut buf) else { continue };
                let (events, _) = buf.get(..len).unwrap_or_default().as_chunks::<EVENT_SIZE>();
                for ev in events {
                    let (kind, code) = (u16::from_ne_bytes([ev[16], ev[17]]), u16::from_ne_bytes([ev[18], ev[19]]));
                    let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                    if kind == EV_KEY && k.held.panic(code, value) {
                        panic();
                    }
                }
            }
            for i in gone.into_iter().rev() {
                open.remove(i);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dm_ioctl_numbers() {
        // As linux/dm-ioctl.h has them on x86-64.
        assert_eq!(DM_DEV_SUSPEND, 0xc138_fd06);
        assert_eq!(DM_TARGET_MSG, 0xc138_fd0e);
    }

    #[test]
    fn dm_buffers() {
        let b = dm_header("ferro-system", DM_SUSPEND_FLAG, 0).unwrap();
        assert_eq!(b.len(), 312);
        assert_eq!(&b[0..4], &4u32.to_ne_bytes());
        assert_eq!(&b[12..16], &312u32.to_ne_bytes());
        assert_eq!(&b[16..20], &312u32.to_ne_bytes());
        assert_eq!(&b[28..32], &2u32.to_ne_bytes());
        assert_eq!(&b[48..60], b"ferro-system");
        assert_eq!(b[60], 0);
        let m = wipe_message("ferro-system").unwrap();
        assert_eq!(m.len(), 312 + 8 + 9);
        assert_eq!(&m[12..16], &(312u32 + 17).to_ne_bytes());
        assert_eq!(&m[312..320], &[0; 8]);
        assert_eq!(&m[320..], b"key wipe\0");
        assert!(dm_header("", 0, 0).is_none());
        assert!(dm_header(&"x".repeat(128), 0, 0).is_none());
    }

    #[test]
    fn finds_crypt_devices() {
        let d = std::env::temp_dir().join(format!("ferro-usbkill-dm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (dev, uuid, name) in [("dm-0", "CRYPT-LUKS2-abc-ferro-system", "ferro-system"), ("dm-1", "LVM-xyz", "vg-root")] {
            std::fs::create_dir_all(d.join(dev).join("dm")).unwrap();
            std::fs::write(d.join(dev).join("dm/uuid"), format!("{uuid}\n")).unwrap();
            std::fs::write(d.join(dev).join("dm/name"), format!("{name}\n")).unwrap();
        }
        std::fs::create_dir_all(d.join("sda")).unwrap();
        assert_eq!(crypt_devices(&d), ["ferro-system"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn keyboards_have_end() {
        // A full keyboard's key bitmap (End is bit 107, in the lowest word).
        let kb = "120013 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe";
        assert!(has_key(kb, KEY_END));
        assert!(has_key(kb, KEY_LEFTCTRL));
        // A power button: only KEY_POWER (116).
        assert!(!has_key("10000000000000 0", KEY_END));
        assert!(!has_key("", KEY_END));
    }

    #[test]
    fn ctrl_alt_end() {
        let mut h = Held::default();
        assert!(!h.panic(KEY_END, 1));
        assert!(!h.panic(KEY_LEFTCTRL, 1));
        assert!(!h.panic(KEY_END, 1));
        assert!(!h.panic(KEY_RIGHTALT, 1));
        assert!(!h.panic(KEY_END, 2), "a held End repeating isn't a new press");
        assert!(h.panic(KEY_END, 1));
        assert!(!h.panic(KEY_LEFTCTRL, 0));
        assert!(!h.panic(KEY_END, 1));
    }
}
