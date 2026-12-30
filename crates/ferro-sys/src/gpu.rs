//! What each graphics card is doing: its load, memory and temperature.
//!
//! AMD's driver says all of it in /sys, its load as it is at that instant (0
//! or 99, seldom between), so that's asked often and averaged. Intel's says how long the card slept,
//! which gives its load. NVIDIA's own driver says it through nvidia-smi, kept
//! running only while someone looks. nouveau (the free NVIDIA driver) has no
//! load to give, only the temperature. A card that's switched itself off is
//! left alone: asking it anything would switch it on.

use std::fs;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// One card, as it was at the last look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub driver: String,
    /// 0 to 100; None where the driver doesn't say.
    pub load: Option<f32>,
    /// Its own memory, used and total, in KB.
    pub mem: Option<(u64, u64)>,
    /// The computer's memory it uses besides, in KB.
    pub shared_kb: Option<u64>,
    /// In degrees C.
    pub temp: Option<i32>,
    /// It has switched itself off until something needs it.
    pub asleep: bool,
}

struct Card {
    /// /sys/class/drm/card0
    dir: PathBuf,
    /// 0000:03:00.0
    address: String,
    name: String,
    /// When Intel's card was last asked, and how long it had slept by then.
    slept: Option<(Instant, u64)>,
}

/// Looks at the cards. Dropping it ends what it started.
#[derive(Default)]
pub struct Gpus {
    cards: Vec<Card>,
    smi: Option<Smi>,
    busy: Option<Busy>,
}

/// AMD's cards, asked 20 times a second how busy they are.
struct Busy {
    on: Arc<AtomicBool>,
    /// For each card: what it said added up, and how many times it did.
    seen: Arc<Mutex<Vec<(f32, u32)>>>,
}

impl Busy {
    fn start(cards: &[Card]) -> Self {
        let devices: Vec<PathBuf> = cards.iter().map(|c| c.dir.join("device")).collect();
        let on = Arc::new(AtomicBool::new(true));
        let seen = Arc::new(Mutex::new(vec![(0.0, 0); cards.len()]));
        let (go, into) = (Arc::clone(&on), Arc::clone(&seen));
        std::thread::spawn(move || {
            while go.load(Ordering::Relaxed) {
                for (i, device) in devices.iter().enumerate() {
                    if let Some(p) = (!asleep(device)).then(|| busy(device)).flatten() {
                        let mut all = into.lock().unwrap();
                        all[i].0 += p;
                        all[i].1 += 1;
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        Self { on, seen }
    }

    /// The average since this was last asked.
    fn take(&self, card: usize) -> Option<f32> {
        let (sum, n) = std::mem::take(&mut self.seen.lock().unwrap()[card]);
        (n > 0).then_some(sum / n as f32)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.on.store(false, Ordering::Relaxed);
    }
}

fn busy(device: &Path) -> Option<f32> {
    number(device.join("gpu_busy_percent")).map(|p| p.min(100) as f32)
}

fn asleep(device: &Path) -> bool {
    text(device.join("power/runtime_status")).is_some_and(|s| s.starts_with("suspend"))
}

/// nvidia-smi, saying once a second what each card does.
struct Smi {
    child: Child,
    said: Arc<Mutex<Vec<(String, Gpu)>>>,
}

impl Drop for Smi {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text(path: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(path).ok().map(|t| t.trim().to_owned())
}

fn number(path: impl AsRef<Path>) -> Option<u64> {
    text(path)?.parse().ok()
}

impl Gpus {
    /// The cards here, in the order they sit in the computer.
    pub fn find() -> Self {
        Self::find_in(Path::new("/sys/class/drm"), Path::new("/usr/share/misc/pci.ids"))
    }

    fn find_in(drm: &Path, ids: &Path) -> Self {
        let ids = fs::read(ids).unwrap_or_default();
        let mut cards: Vec<Card> = fs::read_dir(drm)
            .into_iter()
            .flatten()
            .flatten()
            // card0, not its outputs (card0-HDMI-A-1).
            .filter(|e| e.file_name().to_str().and_then(|n| n.strip_prefix("card")).is_some_and(|n| n.parse::<u32>().is_ok()))
            .filter_map(|e| {
                let dir = e.path();
                let address = fs::canonicalize(dir.join("device")).ok()?.file_name()?.to_str()?.to_owned();
                let hex = |f: &str| u32::from_str_radix(text(dir.join("device").join(f))?.trim_start_matches("0x"), 16).ok();
                let (vendor, device) = (hex("vendor")?, hex("device")?);
                // A virtual machine's made-up card has nothing to tell.
                Some(Card { address, name: name(&ids, vendor, device)?, slept: None, dir })
            })
            .collect();
        cards.sort_by(|a, b| a.address.cmp(&b.address));
        Self { cards, smi: None, busy: None }
    }

    /// Each card now. Intel's load needs two looks.
    pub fn read(&mut self) -> Vec<Gpu> {
        let mut now: Vec<Gpu> = self.cards.iter_mut().map(Card::read).collect();
        if now.iter().any(|g| g.driver == "amdgpu") {
            let busy = self.busy.get_or_insert_with(|| Busy::start(&self.cards));
            for (i, g) in now.iter_mut().enumerate() {
                let average = busy.take(i);
                if !g.asleep {
                    g.load = average.or(g.load);
                }
            }
        }
        // A card that sleeps would be woken by nvidia-smi: wait until all of
        // NVIDIA's are awake for something else.
        let mut nvidia = now.iter().filter(|g| g.driver == "nvidia").peekable();
        if nvidia.peek().is_none() || nvidia.any(|g| g.asleep) {
            self.smi = None;
            return now;
        }
        if self.smi.is_none() {
            self.smi = Smi::start();
        }
        let said = self.smi.as_ref().map(|s| s.said.lock().unwrap().clone()).unwrap_or_default();
        now.into_iter()
            .zip(&self.cards)
            .map(|(g, card)| match said.iter().find(|(address, _)| *address == card.address) {
                Some((_, s)) if g.driver == "nvidia" => Gpu { load: s.load, mem: s.mem, temp: s.temp, ..g },
                _ => g,
            })
            .collect()
    }

    /// Nobody is looking for now.
    pub fn rest(&mut self) {
        self.smi = None;
        self.busy = None;
        for card in &mut self.cards {
            card.slept = None;
        }
    }
}

impl Card {
    fn read(&mut self) -> Gpu {
        let device = self.dir.join("device");
        let driver = fs::read_link(device.join("driver")).ok().and_then(|p| Some(p.file_name()?.to_str()?.to_owned())).unwrap_or_default();
        let mut g = Gpu { name: self.name.clone(), driver, ..Gpu::default() };
        if asleep(&device) {
            self.slept = None;
            return Gpu { load: Some(0.0), asleep: true, ..g };
        }
        let kb = |f: &str| number(device.join(f)).map(|b| b / 1024);
        g.load = busy(&device).or_else(|| self.awake());
        g.mem = kb("mem_info_vram_used").zip(kb("mem_info_vram_total"));
        g.shared_kb = kb("mem_info_gtt_used");
        g.temp = fs::read_dir(device.join("hwmon"))
            .ok()
            .and_then(|mut d| d.find_map(|h| text(h.ok()?.path().join("temp1_input"))?.parse::<i32>().ok()))
            .map(|t| t / 1000);
        g
    }

    /// The part of the time since the last look that Intel's card was awake.
    fn awake(&mut self) -> Option<f32> {
        let slept = if number(self.dir.join("gt/gt0/rc6_enable")).is_some_and(|on| on & 1 == 1) {
            number(self.dir.join("gt/gt0/rc6_residency_ms"))
        } else {
            number(self.dir.join("device/tile0/gt0/gtidle/idle_residency_ms"))
        }?;
        let (now, before) = (Instant::now(), self.slept);
        self.slept = Some((now, slept));
        let (then, slept_then) = before?;
        awake(now.duration_since(then).as_millis() as u64, slept_then, slept)
    }
}

fn awake(ms: u64, slept_then: u64, slept: u64) -> Option<f32> {
    // Too short to tell, or its count began again.
    if ms < 100 || slept < slept_then {
        return None;
    }
    Some((100.0 - (slept - slept_then) as f32 * 100.0 / ms as f32).clamp(0.0, 100.0))
}

impl Smi {
    fn start() -> Option<Self> {
        let mut child = Command::new("/usr/bin/nvidia-smi")
            .args(["--query-gpu=pci.bus_id,utilization.gpu,memory.used,memory.total,temperature.gpu", "--format=csv,noheader,nounits", "--loop=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let out = child.stdout.take()?;
        let said = Arc::new(Mutex::new(Vec::new()));
        let into = Arc::clone(&said);
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if let Some((address, gpu)) = parse_smi(&line) {
                    let mut all = into.lock().unwrap();
                    all.retain(|(a, _)| *a != address);
                    all.push((address, gpu));
                }
            }
            // It ended: what it said last isn't now.
            into.lock().unwrap().clear();
        });
        Some(Self { child, said })
    }
}

/// `00000000:03:00.0, 37, 812, 6144, 54`; what a card can't tell is `[N/A]`.
fn parse_smi(line: &str) -> Option<(String, Gpu)> {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    let [address, load, used, total, temp] = f[..] else { return None };
    // /sys writes the first number with four digits, not eight.
    let (domain, rest) = address.split_once(':')?;
    let address = format!("{:04x}:{}", u32::from_str_radix(domain, 16).ok()?, rest.to_lowercase());
    let mb = |t: &str| t.parse::<u64>().ok().map(|m| m * 1024);
    Some((address, Gpu { load: load.parse().ok(), mem: mb(used).zip(mb(total)), temp: temp.parse().ok(), ..Gpu::default() }))
}

/// What people call the card, from the system's list of names. None for
/// makers other than these three.
fn name(ids: &[u8], vendor: u32, device: u32) -> Option<String> {
    let maker = match vendor {
        0x10de => "NVIDIA",
        0x1002 => "AMD",
        0x8086 => "Intel",
        _ => return None,
    };
    let (vendor, device) = (format!("{vendor:04x}  "), format!("\t{device:04x}  "));
    let ids = String::from_utf8_lossy(ids);
    let model = ids
        .lines()
        .skip_while(|l| !l.starts_with(&vendor))
        .skip(1)
        .take_while(|l| l.starts_with('\t') || l.starts_with('#'))
        .find_map(|l| l.strip_prefix(&device))
        // "TU116 [GeForce GTX 1660]": what's in the brackets.
        .map(|n| n.rsplit_once('[').map_or(n, |(_, n)| n.trim_end_matches(']')))
        .unwrap_or("graphics card");
    Some(format!("{maker} {model}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: &str = "# names\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t164e  Raphael\n\t\t1043 8877  A board\n10de  NVIDIA Corporation\n\t164e  Not this one\n\t2184  TU116 [GeForce GTX 1660]\n8086  Intel Corporation\n";

    #[test]
    fn names() {
        let n = |v, d| name(IDS.as_bytes(), v, d).unwrap();
        assert_eq!(n(0x10de, 0x2184), "NVIDIA GeForce GTX 1660");
        assert_eq!(n(0x1002, 0x164e), "AMD Raphael");
        assert_eq!(n(0x8086, 0x164e), "Intel graphics card");
        assert_eq!(name(IDS.as_bytes(), 0x1af4, 0x1050), None);
    }

    #[test]
    fn nvidia_says() {
        let (address, g) = parse_smi("00000000:0A:00.0, 37, 812, 6144, 54").unwrap();
        assert_eq!((address.as_str(), g.load, g.mem, g.temp), ("0000:0a:00.0", Some(37.0), Some((812 << 10, 6144 << 10)), Some(54)));
        let (_, g) = parse_smi("00000000:03:00.0, [N/A], [N/A], 6144, 40").unwrap();
        assert_eq!((g.load, g.mem, g.temp), (None, None, Some(40)));
        assert_eq!(parse_smi("NVIDIA-SMI has failed because it couldn't communicate"), None);
    }

    #[test]
    fn intel_awake() {
        assert_eq!(awake(1000, 5000, 5750), Some(25.0));
        assert_eq!(awake(1000, 5000, 6010), Some(0.0));
        assert_eq!(awake(1000, 5000, 20), None);
        assert_eq!(awake(0, 5000, 5000), None);
    }

    #[cfg(unix)]
    #[test]
    fn reads_cards() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("ferro-gpu-{}", std::process::id()));
        let put = |path: String, what: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, what).unwrap();
        };
        for (card, address, ids, driver) in
            [("card0", "0000:0a:00.0", ("0x1002", "0x164e"), "amdgpu"), ("card1", "0000:03:00.0", ("0x10de", "0x2184"), "nouveau")]
        {
            put(format!("pci/{address}/vendor"), ids.0);
            put(format!("pci/{address}/device"), ids.1);
            put(format!("pci/{address}/hwmon/hwmon3/temp1_input"), "35000\n");
            put(format!("drivers/{driver}/bind"), "");
            fs::create_dir_all(root.join("drm").join(card)).unwrap();
            fs::create_dir_all(root.join("drm").join(format!("{card}-HDMI-A-1"))).unwrap();
            symlink(root.join("pci").join(address), root.join("drm").join(card).join("device")).unwrap();
            symlink(root.join("drivers").join(driver), root.join("pci").join(address).join("driver")).unwrap();
        }
        for (f, what) in
            [("gpu_busy_percent", "42\n"), ("mem_info_vram_used", "1048576"), ("mem_info_vram_total", "4194304"), ("mem_info_gtt_used", "2048")]
        {
            put(format!("pci/0000:0a:00.0/{f}"), what);
        }
        put("ids".into(), IDS);
        let mut gpus = Gpus::find_in(&root.join("drm"), &root.join("ids"));
        let all = gpus.read();
        assert_eq!(all.len(), 2);
        // The order they sit in, and nouveau has no load to give.
        assert_eq!((all[0].name.as_str(), all[0].load, all[0].mem, all[0].temp), ("NVIDIA GeForce GTX 1660", None, None, Some(35)));
        assert_eq!((all[1].driver.as_str(), all[1].load, all[1].mem, all[1].shared_kb), ("amdgpu", Some(42.0), Some((1024, 4096)), Some(2)));
        // From then on its load is the average of many looks.
        let average = |gpus: &Gpus| {
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(20));
                if let Some(p) = gpus.busy.as_ref().unwrap().take(1) {
                    return p;
                }
            }
            panic!("never looked")
        };
        assert_eq!(average(&gpus), 42.0);
        // Switched off, it isn't asked anything.
        put("pci/0000:0a:00.0/power/runtime_status".into(), "suspended\n");
        let off = &gpus.read()[1];
        assert!(off.asleep && off.temp.is_none() && off.mem.is_none());
        fs::remove_dir_all(&root).unwrap();
    }
}
