//! What a program may take of the processor: its priority, which cores it
//! may use, how much of the computer; and the cores all programs together
//! may. Reading it needs nothing; the cores of one's own program are set
//! right here; the rest is root's (heavy/ferro-limit, through sudo without
//! a password, for one's own programs only).

use std::fs;

const HELPER: &str = "/usr/local/sbin/ferro-limit";
/// The priorities offered: what the helper calls each, what it's shown as.
pub const PRIORITIES: [(&str, &str); 5] = [("lowest", "Lowest"), ("low", "Low"), ("normal", "Normal"), ("high", "High"), ("highest", "Highest")];
/// The shares of the whole computer offered; none: as much as it likes.
pub const SHARES: [(Option<u32>, &str); 5] = [(None, "No limit"), (Some(75), "75%"), (Some(50), "50%"), (Some(25), "25%"), (Some(10), "10%")];
/// The memory that can be kept just for a program, in MB; and the cores.
pub const KEEP_MB: [(u32, &str); 5] = [(0, "None"), (1024, "1 GB"), (2048, "2 GB"), (4096, "4 GB"), (8192, "8 GB")];
pub const KEEP_CORES: [(u32, &str); 5] = [(0, "None"), (1, "1 core"), (2, "2 cores"), (4, "4 cores"), (8, "8 cores")];
/// How much of the programs' cores they may use, in percent.
pub const LOADS: [(Option<u32>, &str); 5] = [(None, "No limit"), (Some(90), "90%"), (Some(75), "75%"), (Some(50), "50%"), (Some(25), "25%")];
/// The processor's top speed: what the helper calls each, what it's shown as.
pub const SPEEDS: [(&str, &str); 4] = [("full", "Full"), ("noturbo", "No turbo"), ("75", "75%"), ("50", "50%")];
/// As many cores as fit the window.
pub const MOST_CORES: usize = 64;

/// What's set for one program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// Which of PRIORITIES.
    pub priority: usize,
    /// Its share of the whole computer, in percent, if it has a limit.
    pub share: Option<u32>,
    /// Whether it may use each core.
    pub cores: Vec<bool>,
    /// Memory (MB) and how many cores are kept just for it.
    pub kept_mb: u32,
    pub kept_cores: u32,
}

/// The nearest of PRIORITIES to a nice value.
fn priority_of(nice: i32) -> usize {
    match nice {
        15.. => 0,
        5..=14 => 1,
        -2..=4 => 2,
        -6..=-3 => 3,
        _ => 4,
    }
}

/// The nice value in /proc/PID/stat (field 19; the name may hold anything).
fn nice_in(stat: &str) -> Option<i32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(16)?.parse().ok()
}

/// "0-3,8" as which cores those are, of `n`.
pub fn cores_in(list: &str, n: usize) -> Vec<bool> {
    let mut on = vec![false; n];
    for part in list.trim().split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
            for c in on.iter_mut().take(b.saturating_add(1)).skip(a) {
                *c = true;
            }
        }
    }
    on
}

/// `cpu.max` ("400000 100000" or "max 100000") as a share of `cores` cores.
fn share_in(cpu_max: &str, cores: usize) -> Option<u32> {
    let (quota, period) = cpu_max.trim().split_once(' ')?;
    let (quota, period) = (quota.parse::<u64>().ok()?, period.parse::<u64>().ok()?);
    Some((quota * 100 / (period * cores as u64).max(1)).max(1) as u32)
}

/// The helper's note of what's kept for a program ("MB LEFT CORES").
fn kept_in(note: &str) -> Option<(u32, u32)> {
    let mut words = note.split_whitespace();
    Some((words.next()?.parse().ok()?, words.nth(1)?.parse().ok()?))
}

/// How many cores the computer has.
pub fn core_count() -> usize {
    fs::read_to_string("/sys/devices/system/cpu/present").map(|t| cores_in(&t, MOST_CORES).iter().filter(|&&c| c).count()).unwrap_or(1).max(1)
}

/// What's set for process `pid`.
pub fn of(pid: u32, cores: usize) -> Option<Limits> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let allowed = status.lines().find_map(|l| l.strip_prefix("Cpus_allowed_list:")).unwrap_or("");
    let group = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let group = group.lines().find_map(|l| l.strip_prefix("0::"))?.to_owned();
    let scope = group.rsplit('/').next().unwrap_or_default();
    let (kept_mb, kept_cores) = fs::read_to_string(format!("/run/ferro/kept/{scope}")).ok().and_then(|t| kept_in(&t)).unwrap_or_default();
    Some(Limits {
        kept_mb,
        kept_cores,
        priority: priority_of(nice_in(&stat)?),
        // Only a limit set here: a service's own isn't this program's.
        share: group
            .contains("/ferro-limit-")
            .then(|| fs::read_to_string(format!("/sys/fs/cgroup{group}/cpu.max")).ok())
            .flatten()
            .and_then(|t| share_in(&t, cores)),
        cores: cores_in(allowed, cores),
    })
}

/// What's set for the whole computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Computer {
    /// The cores all programs together may use, and the desktop's.
    pub programs: Vec<bool>,
    pub desktop: Vec<bool>,
    /// How much of the programs' cores they may use, in percent.
    pub load: Option<u32>,
    /// Which of SPEEDS is the processor's top speed, if it can be set.
    pub speed: Option<usize>,
}

pub fn computer(cores: usize) -> Computer {
    let kept = |name: &str| fs::read_to_string(format!("/var/lib/ferro/{name}")).ok();
    let list = |name: &str| kept(name).map(|t| cores_in(&t, cores)).filter(|c| c.contains(&true)).unwrap_or_else(|| vec![true; cores]);
    Computer { programs: list("cores"), desktop: list("desktop-cores"), load: kept("load").and_then(|t| t.trim().parse().ok()), speed: speed() }
}

/// Those cores as the helper takes them: "0,1,5", or "all".
fn list_of(cores: &[bool]) -> String {
    if !cores.contains(&false) {
        return "all".into();
    }
    cores.iter().enumerate().filter(|(_, &on)| on).map(|(c, _)| c.to_string()).collect::<Vec<_>>().join(",")
}

/// The other half of core 0, where each core is two (threads): the
/// numbers from there on are second halves.
pub fn second_half() -> Option<usize> {
    let t = fs::read_to_string("/sys/devices/system/cpu/cpu0/topology/thread_siblings_list").ok()?;
    cores_in(&t, MOST_CORES).iter().enumerate().skip(1).find(|(_, &on)| on).map(|(c, _)| c)
}

/// Which of SPEEDS is the processor's top speed; none if it can't be set.
fn speed() -> Option<usize> {
    let cpu = std::path::Path::new("/sys/devices/system/cpu");
    if !["cpufreq/boost", "intel_pstate/no_turbo", "cpufreq/policy0/scaling_max_freq"].iter().any(|f| cpu.join(f).exists()) {
        return None;
    }
    let kept = fs::read_to_string("/var/lib/ferro/speed").unwrap_or_default();
    Some(SPEEDS.iter().position(|(s, _)| *s == kept.trim()).unwrap_or(0))
}

/// Every process there is: (number, its parent's).
fn parents() -> Vec<(u32, u32)> {
    let Ok(dir) = fs::read_dir("/proc") else { return Vec::new() };
    dir.flatten()
        .filter_map(|e| {
            let pid = e.file_name().to_str()?.parse().ok()?;
            let stat = fs::read_to_string(e.path().join("stat")).ok()?;
            Some((pid, stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()?))
        })
        .collect()
}

/// `pid`, then everything it started, and what that started.
fn family_in(pid: u32, all: &[(u32, u32)]) -> Vec<u32> {
    let mut out = vec![pid];
    let mut i = 0;
    while i < out.len() {
        for &(p, parent) in all {
            if parent == out[i] && !out.contains(&p) {
                out.push(p);
            }
        }
        i += 1;
    }
    out
}

pub fn family(pid: u32) -> Vec<u32> {
    family_in(pid, &parents())
}

/// `pid` and what it started, those that are this person's own.
fn own_family(pid: u32) -> Vec<u32> {
    // SAFETY: getuid only reads this process's user.
    let me = unsafe { libc::getuid() }.to_string();
    let mine = |p: &u32| {
        fs::read_to_string(format!("/proc/{p}/status"))
            .is_ok_and(|s| s.lines().find_map(|l| l.strip_prefix("Uid:")).is_some_and(|l| l.split_whitespace().take(2).all(|u| u == me)))
    };
    if !mine(&pid) {
        return Vec::new();
    }
    family(pid).into_iter().filter(mine).collect()
}

/// Runs the helper; what to say if it couldn't.
fn helper(args: &[String]) -> Result<(), &'static str> {
    if !std::path::Path::new(HELPER).exists() {
        return Err("This needs a newer FerroOS: update it.");
    }
    let done = std::process::Command::new("sudo")
        .args(["-n", HELPER])
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|_| "It couldn't be set.")?;
    if done.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&done.stderr);
    Err(if why.contains("part of the desktop") {
        "The desktop itself has its own place already."
    } else if why.contains("close it first") {
        "Another program was unfrozen: close it first."
    } else if why.contains("memory is free") {
        "Not enough memory is free to keep that much."
    } else if why.contains("stay everyone's") {
        "Half of the cores at least stay everyone's."
    } else if why.contains("speed can't be set") {
        "This processor's speed can't be set."
    } else if why.contains("next restart") {
        "That works after the next restart."
    } else if why.contains("password") {
        "Only an administrator's account can set this."
    } else {
        "It couldn't be set."
    })
}

/// What can be asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Priority(u32, usize),
    Share(u32, Option<u32>),
    Cores(u32, Vec<bool>),
    KeepMemory(u32, u32),
    KeepCores(u32, u32),
    Unfreeze(u32),
    /// Ticked in the window, not set yet: programs', the desktop's.
    Choose(Vec<bool>, Vec<bool>),
    Computer(Vec<bool>, Vec<bool>),
    Load(Option<u32>),
    Speed(usize),
}

const NOT_YOURS: &str = "That one belongs to the system or another account.";

/// Makes it so, for the program and everything it started; what to say.
pub fn apply(change: &Change) -> &'static str {
    let with = |first: &[&str], pid: u32| -> Result<(), &'static str> {
        let family = own_family(pid);
        if family.is_empty() {
            return Err(NOT_YOURS);
        }
        helper(&first.iter().map(|s| s.to_string()).chain(family.iter().map(u32::to_string)).collect::<Vec<_>>())
    };
    let or_none = |n: u32| if n == 0 { "none".to_owned() } else { n.to_string() };
    let kept = |n: u32| if n == 0 { "No longer kept." } else { "Kept for it until it ends." };
    let done = match change {
        Change::Priority(pid, p) => with(&["priority", PRIORITIES[*p].0], *pid).map(|()| "Priority set."),
        Change::Share(pid, share) => {
            let share = share.map_or("none".to_owned(), |s| s.to_string());
            with(&["cpu", &share], *pid).map(|()| "CPU load limit set.")
        }
        Change::Cores(pid, cores) => set_cores(*pid, cores).map(|()| "Cores set."),
        Change::KeepMemory(pid, mb) => with(&["keep", "memory", &or_none(*mb)], *pid).map(|()| kept(*mb)),
        Change::KeepCores(pid, n) => with(&["keep", "cores", &or_none(*n)], *pid).map(|()| kept(*n)),
        Change::Unfreeze(pid) => with(&["unfreeze"], *pid).map(|()| "Given memory: save your work, then close it."),
        Change::Choose(..) => Ok(""),
        Change::Computer(programs, desktop) => helper(&["cores".into(), list_of(programs), list_of(desktop)]).map(|()| "Set for the whole computer."),
        Change::Load(load) => helper(&["load".into(), load.map_or("none".into(), |l| l.to_string())]).map(|()| "Set for the whole computer."),
        Change::Speed(k) => helper(&["speed".into(), SPEEDS[*k].0.into()]).map(|()| "Set for the whole computer."),
    };
    done.unwrap_or_else(|e| e)
}

/// The cores a program may use, each thread of it and of what it started.
fn set_cores(pid: u32, cores: &[bool]) -> Result<(), &'static str> {
    if !cores.contains(&true) {
        return Err("It needs one core at least.");
    }
    let family = own_family(pid);
    if family.is_empty() {
        return Err(NOT_YOURS);
    }
    // SAFETY: an all-zero cpu_set_t is an empty set; CPU_SET stays within it.
    let set = unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for (i, _) in cores.iter().enumerate().filter(|(_, &on)| on) {
            libc::CPU_SET(i, &mut set);
        }
        set
    };
    let mut any = false;
    for p in family {
        for task in fs::read_dir(format!("/proc/{p}/task")).into_iter().flatten().flatten() {
            let Some(tid) = task.file_name().to_str().and_then(|t| t.parse::<i32>().ok()) else { continue };
            // SAFETY: `set` is a cpu_set_t of the size given.
            any |= unsafe { libc::sched_setaffinity(tid, std::mem::size_of::<libc::cpu_set_t>(), &set) } == 0;
        }
    }
    any.then_some(()).ok_or("It couldn't be set.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_is_set() {
        assert_eq!(cores_in("0-2,5\n", 8), [true, true, true, false, false, true, false, false]);
        assert_eq!(cores_in("0-99", 2), [true, true], "more than there are");
        assert_eq!(cores_in("", 2), [false, false]);
        assert_eq!(share_in("400000 100000\n", 16), Some(25));
        assert_eq!(share_in("max 100000", 16), None);
        assert_eq!(kept_in("2048 1500000 4\n"), Some((2048, 4)));
        assert_eq!(kept_in(""), None);
        assert_eq!(list_of(&[true, false, true]), "0,2");
        assert_eq!(list_of(&[true, true]), "all");
        assert_eq!(nice_in("7 (a) b) S 1 7 7 0 -1 4194560 1 0 0 0 1 2 0 0 30 10 4 0 99"), Some(10));
        assert_eq!([19, 10, 0, -4, -8, -10].map(priority_of), [0, 1, 2, 3, 4, 4]);
    }

    #[test]
    fn a_program_and_what_it_started() {
        let all = [(1, 0), (10, 1), (11, 10), (12, 11), (20, 1)];
        assert_eq!(family_in(10, &all), [10, 11, 12]);
        assert_eq!(family_in(20, &all), [20]);
    }

    #[test]
    fn this_ones_cores() {
        let n = core_count();
        let me = std::process::id();
        let now = of(me, n).unwrap();
        assert_eq!(now.cores.len(), n);
        assert!(now.cores.contains(&true));
        // Set to what they are already: nothing changes, and it's allowed.
        assert_eq!(set_cores(me, &now.cores), Ok(()));
        assert_eq!(of(me, n).unwrap().cores, now.cores);
        assert!(set_cores(me, &vec![false; n]).is_err(), "none at all");
        assert_eq!(set_cores(1, &now.cores), Err(NOT_YOURS));
    }
}
