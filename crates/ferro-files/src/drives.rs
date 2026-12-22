//! The drives "My Computer" shows: `C:` for the system, then one letter for
//! each real filesystem on a disk, USB stick, memory card or CD in the
//! machine, mounted so it opens like any folder.
//!
//! What's there comes from `lsblk`, which asks the kernel, so a drive is only
//! shown when it exists. Partitions that hold no files people use (EFI,
//! swap, Windows' reserved and recovery partitions, encrypted containers that
//! are still locked) and the medium FerroOS was started from are left out.

use ferro_gfx::icons::{self, Icon};
use ferro_path::DriveTable;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedDrive {
    pub letter: char,
    pub label: String,
    pub path: PathBuf,
    pub icon: Icon,
    /// A USB stick or memory card that can be formatted and renamed: its
    /// device (`/dev/sdb1`) and filesystem. Not the system's disk, nor a
    /// CD/DVD/Blu-ray, nor an encrypted drive, nor a network share.
    pub erasable: Option<Erasable>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Erasable {
    pub device: String,
    pub fstype: String,
}

/// Filesystems Format and Rename know: kept as they are when formatting.
pub const KNOWN_FS: [&str; 5] = ["vfat", "exfat", "ntfs", "ext4", "ext2"];

/// The longest name each filesystem holds (FAT's is 11 characters).
pub fn name_room(fstype: &str) -> usize {
    match fstype {
        "vfat" => 11,
        "exfat" => 15,
        "ntfs" => 32,
        _ => 16,
    }
}

/// Whether `name` will do as a drive's name: letters, digits, spaces, - and
/// _, as many as its filesystem holds (`ferro-drive` checks again).
pub fn check_drive_name(name: &str, fstype: &str) -> Result<(), String> {
    let room = name_room(fstype);
    if name.is_empty() {
        return Err("Type a name for the drive.".into());
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_')) {
        return Err("A drive's name can have letters, digits, spaces, - and _ only.".into());
    }
    if name.chars().count() > room {
        return Err(format!("That name is too long: this drive holds at most {room} characters."));
    }
    Ok(())
}

/// The name a drive has now (its filesystem's label), or nothing.
pub fn drive_label(device: &str) -> String {
    std::process::Command::new("lsblk")
        .args(["-n", "-d", "-o", "LABEL", device])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

/// The part of Format and Rename that needs root, `ferro-drive`, which
/// checks again that the drive is a USB stick or memory card and not the
/// system's: asked for through pkexec, so the administrator's password is
/// asked first. `what` is "format" or "label". Mounted again afterwards.
pub fn change_drive(what: &str, drive: &Erasable, name: &str) -> Result<(), String> {
    let out = std::process::Command::new("pkexec")
        .env("FERRO_ADMIN_FOR", if what == "format" { "Format a drive" } else { "Rename a drive" })
        .args(["/usr/local/sbin/ferro-drive", what, &drive.device, name])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't ask for the administrator's password: {e}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let why = said.lines().rev().find_map(|l| l.strip_prefix("ferro-drive: ")).map(str::to_owned);
        return Err(match why {
            Some(w) => format!("The drive wasn't changed: {w}."),
            None if out.status.code() == Some(127) => "The drive wasn't changed: the administrator's password wasn't given.".into(),
            None => "The drive wasn't changed.".into(),
        });
    }
    // Back where it's opened from, as when it was plugged in.
    let _ = std::process::Command::new("udisksctl").args(["mount", "--no-user-interaction", "-b", &drive.device]).output();
    Ok(())
}

/// A removable drive's partition (or whole stick) that may be formatted and
/// renamed: by its device name, a USB disk or memory card, not a disc.
fn erasable(blocks: &[Block], b: &Block, removable: bool) -> Option<Erasable> {
    let dev = b.name.strip_prefix("/dev/")?;
    let disk_like = |n: &str, p: &str| n.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric()));
    let named = disk_like(dev, "sd") || disk_like(dev, "mmcblk");
    let top = top_disk(blocks, b);
    (removable
        && named
        && matches!(b.kind.as_str(), "part" | "disk")
        && top.kind == "disk"
        && KNOWN_FS.contains(&b.fstype.as_str())
        && !system_disks(blocks).contains(&top.name))
    .then(|| Erasable { device: b.name.clone(), fstype: b.fstype.clone() })
}

/// One line of `lsblk -P`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Block {
    name: String,
    parent: String,
    kind: String,
    fstype: String,
    parttype: String,
    label: String,
    size: String,
    removable: bool,
    mountpoint: String,
}

const LSBLK_COLUMNS: &str = "NAME,PKNAME,TYPE,FSTYPE,PARTTYPE,LABEL,SIZE,RM,HOTPLUG,MOUNTPOINT";

/// Partition types that never hold people's files: EFI system, BIOS boot,
/// Microsoft reserved, Windows recovery, Linux swap.
const HIDDEN_PARTTYPES: [&str; 6] = [
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "21686148-6449-6e6f-744e-656564454649",
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
    "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
    "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
    "0xef",
];

/// Filesystems that aren't folders: swap, encrypted or RAID/LVM containers.
const NOT_FOLDERS: [&str; 7] = ["swap", "crypto_LUKS", "LVM2_member", "linux_raid_member", "BitLocker", "zfs_member", "squashfs"];

/// Where the system itself is mounted: already `C:`, or not for browsing.
fn is_system_mount(m: &str) -> bool {
    matches!(m, "/" | "/boot" | "/boot/efi" | "/efi" | "/usr" | "/var" | "/home" | "[SWAP]")
        || m.starts_with("/run/live")
        || m.starts_with("/lib/live")
        || m.starts_with("/opt/")
        || m.starts_with("/snap/")
}

/// `\x20`-style escapes lsblk uses inside its quoted values.
fn unescape(v: &str) -> String {
    let mut out = Vec::with_capacity(v.len());
    let b = v.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1] == b'x' && b[i + 2].is_ascii_hexdigit() && b[i + 3].is_ascii_hexdigit() {
            if let Ok(n) = u8::from_str_radix(&v[i + 2..i + 4], 16) {
                out.push(n);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_lsblk(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    for line in text.lines() {
        let mut b = Block::default();
        let mut rest = line.trim();
        while let Some(eq) = rest.find("=\"") {
            let key = rest[..eq].trim();
            let after = &rest[eq + 2..];
            let Some(end) = after.find('"') else { break };
            let value = unescape(&after[..end]);
            rest = &after[end + 1..];
            match key {
                "NAME" => b.name = value,
                "PKNAME" => b.parent = value,
                "TYPE" => b.kind = value,
                "FSTYPE" => b.fstype = value,
                "PARTTYPE" => b.parttype = value.to_ascii_lowercase(),
                "LABEL" => b.label = value,
                "SIZE" => b.size = value,
                "RM" | "HOTPLUG" => b.removable |= value == "1",
                "MOUNTPOINT" => b.mountpoint = value,
                _ => {}
            }
        }
        if !b.name.is_empty() {
            blocks.push(b);
        }
    }
    blocks
}

/// The disks (by name) that FerroOS itself runs from: the installation
/// medium in a live session, the system disk on an installed one. Their
/// other partitions (boot, EFI) are part of the system, not drives.
fn system_disks(blocks: &[Block]) -> Vec<String> {
    let mut disks = Vec::new();
    for b in blocks.iter().filter(|b| b.mountpoint.starts_with("/run/live") || matches!(b.mountpoint.as_str(), "/" | "/boot" | "/boot/efi")) {
        // Walk up through partitions and encryption to the disk itself.
        let mut cur = b;
        while let Some(p) = blocks.iter().find(|p| p.name == cur.parent) {
            cur = p;
        }
        if !disks.contains(&cur.name) {
            disks.push(cur.name.clone());
        }
    }
    disks
}

fn top_disk<'a>(blocks: &'a [Block], b: &'a Block) -> &'a Block {
    let mut cur = b;
    while let Some(p) = blocks.iter().find(|p| p.name == cur.parent) {
        cur = p;
    }
    cur
}

/// Which blocks are drives worth a letter, whether mounted yet or not.
fn candidates(blocks: &[Block]) -> Vec<&Block> {
    let system = system_disks(blocks);
    blocks
        .iter()
        .filter(|b| {
            // A file mounted as a drive (VeraCrypt's file containers, a disk
            // image): only once it's open, and not a program's own squashfs.
            if b.kind == "loop" {
                return !b.mountpoint.is_empty() && b.fstype != "squashfs" && !is_system_mount(&b.mountpoint);
            }
            if !matches!(b.kind.as_str(), "part" | "disk" | "crypt" | "rom" | "lvm") || b.name.contains("/zram") {
                return false;
            }
            if !b.mountpoint.is_empty() {
                return !is_system_mount(&b.mountpoint);
            }
            // Not mounted: only what we know is a filesystem people use.
            if b.fstype.is_empty() || NOT_FOLDERS.contains(&b.fstype.as_str()) || HIDDEN_PARTTYPES.contains(&b.parttype.as_str()) {
                return false;
            }
            // The system's own disk: its other partitions are boot and EFI.
            !system.contains(&top_disk(blocks, b).name)
        })
        .collect()
}

fn lsblk() -> Option<Vec<Block>> {
    let out = std::process::Command::new("lsblk").args(["-P", "-p", "-o", LSBLK_COLUMNS]).output().ok()?;
    out.status.success().then(|| parse_lsblk(&String::from_utf8_lossy(&out.stdout)))
}

fn label_for(b: &Block, removable: bool) -> String {
    let base = if b.kind == "rom" || matches!(b.fstype.as_str(), "iso9660" | "udf") {
        "CD-ROM Drive".to_owned()
    } else if !b.label.is_empty() {
        b.label.clone()
    } else if b.mountpoint.contains("veracrypt") {
        "VeraCrypt Volume".to_owned()
    } else if removable {
        "Removable Disk".to_owned()
    } else {
        "Local Disk".to_owned()
    };
    if b.size.is_empty() {
        base
    } else {
        format!("{base} {}", b.size)
    }
}

/// What's mounted under /media, /run/media or /mnt that lsblk didn't give
/// (network shares, and volumes it couldn't place: an encrypted one opened
/// by hand, a disk image), from the kernel's list of mounts (`mounts`, as
/// /proc/mounts has it), so only ones that really are mounted.
fn other_mounts(mounts: &str, known: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        let (Some(dev), Some(mnt), Some(fstype)) = (f.next(), f.next(), f.next()) else { continue };
        let mnt = unescape(&mnt.replace("\\040", " "));
        let shared = matches!(fstype, "cifs" | "smb3" | "nfs" | "nfs4" | "sshfs" | "fuse.sshfs" | "davfs" | "fuse.rclone");
        // A disk's or volume's (ntfs-3g and exFAT through FUSE are fuseblk).
        let volume = dev.starts_with("/dev/") && fstype != "squashfs";
        let path = PathBuf::from(&mnt);
        // VeraCrypt's volumes wherever they were mounted (it lets you choose).
        let veracrypt = dev.starts_with("/dev/mapper/veracrypt") && !is_system_mount(&mnt);
        let under = mnt.starts_with("/media/") || mnt.starts_with("/mnt/") || mnt.starts_with("/run/media/") || veracrypt;
        if (shared || volume) && under && !known.contains(&path) && !found.iter().any(|(_, p)| *p == path) {
            let fallback = if shared { "Network Drive" } else { "Local Disk" };
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(fallback).to_owned();
            found.push((name, path));
        }
    }
    found
}

/// The Shared Drive (ferro-shared), if it's there: folders shared between
/// the PCs paired with this one, from the kernel's list of mounts.
fn shared_drive(mounts: &str) -> Option<PathBuf> {
    mounts.lines().find_map(|line| {
        let mut f = line.split_whitespace();
        let (Some(dev), Some(mnt), Some(fstype)) = (f.next(), f.next(), f.next()) else { return None };
        // Mounted through fusermount3 it's "fuse.ferro-shared"; mounted
        // directly (as root) just "fuse", with its name as the source.
        let ours = fstype == "fuse.ferro-shared" || (dev == "ferro-shared" && fstype.starts_with("fuse"));
        ours.then(|| PathBuf::from(unescape(&mnt.replace("\\040", " "))))
    })
}

/// Where ferro-automount mounts phones (File transfer, over USB).
pub fn phones_root() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|run| PathBuf::from(run).join("Phones"))
}

/// The phones mounted under `root`, by name, from the kernel's list of
/// mounts (`mounts`, as /proc/mounts has it): only ones really mounted.
fn phone_mounts(mounts: &str, root: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        let (Some(_dev), Some(mnt), Some(fstype)) = (f.next(), f.next(), f.next()) else { continue };
        let path = PathBuf::from(unescape(&mnt.replace("\\040", " ")));
        if fstype.starts_with("fuse") && path.parent() == Some(root) {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("Phone").to_owned();
            found.push((name, path));
        }
    }
    found
}

/// Whether `path` is on a phone: what's there comes over USB a request at a
/// time, and a phone that stops answering leaves whoever asked waiting.
pub fn on_phone(path: &Path) -> bool {
    phones_root().is_some_and(|root| path.starts_with(root))
}

pub fn detect_drives() -> Vec<DetectedDrive> {
    let mut drives =
        vec![DetectedDrive { letter: 'C', label: "Local Disk".to_string(), path: PathBuf::from("/"), icon: icons::DRIVE, erasable: None }];
    let mut letters = (b'D'..=b'Z').map(char::from);

    let blocks = lsblk().unwrap_or_default();
    let mut known = Vec::new();
    for b in candidates(&blocks) {
        // One that couldn't be mounted (damaged, or a filesystem this
        // system can't read) would open as nothing; it isn't shown.
        if b.mountpoint.is_empty() {
            continue;
        }
        let Some(letter) = letters.next() else { break };
        let removable = b.removable || top_disk(&blocks, b).removable;
        let path = PathBuf::from(&b.mountpoint);
        known.push(path.clone());
        let erasable = erasable(&blocks, b, removable);
        drives.push(DetectedDrive { letter, label: label_for(b, removable), path, icon: icons::DRIVE, erasable });
    }
    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    for (label, path) in other_mounts(&mounts, &known) {
        let Some(letter) = letters.next() else { break };
        drives.push(DetectedDrive { letter, label, path, icon: icons::DRIVE, erasable: None });
    }
    if let Some(path) = shared_drive(&mounts) {
        if let Some(letter) = letters.next() {
            drives.push(DetectedDrive { letter, label: "Shared Drive".to_string(), path, icon: icons::NETWORK, erasable: None });
        }
    }
    if let Some(root) = phones_root() {
        for (label, path) in phone_mounts(&mounts, &root) {
            let Some(letter) = letters.next() else { break };
            drives.push(DetectedDrive { letter, label, path, icon: icons::PHONE, erasable: None });
        }
    }
    drives
}

/// Whether this is FerroOS Heavy: its os-release says so (quoted or not),
/// or, where a Debian update put Debian's own os-release back, its own
/// programs are there.
fn is_heavy() -> bool {
    let id = fs::read_to_string("/etc/os-release")
        .is_ok_and(|r| r.lines().any(|l| l.strip_prefix("ID=").is_some_and(|v| v.trim_matches('"') == "ferroos-heavy")));
    id || std::path::Path::new("/usr/local/lib/ferro-heavy/desktop-session").exists()
}

pub fn system_drives_with_detected() -> (DriveTable, Vec<DetectedDrive>) {
    let heavy = is_heavy();
    let mut table = if heavy { DriveTable::heavy() } else { DriveTable::default() };

    let detected = detect_drives();
    for d in &detected {
        if d.letter != 'C' {
            table.mount(d.letter, &d.path.to_string_lossy());
        }
    }

    (table, detected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn open_veracrypt_volumes_are_drives() {
        let text = r#"NAME="/dev/loop0" PKNAME="" TYPE="loop" FSTYPE="ext4" PARTTYPE="" LABEL="" SIZE="1G" RM="0" HOTPLUG="0" MOUNTPOINT="/media/veracrypt1"
NAME="/dev/loop1" PKNAME="" TYPE="loop" FSTYPE="squashfs" PARTTYPE="" LABEL="" SIZE="50M" RM="0" HOTPLUG="0" MOUNTPOINT="/snap/core/1"
NAME="/dev/loop2" PKNAME="" TYPE="loop" FSTYPE="" PARTTYPE="" LABEL="" SIZE="2G" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/mapper/veracrypt2" PKNAME="/dev/sdd1" TYPE="crypt" FSTYPE="ntfs" PARTTYPE="" LABEL="Backup" SIZE="1T" RM="0" HOTPLUG="0" MOUNTPOINT="/media/veracrypt2"
NAME="/dev/mapper/ferro-1" PKNAME="/dev/sda1" TYPE="crypt" FSTYPE="ext4" PARTTYPE="" LABEL="server" SIZE="1T" RM="0" HOTPLUG="0" MOUNTPOINT="/Drives/server""#;
        let blocks = parse_lsblk(text);
        let found: Vec<&str> = candidates(&blocks).iter().map(|b| b.mountpoint.as_str()).collect();
        assert_eq!(found, ["/media/veracrypt1", "/media/veracrypt2", "/Drives/server"]);
        assert_eq!(label_for(&blocks[0], false), "VeraCrypt Volume 1G");
        assert_eq!(label_for(&blocks[3], false), "Backup 1T");
    }

    #[test]
    fn the_shared_drive_is_a_drive() {
        let mounts = "ferro-shared /run/user/1000/Shared\\040Drive fuse.ferro-shared rw,nosuid,nodev,noexec 0 0\nproc /proc proc rw 0 0\n";
        assert_eq!(shared_drive(mounts), Some(PathBuf::from("/run/user/1000/Shared Drive")));
        assert_eq!(shared_drive("proc /proc proc rw 0 0\n"), None);
        assert_eq!(shared_drive("ferro-shared /x fuse rw,nosuid 0 0\n"), Some(PathBuf::from("/x")));
        assert_eq!(shared_drive("other /y fuse rw 0 0\n"), None);
    }

    #[test]
    fn phones_are_drives() {
        let mounts = "aft-mtp-mount /run/user/1000/Phones/Galaxy\\040A15 fuse.aft-mtp-mount rw,nosuid,nodev 0 0
portal /run/user/1000/doc fuse.portal rw 0 0
tmpfs /run/user/1000/Phones tmpfs rw 0 0
aft-mtp-mount /run/user/1001/Phones/Pixel fuse.aft-mtp-mount rw 0 0";
        let found = phone_mounts(mounts, Path::new("/run/user/1000/Phones"));
        assert_eq!(found, [("Galaxy A15".to_owned(), PathBuf::from("/run/user/1000/Phones/Galaxy A15"))]);
    }

    #[test]
    fn c_drive_is_always_present() {
        let drives = detect_drives();
        assert!(!drives.is_empty());
        assert_eq!(drives[0].letter, 'C');
        assert_eq!(drives[0].path, Path::new("/"));
    }

    #[test]
    fn system_drives_mounts_all_detected() {
        let (table, detected) = system_drives_with_detected();
        for d in detected {
            assert!(table.root(d.letter).is_some());
        }
    }

    /// A live session from a USB stick (sdb) on a laptop with Windows on
    /// its NVMe disk and a second data disk (sda), plus a phone card.
    const LIVE: &str = r#"NAME="/dev/loop0" PKNAME="" TYPE="loop" FSTYPE="squashfs" PARTTYPE="" LABEL="" SIZE="870M" RM="0" HOTPLUG="0" MOUNTPOINT="/run/live/rootfs/filesystem.squashfs"
NAME="/dev/sda" PKNAME="" TYPE="disk" FSTYPE="" PARTTYPE="" LABEL="" SIZE="1.8T" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/sda1" PKNAME="/dev/sda" TYPE="part" FSTYPE="ext4" PARTTYPE="0fc63daf-8483-4772-8e79-3d69d8477de4" LABEL="Data" SIZE="1.8T" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/sdb" PKNAME="" TYPE="disk" FSTYPE="iso9660" PARTTYPE="" LABEL="FERROHEAVY" SIZE="28.7G" RM="1" HOTPLUG="1" MOUNTPOINT=""
NAME="/dev/sdb1" PKNAME="/dev/sdb" TYPE="part" FSTYPE="iso9660" PARTTYPE="0x0" LABEL="FERROHEAVY" SIZE="875M" RM="1" HOTPLUG="1" MOUNTPOINT="/run/live/medium"
NAME="/dev/sdb2" PKNAME="/dev/sdb" TYPE="part" FSTYPE="vfat" PARTTYPE="0xef" LABEL="FERROHEAVY" SIZE="8M" RM="1" HOTPLUG="1" MOUNTPOINT=""
NAME="/dev/nvme0n1" PKNAME="" TYPE="disk" FSTYPE="" PARTTYPE="" LABEL="" SIZE="476.9G" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/nvme0n1p1" PKNAME="/dev/nvme0n1" TYPE="part" FSTYPE="vfat" PARTTYPE="c12a7328-f81f-11d2-ba4b-00a0c93ec93b" LABEL="SYSTEM" SIZE="100M" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/nvme0n1p2" PKNAME="/dev/nvme0n1" TYPE="part" FSTYPE="" PARTTYPE="e3c9e316-0b5c-4db8-817d-f92df00215ae" LABEL="" SIZE="16M" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/nvme0n1p3" PKNAME="/dev/nvme0n1" TYPE="part" FSTYPE="ntfs" PARTTYPE="ebd0a0a2-b9e5-4433-87c0-68b6b72699c7" LABEL="Windows\x20Disk" SIZE="475G" RM="0" HOTPLUG="0" MOUNTPOINT="/media/live/Windows Disk"
NAME="/dev/nvme0n1p4" PKNAME="/dev/nvme0n1" TYPE="part" FSTYPE="ntfs" PARTTYPE="de94bba4-06d1-4d40-a16a-bfd50179d6ac" LABEL="" SIZE="800M" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/mmcblk0" PKNAME="" TYPE="disk" FSTYPE="" PARTTYPE="" LABEL="" SIZE="59.5G" RM="1" HOTPLUG="1" MOUNTPOINT=""
NAME="/dev/mmcblk0p1" PKNAME="/dev/mmcblk0" TYPE="part" FSTYPE="exfat" PARTTYPE="0x7" LABEL="" SIZE="59.5G" RM="1" HOTPLUG="1" MOUNTPOINT=""
NAME="/dev/zram0" PKNAME="" TYPE="disk" FSTYPE="swap" PARTTYPE="" LABEL="" SIZE="4G" RM="0" HOTPLUG="0" MOUNTPOINT="[SWAP]""#;

    #[test]
    fn real_drives_only() {
        let blocks = parse_lsblk(LIVE);
        let names: Vec<&str> = candidates(&blocks).iter().map(|b| b.name.as_str()).collect();
        // The data disk, Windows, and the memory card; not the USB stick
        // FerroOS runs from, EFI, Microsoft reserved, recovery or swap.
        assert_eq!(names, ["/dev/sda1", "/dev/nvme0n1p3", "/dev/mmcblk0p1"]);
    }

    #[test]
    fn labels_say_what_it_is() {
        let blocks = parse_lsblk(LIVE);
        let win = blocks.iter().find(|b| b.name == "/dev/nvme0n1p3").unwrap();
        assert_eq!(win.mountpoint, "/media/live/Windows Disk");
        assert_eq!(label_for(win, false), "Windows Disk 475G");
        let card = blocks.iter().find(|b| b.name == "/dev/mmcblk0p1").unwrap();
        assert_eq!(label_for(card, top_disk(&blocks, card).removable), "Removable Disk 59.5G");
    }

    /// An installed, encrypted FerroOS: its boot and EFI partitions and the
    /// opened system volume are all C:, a USB stick is the one drive.
    #[test]
    fn installed_system_disk_is_c() {
        let text = r#"NAME="/dev/nvme0n1" PKNAME="" TYPE="disk" FSTYPE="" PARTTYPE="" LABEL="" SIZE="476.9G" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/nvme0n1p1" PKNAME="/dev/nvme0n1" TYPE="part" FSTYPE="vfat" PARTTYPE="c12a7328-f81f-11d2-ba4b-00a0c93ec93b" LABEL="" SIZE="512M" RM="0" HOTPLUG="0" MOUNTPOINT="/boot/efi"
NAME="/dev/nvme0n1p2" PKNAME="/dev/nvme0n1" TYPE="part" FSTYPE="ext4" PARTTYPE="0fc63daf-8483-4772-8e79-3d69d8477de4" LABEL="ferro-boot" SIZE="1G" RM="0" HOTPLUG="0" MOUNTPOINT="/boot"
NAME="/dev/nvme0n1p3" PKNAME="/dev/nvme0n1" TYPE="part" FSTYPE="crypto_LUKS" PARTTYPE="ca7d7ccb-63ed-4c53-861c-1742536059cc" LABEL="" SIZE="475.4G" RM="0" HOTPLUG="0" MOUNTPOINT=""
NAME="/dev/mapper/ferro-system" PKNAME="/dev/nvme0n1p3" TYPE="crypt" FSTYPE="ext4" PARTTYPE="" LABEL="ferro-system" SIZE="475.4G" RM="0" HOTPLUG="0" MOUNTPOINT="/"
NAME="/dev/sdc" PKNAME="" TYPE="disk" FSTYPE="" PARTTYPE="" LABEL="" SIZE="14.6G" RM="1" HOTPLUG="1" MOUNTPOINT=""
NAME="/dev/sdc1" PKNAME="/dev/sdc" TYPE="part" FSTYPE="vfat" PARTTYPE="0xc" LABEL="STICK" SIZE="14.6G" RM="1" HOTPLUG="1" MOUNTPOINT="/media/ana/STICK""#;
        let blocks = parse_lsblk(text);
        let names: Vec<&str> = candidates(&blocks).iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["/dev/sdc1"]);
    }

    /// Format and Rename: only a USB stick or memory card, never the
    /// system's disk, the stick FerroOS started from, a fixed disk, a disc
    /// or an encrypted drive.
    #[test]
    fn only_removable_drives_are_erasable() {
        let disc = "\nNAME=\"/dev/sr0\" PKNAME=\"\" TYPE=\"rom\" FSTYPE=\"udf\" PARTTYPE=\"\" LABEL=\"Jan\" SIZE=\"91G\" RM=\"1\" HOTPLUG=\"1\" MOUNTPOINT=\"/media/ana/Jan\"";
        let crypt = "\nNAME=\"/dev/sdd\" PKNAME=\"\" TYPE=\"disk\" FSTYPE=\"crypto_LUKS\" PARTTYPE=\"\" LABEL=\"\" SIZE=\"1T\" RM=\"0\" HOTPLUG=\"1\" MOUNTPOINT=\"\"\nNAME=\"/dev/mapper/luks-1\" PKNAME=\"/dev/sdd\" TYPE=\"crypt\" FSTYPE=\"ext4\" PARTTYPE=\"\" LABEL=\"Safe\" SIZE=\"1T\" RM=\"0\" HOTPLUG=\"0\" MOUNTPOINT=\"/media/ana/Safe\"";
        let blocks = parse_lsblk(&format!("{LIVE}{disc}{crypt}"));
        let erasable_ones: Vec<&str> = blocks
            .iter()
            .filter(|b| erasable(&blocks, b, b.removable || top_disk(&blocks, b).removable).is_some())
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(erasable_ones, ["/dev/mmcblk0p1"]);
        let card = blocks.iter().find(|b| b.name == "/dev/mmcblk0p1").unwrap();
        assert_eq!(erasable(&blocks, card, true).unwrap(), Erasable { device: "/dev/mmcblk0p1".into(), fstype: "exfat".into() });
    }

    #[test]
    fn drive_names() {
        assert!(check_drive_name("MY STICK", "vfat").is_ok());
        assert!(check_drive_name("MY STICK 2024", "vfat").is_err(), "FAT holds 11");
        assert!(check_drive_name("MY STICK 2024", "exfat").is_ok());
        assert!(check_drive_name("", "exfat").is_err());
        assert!(check_drive_name("a/b", "ext4").is_err());
        assert!(check_drive_name("$(x)", "ext4").is_err());
    }

    #[test]
    fn unescapes_lsblk_values() {
        assert_eq!(unescape(r"My\x20Files"), "My Files");
        assert_eq!(unescape(r"plain"), "plain");
        assert_eq!(unescape(r"end\x2"), r"end\x2");
        assert_eq!(unescape("\\xé!"), "\\xé!");
    }

    #[test]
    fn volumes_lsblk_missed_are_drives() {
        let mounts = "/dev/mapper/ver /media/a/ver ext3 rw,nosuid,nodev 0 0\n\
/dev/sdc1 /media/a/USB\\040STICK fuseblk rw 0 0\n\
/dev/sdd1 /media/a/Known ext4 rw 0 0\n\
/dev/loop3 /snap/core/1 squashfs ro 0 0\n\
/dev/loop4 /mnt/app squashfs ro 0 0\n\
//nas/films /mnt/films cifs rw 0 0\n\
/dev/mapper/ferro-system / ext4 rw 0 0\n\
tmpfs /media/a/ram tmpfs rw 0 0\n\
/dev/mapper/veracrypt3 /home/a/Secret ext4 rw 0 0\n\
veracrypt /tmp/.veracrypt_aux_mnt3 fuse.veracrypt rw 0 0\n";
        let found = other_mounts(mounts, &[PathBuf::from("/media/a/Known")]);
        let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["ver", "USB STICK", "films", "Secret"]);
    }
}
