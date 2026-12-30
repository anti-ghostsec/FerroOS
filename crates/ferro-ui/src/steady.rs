//! Staying usable when memory is full or the processor is busy: what the
//! desktop itself is made of (the display server, the gate, the window
//! manager, the Task Manager) isn't pushed out of memory by other programs.
//!
//! FerroOS sets up no swap on a disk, so when memory runs out the kernel takes back what
//! it can read from the disk again: the code of running programs, the
//! desktop's as readily as any other's. Every move of the mouse then waits
//! for the disk. What's locked here is never taken back.
//!
//! An ordinary program may lock 8 MB. The gate (root's) starts the window
//! manager and the Task Manager without that limit, and ahead of other
//! programs in the queue for the processor (`ferro-xgate run`, steady.rs
//! there); started any other way, these do nothing.

use std::sync::atomic::{AtomicI32, Ordering};

/// The cores chosen in the Task Manager for programs, and for the desktop
/// (heavy/ferro-limit writes them; no file: any).
const PROGRAMS: &str = "/var/lib/ferro/cores";
const DESKTOP: &str = "/var/lib/ferro/desktop-cores";

/// As many as Debian's kernel takes (libc's own cpu_set_t ends at 1024).
const MOST: usize = 8192;

/// The cores a program about to start goes on, a bit for each, if the
/// desktop has its own.
#[derive(Clone, Copy, Default)]
pub struct Place(Option<[u64; MOST / 64]>);

/// "0-3,8" as those numbers.
fn cores_in(list: &str) -> Vec<usize> {
    list.trim()
        .split(',')
        .filter_map(|part| {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            Some(a.parse().ok()?..=b.parse::<usize>().ok()?.min(MOST - 1))
        })
        .flatten()
        .collect()
}

/// Where a program goes: one of the desktop's own (`desktop`), or any other.
/// Without cores of the desktop's own there's nothing to say: the kernel
/// holds everyone to theirs by itself.
pub fn place(desktop: bool) -> Place {
    let Ok(own) = std::fs::read_to_string(DESKTOP) else { return Place(None) };
    let list = if desktop { own } else { std::fs::read_to_string(PROGRAMS).unwrap_or_else(|_| format!("0-{}", MOST - 1)) };
    let cores = cores_in(&list);
    if cores.is_empty() {
        return Place(None);
    }
    let mut set = [0; MOST / 64];
    for c in cores.into_iter().filter(|&c| c < MOST) {
        set[c / 64] |= 1 << (c % 64);
    }
    Place(Some(set))
}

impl Place {
    /// Between fork and exec: goes there, and what it starts with it.
    pub fn take(&self) {
        if let Some(set) = &self.0 {
            // SAFETY: a system call that reads as many bytes as said.
            unsafe { libc::sched_setaffinity(0, std::mem::size_of_val(set), set.as_ptr().cast()) };
        }
    }
}

/// Set by the gate for the window manager, which runs in the desktop's own
/// share of memory: the number of an open file, the list of processes in the
/// person's share (their logon session). Written to, it takes a process in.
pub const PROGRAMS_SHARE: &str = "FERRO_PROGRAMS_SHARE";
static SHARE: AtomicI32 = AtomicI32::new(-1);

/// Takes that file over, as the program starts (before it has threads):
/// what it starts gets neither the file nor its number.
pub fn take_share() {
    let Some(fd) = std::env::var(PROGRAMS_SHARE).ok().and_then(|v| v.parse::<i32>().ok()).filter(|n| *n > 2) else { return };
    std::env::remove_var(PROGRAMS_SHARE);
    // SAFETY: only sets a flag of a file, if there's one by that number.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == 0 {
        SHARE.store(fd, Ordering::Relaxed);
    }
}

/// What an ordinary program may lock: systemd's own limit, 8 MB.
const ORDINARY: libc::rlim_t = 8 << 20;

/// Keeps this program in memory from now on, what it uses later included
/// (only pages it really touches, so nothing is loaded for this). Only
/// where the gate lifted the limit: under one, a program that keeps what
/// it uses later can't get more memory once it's reached. Whether it did.
pub fn stay_in_memory() -> bool {
    let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: getrlimit fills `l`; mlockall takes only flags.
    unsafe {
        // (geteuid: root needs no limit lifted.)
        (libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut l) == 0 && l.rlim_cur == libc::RLIM_INFINITY || libc::geteuid() == 0)
            && libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE | libc::MCL_ONFAULT) == 0
    }
}

/// Between fork and exec: the program about to start is an ordinary one,
/// with the ordinary limit, in the person's share of memory, not the
/// desktop's. (Its place in the queue is ordinary already: the kernel puts
/// that back in every child.) Before `Place::take`: the desktop's share may
/// not have the cores programs go on.
pub fn as_ordinary() {
    let share = SHARE.load(Ordering::Relaxed);
    if share >= 0 {
        // SAFETY: a system call; "0" is this process.
        unsafe { libc::write(share, b"0".as_ptr().cast(), 1) };
    }
    let l = libc::rlimit { rlim_cur: ORDINARY, rlim_max: ORDINARY };
    let mut now = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: system calls only, on local values: fine between fork and exec.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut now) == 0 && now.rlim_cur == libc::RLIM_INFINITY {
            libc::setrlimit(libc::RLIMIT_MEMLOCK, &l);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_which_cores() {
        assert_eq!(super::cores_in("0-2,7\n"), [0, 1, 2, 7]);
        assert_eq!(super::cores_in("x,3"), [3]);
        assert_eq!(super::cores_in("0-99999").len(), super::MOST, "no more than fit");
        assert!(super::cores_in("").is_empty());
    }
}
