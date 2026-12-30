//! The desktop stays usable when memory is full or the processor is busy
//! (see ferro_ui::steady for why it wouldn't): the gate, being root's and
//! what the desktop starts through, sees to it.
//!
//! - It holds in memory the files the display server runs from, and the
//!   window manager's, the Task Manager's and its own.
//! - It starts the window manager and the Task Manager ahead of other
//!   programs in the queue for the processor, and lets them stay in memory.
//!   What they start is ordinary again.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;

/// The place in the queue (nice): -20 first, 0 ordinary.
const NICE: i32 = -10;
/// A file larger than this isn't held: a graphics driver's compiler (LLVM,
/// over 100 MB) isn't what moves the pointer.
const LARGEST: u64 = 16 << 20;
/// All of them together, or a 32nd of the computer's memory if that's less.
const MOST: u64 = 64 << 20;
const OURS: [&str; 3] = ["/usr/local/bin/ferro-xgate", "/usr/local/bin/ferro-wm", "/usr/local/bin/ferro-taskmgr"];

/// `sched_setattr`'s argument (the C library has no name for it).
#[repr(C)]
struct SchedAttr {
    size: u32,
    policy: u32,
    flags: u64,
    nice: i32,
    priority: u32,
    runtime: u64,
    deadline: u64,
    period: u64,
}

/// Between fork and exec, while still root: the program about to start goes
/// ahead of others, and may stay in memory. Its children don't go ahead
/// (SCHED_FLAG_RESET_ON_FORK), whatever they are.
pub fn ahead() {
    let attr = SchedAttr {
        size: std::mem::size_of::<SchedAttr>() as u32,
        policy: libc::SCHED_OTHER as u32,
        flags: 1,
        nice: NICE,
        priority: 0,
        runtime: 0,
        deadline: 0,
        period: 0,
    };
    let all = libc::rlimit { rlim_cur: libc::RLIM_INFINITY, rlim_max: libc::RLIM_INFINITY };
    // SAFETY: system calls only, on local values. Refused (a gate that isn't
    // root's, in a test), the program starts as any other.
    unsafe {
        libc::syscall(libc::SYS_sched_setattr, 0, &attr, 0);
        libc::setrlimit(libc::RLIMIT_MEMLOCK, &all);
    }
}

/// The files a process runs code from, by its /proc maps.
fn code_files(maps: &str) -> BTreeSet<String> {
    maps.lines()
        .filter(|l| l.split_whitespace().nth(1).is_some_and(|p| p.contains('x')))
        .filter_map(|l| l.find('/').map(|i| l[i..].to_owned()))
        .filter(|p| !p.ends_with(" (deleted)") && !p.starts_with("/dev/") && !p.starts_with("/memfd:"))
        .collect()
}

/// Which of `files` (name, size) to hold: the small ones first, up to `most`.
fn choose(mut files: Vec<(String, u64)>, most: u64) -> Vec<String> {
    files.sort_by_key(|f| f.1);
    let mut left = most;
    files
        .into_iter()
        .filter(|&(_, size)| {
            let fits = size > 0 && size <= LARGEST && size <= left;
            if fits {
                left -= size;
            }
            fits
        })
        .map(|(name, _)| name)
        .collect()
}

/// Reads a file into memory and holds it there until this process ends.
fn hold(path: &str) -> io::Result<()> {
    let f = fs::File::open(path)?;
    let len = f.metadata()?.len() as usize;
    // SAFETY: a new read-only mapping, never touched by this program, only locked.
    unsafe {
        let at = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), 0);
        if at == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        if libc::mlock(at, len) != 0 {
            let e = io::Error::last_os_error();
            libc::munmap(at, len);
            return Err(e);
        }
    }
    Ok(())
}

/// Holds the desktop in memory: `display` is the display server's process.
pub fn hold_desktop(display: u32) {
    ferro_ui::steady::stay_in_memory();
    let mut files: BTreeSet<String> = OURS.iter().map(|s| s.to_string()).collect();
    files.extend(code_files(&fs::read_to_string(format!("/proc/{display}/maps")).unwrap_or_default()));
    let sized = files.into_iter().filter_map(|p| fs::metadata(&p).ok().map(|m| (p, m.len()))).collect();
    let total = fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("MemTotal:")?.trim().strip_suffix(" kB")?.parse::<u64>().ok()))
        .unwrap_or(0)
        * 1024;
    let chosen = choose(sized, MOST.min(total / 32));
    let held = chosen.iter().filter(|p| hold(p).is_ok()).count();
    eprintln!("ferro-xgate: {held} of the desktop's files held in memory");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_files_code_runs_from() {
        let maps = "55d0-55d1 r--p 00000000 fd:01 12 /usr/lib/xorg/Xorg\n\
                    55d1-55d2 r-xp 00001000 fd:01 12 /usr/lib/xorg/Xorg\n\
                    7f00-7f01 r-xp 00000000 fd:01 13                         /usr/lib/x86_64-linux-gnu/libc.so.6\n\
                    7f02-7f03 r--p 00000000 fd:01 14 /usr/share/fonts/a.ttf\n\
                    7f04-7f05 r-xp 00000000 fd:01 15 /usr/lib/gone.so (deleted)\n\
                    7f06-7f07 rwxs 00000000 00:05 16 /dev/dri/card0\n\
                    7ffe-7fff r-xp 00000000 00:00 0 [vdso]\n";
        let files: Vec<String> = code_files(maps).into_iter().collect();
        assert_eq!(files, ["/usr/lib/x86_64-linux-gnu/libc.so.6", "/usr/lib/xorg/Xorg"]);
    }

    #[test]
    fn small_ones_first_and_never_too_much() {
        let f = |n: &str, mb: u64| (n.to_owned(), mb << 20);
        let files = vec![f("llvm", 130), f("xorg", 3), f("driver", 15), f("libc", 2), f("empty", 0)];
        assert_eq!(choose(files.clone(), 64 << 20), ["libc", "xorg", "driver"]);
        assert_eq!(choose(files, 6 << 20), ["libc", "xorg"]);
    }

    #[test]
    fn holds_a_file() {
        // Within the 8 MB any program may lock.
        assert!(hold("/proc/self/exe").is_ok() || fs::metadata("/proc/self/exe").unwrap().len() > 8 << 20);
        assert!(hold("/nonexistent").is_err());
    }
}
