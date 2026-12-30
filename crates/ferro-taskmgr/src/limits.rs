//! What a program may take of the processor: its priority, which cores it
//! may use, how much of the computer; and the cores all programs together
//! may. Reading it needs nothing; the cores of one's own program are set
//! right here; the rest is root's (heavy/ferro-limit, through sudo without
//! a password, for one's own programs only).

use std::borrow::Cow;
use std::fs;

/// What to say to the person.
pub type Said = Cow<'static, str>;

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
/// As many processor numbers as are looked at: all that Debian's kernel takes.
const MOST_CPUS: usize = 8192;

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

/// "0-3,8" as those numbers, none past what's looked at.
fn numbers(list: &str) -> Vec<usize> {
    list.trim()
        .split(',')
        .filter_map(|part| {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            Some(a.parse::<usize>().ok()?..b.parse::<usize>().ok()?.saturating_add(1).min(MOST_CPUS))
        })
        .flatten()
        .collect()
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

/// The computer's real cores: the numbers Linux has for each. Most
/// processors do two things at a time on each core, and Linux counts those
/// as two; shown and set, a core is always the whole of it.
pub type Cores = Vec<Vec<usize>>;

/// Looked up once: they stay what they are, and there can be thousands.
pub fn real_cores() -> &'static Cores {
    static CORES: std::sync::OnceLock<Cores> = std::sync::OnceLock::new();
    CORES.get_or_init(|| {
        let cpu = "/sys/devices/system/cpu";
        let present = fs::read_to_string(format!("{cpu}/present")).unwrap_or_else(|_| "0".into());
        real_in(&present, |c| fs::read_to_string(format!("{cpu}/cpu{c}/topology/thread_siblings_list")).ok())
    })
}

fn real_in(present: &str, siblings: impl Fn(usize) -> Option<String>) -> Cores {
    let mut cores: Cores = Vec::new();
    let mut seen = vec![false; MOST_CPUS];
    for c in numbers(present) {
        if seen[c] {
            continue;
        }
        let mut core = siblings(c).map(|t| numbers(&t)).unwrap_or_default();
        if !core.contains(&c) {
            core = vec![c];
        }
        core.iter().for_each(|&c| seen[c] = true);
        cores.push(core);
    }
    cores
}

/// Which real cores a list of Linux's numbers is on.
fn on_cores(list: &str, cores: &Cores) -> Vec<bool> {
    let mut on = vec![false; MOST_CPUS];
    numbers(list).into_iter().for_each(|c| on[c] = true);
    cores.iter().map(|core| core.iter().any(|&c| on[c])).collect()
}

/// Linux's numbers for the real cores that are on.
fn cpus_of(on: &[bool], cores: &Cores) -> Vec<usize> {
    let mut all: Vec<usize> = cores.iter().zip(on).filter(|(_, &on)| on).flat_map(|(core, _)| core.iter().copied()).collect();
    all.sort_unstable();
    all
}

/// What's set for process `pid`.
pub fn of(pid: u32, cores: &Cores) -> Option<Limits> {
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
            .and_then(|t| share_in(&t, cores.iter().map(Vec::len).sum())),
        cores: on_cores(allowed, cores),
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

pub fn computer(cores: &Cores) -> Computer {
    let kept = |name: &str| fs::read_to_string(format!("/var/lib/ferro/{name}")).ok();
    let list = |name: &str| kept(name).map(|t| on_cores(&t, cores)).filter(|c| c.contains(&true)).unwrap_or_else(|| vec![true; cores.len()]);
    Computer { programs: list("cores"), desktop: list("desktop-cores"), load: kept("load").and_then(|t| t.trim().parse().ok()), speed: speed() }
}

/// Those cores as the helper takes them: "0-2,5", or "all".
fn list_of(on: &[bool], cores: &Cores) -> String {
    if !on.contains(&false) {
        return "all".into();
    }
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for c in cpus_of(on, cores) {
        match runs.last_mut() {
            Some((_, end)) if *end + 1 == c => *end = c,
            _ => runs.push((c, c)),
        }
    }
    runs.iter().map(|&(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") }).collect::<Vec<_>>().join(",")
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
fn helper(args: &[String]) -> Result<(), Said> {
    if !std::path::Path::new(HELPER).exists() {
        return Err("This needs a newer FerroOS: update it.".into());
    }
    let done = std::process::Command::new("sudo")
        .args(["-n", HELPER])
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("It couldn't be set: {e}"))?;
    if done.status.success() {
        return Ok(());
    }
    Err(refusal(&String::from_utf8_lossy(&done.stderr)))
}

/// What the helper's (or sudo's) complaint means, in the window's words.
fn refusal(why: &str) -> Said {
    let known = [
        ("part of the desktop", "The desktop itself has its own place already."),
        ("close it first", "Another program was unfrozen: close it first."),
        ("memory is free", "Not enough memory is free to keep that much."),
        ("stay everyone's", "Half of the cores at least stay everyone's."),
        ("speed can't be set", "This processor's speed can't be set."),
        ("next restart", "That works after the next restart."),
        ("password", "Only an administrator's account can set this."),
    ];
    if let Some((_, said)) = known.iter().find(|(part, _)| why.contains(part)) {
        return (*said).into();
    }
    // Anything else as it was said, so what's wrong can be seen.
    let line = |l: &str| l.trim().trim_start_matches("ferro-limit: ").chars().filter(|c| !c.is_control()).take(160).collect::<String>();
    match why.lines().map(line).rfind(|l| !l.is_empty() && l != "couldn't be set") {
        Some(reason) => format!("It couldn't be set: {reason}").into(),
        None => "It couldn't be set.".into(),
    }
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
    /// Show this page of the cores.
    Open(usize),
    Computer(Vec<bool>, Vec<bool>),
    Load(Option<u32>),
    Speed(usize),
}

const NOT_YOURS: &str = "That one belongs to the system or another account.";

/// Makes it so, for the program and everything it started; what to say.
pub fn apply(change: &Change) -> Said {
    let with = |first: &[&str], pid: u32| -> Result<(), Said> {
        let family = own_family(pid);
        if family.is_empty() {
            return Err(NOT_YOURS.into());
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
        Change::Cores(pid, cores) => set_cores(*pid, &cpus_of(cores, real_cores())).map(|()| "Cores set."),
        Change::KeepMemory(pid, mb) => with(&["keep", "memory", &or_none(*mb)], *pid).map(|()| kept(*mb)),
        Change::KeepCores(pid, n) => with(&["keep", "cores", &or_none(*n)], *pid).map(|()| kept(*n)),
        Change::Unfreeze(pid) => with(&["unfreeze"], *pid).map(|()| "Given memory: save your work, then close it."),
        Change::Choose(..) | Change::Open(_) => Ok(""),
        Change::Computer(programs, desktop) => {
            let cores = real_cores();
            helper(&["cores".into(), list_of(programs, cores), list_of(desktop, cores)]).map(|()| "Set for the whole computer.")
        }
        Change::Load(load) => helper(&["load".into(), load.map_or("none".into(), |l| l.to_string())]).map(|()| "Set for the whole computer."),
        Change::Speed(k) => helper(&["speed".into(), SPEEDS[*k].0.into()]).map(|()| "Set for the whole computer."),
    };
    done.map_or_else(|e| e, Into::into)
}

/// The cores a program may use, each thread of it and of what it started.
fn set_cores(pid: u32, cpus: &[usize]) -> Result<(), Said> {
    if cpus.is_empty() {
        return Err("It needs one core at least.".into());
    }
    let family = own_family(pid);
    if family.is_empty() {
        return Err(NOT_YOURS.into());
    }
    // A bit for each (libc's own cpu_set_t ends at 1024).
    let mut set = [0u64; MOST_CPUS / 64];
    for &c in cpus.iter().filter(|&&c| c < MOST_CPUS) {
        set[c / 64] |= 1 << (c % 64);
    }
    let (mut any, mut why) = (false, None);
    for p in family {
        for task in fs::read_dir(format!("/proc/{p}/task")).into_iter().flatten().flatten() {
            let Some(tid) = task.file_name().to_str().and_then(|t| t.parse::<i32>().ok()) else { continue };
            // SAFETY: `set` is as many bytes as said, which are only read.
            if unsafe { libc::sched_setaffinity(tid, std::mem::size_of_val(&set), set.as_ptr().cast()) } == 0 {
                any = true;
            } else {
                why = Some(std::io::Error::last_os_error());
            }
        }
    }
    match why {
        _ if any => Ok(()),
        // None of them is a core programs may use now.
        Some(e) if e.raw_os_error() == Some(libc::EINVAL) => Err("All programs are kept off that core: allow it for them first.".into()),
        Some(e) => Err(format!("It couldn't be set: {e}").into()),
        None => Err("It has ended.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_is_set() {
        assert_eq!(numbers("0-2,5\n"), [0, 1, 2, 5]);
        assert_eq!(numbers("0-99999999").len(), MOST_CPUS, "more than there are");
        assert!(numbers("").is_empty() && numbers("5-2").is_empty());
        assert_eq!(share_in("400000 100000\n", 16), Some(25));
        assert_eq!(share_in("max 100000", 16), None);
        assert_eq!(kept_in("2048 1500000 4\n"), Some((2048, 4)));
        assert_eq!(kept_in(""), None);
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
    fn whole_cores() {
        // Eight cores of two each, the second ones counted after the first.
        let amd = real_in("0-15", |c| Some(format!("{},{}", c % 8, c % 8 + 8)));
        assert_eq!(amd.len(), 8);
        assert_eq!(amd[7], [7, 15]);
        assert_eq!(on_cores("1-5,9-13", &amd), (0..8).map(|c| (1..6).contains(&c)).collect::<Vec<_>>());
        assert_eq!(list_of(&(0..8).map(|c| c == 7).collect::<Vec<_>>(), &amd), "7,15");
        assert_eq!(list_of(&[true; 8], &amd), "all");
        // Two of two, numbered side by side, and two of one.
        let mixed = real_in("0-5", |c| Some(if c < 4 { format!("{}-{}", c / 2 * 2, c / 2 * 2 + 1) } else { c.to_string() }));
        assert_eq!(mixed, [vec![0, 1], vec![2, 3], vec![4], vec![5]]);
        assert_eq!(cpus_of(&[false, true, false, true], &mixed), [2, 3, 5]);
        // Not said: each its own.
        assert_eq!(real_in("0-1", |_| None), [[0], [1]]);
    }

    #[test]
    fn a_thousand_cores() {
        let big = real_in("0-2047", |c| Some(format!("{},{}", c % 1024, c % 1024 + 1024)));
        assert_eq!(big.len(), 1024);
        let on: Vec<bool> = (0..1024).map(|c| c != 700).collect();
        assert_eq!(list_of(&on, &big), "0-699,701-1723,1725-2047");
        assert_eq!(on_cores(&list_of(&on, &big), &big), on);
    }

    #[test]
    fn this_ones_cores() {
        let cores = real_cores();
        let me = std::process::id();
        let now = of(me, cores).unwrap();
        assert_eq!(now.cores.len(), cores.len());
        assert!(now.cores.contains(&true));
        assert!(set_cores(me, &[]).is_err(), "none at all");
        assert_eq!(set_cores(1, &[0]), Err(NOT_YOURS.into()));
        assert!(set_cores(me, &[MOST_CPUS - 1]).unwrap_err().contains("kept off"), "a core it can't have");
    }

    #[test]
    fn says_why() {
        assert_eq!(refusal("sudo: a password is required\n"), "Only an administrator's account can set this.");
        assert_eq!(
            refusal("Failed to set unit properties: Unit x is masked.\nferro-limit: couldn't be set\n"),
            "It couldn't be set: Failed to set unit properties: Unit x is masked."
        );
        assert_eq!(refusal("ferro-limit: there's no such core\n"), "It couldn't be set: there's no such core");
        assert_eq!(refusal("ferro-limit: couldn't be set\n"), "It couldn't be set.");
    }
}
