//! `cargo xtask kernel-build`: compiles the FerroOS kernel without WSL or a
//! Linux host, inside a throwaway QEMU VM. The VM boots Debian's network
//! installer and installs a minimal Debian into its RAM (tools/vm/init.sh);
//! the source and build live there too, and only the result comes back, as a
//! tar stream on a small raw disk image. Uses WHPX acceleration on Windows
//! when available, otherwise QEMU's software CPU (much slower).

use crate::debian::{self, Installer};
use crate::{build_dir, cache_dir, check, layer_image, programs_dir, qemu_binary, write_package, Cpio};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

/// Kernel series to build (the release itself is pinned below).
const SERIES: &str = "6.18";
/// Drivers the build VMs need from the installer's kernel: network and disks.
const BUILDER_MODULES: [&str; 3] = ["virtio_net", "virtio_blk", "squashfs"];
/// The build VMs' memory in MB. Debian, its compilers and the build all
/// live in RAM.
const BUILDER_RAM: &str = "4608";

pub fn kernel_build() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let hw = std::env::var("FERRO_KERNEL_HW").is_ok_and(|v| v == "1");

    let (version, sha) = kernel_release();
    println!("xtask: building linux-{version}{}", if hw { " with hardware drivers" } else { "" });

    let inst = debian::installer(&cache);

    let root = crate::root();
    let script = fs::read_to_string(root.join("tools/kernel/builder-init.sh"))
        .expect("read builder-init.sh")
        .replace("@VERSION@", &version)
        .replace("@SHA256@", &sha)
        .replace("@HW@", if hw { "1" } else { "0" });
    let extra: Vec<(String, Vec<u8>)> = ["ferro.config", "ferro-hw.config"]
        .iter()
        .map(|name| {
            let text = fs::read_to_string(root.join("tools/kernel").join(name)).expect("read config fragment");
            (format!("builder/{name}"), text.replace('\r', "").into_bytes())
        })
        .collect();
    let initrd = vm_initrd(&inst, "kernel-vm", &script, "95%", &extra);

    let out_img = cache.join("kernel-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(256 << 20).expect("size result disk"); // sparse on NTFS/ext4
    drop(f);

    run_builder(&inst, &initrd, &out_img, &[]);
    unpack_result(&out_img);
    let _ = fs::remove_file(&out_img);
    let _ = fs::remove_file(&initrd);
}

/// The kernel release FerroOS is built from, and its SHA-256, both pinned
/// here and reviewed with each bump: a checksum fetched from the same
/// server as the tarball would vouch for nothing. To move to a newer
/// release, take its hash from kernel.org's PGP-signed sha256sums.asc
/// (check the signature) and update both; or, for one build, set
/// FERRO_KERNEL_VERSION and FERRO_KERNEL_SHA256 together.
const KERNEL_VERSION: &str = "6.18.58";
const KERNEL_SHA256: &str = "069b19f9032c4dac8149ae4b6520c35debca0f42a9f6d52ee55ba6ca9b818013";

fn kernel_release() -> (String, String) {
    match (std::env::var("FERRO_KERNEL_VERSION"), std::env::var("FERRO_KERNEL_SHA256")) {
        (Ok(v), Ok(sha)) => (v, sha),
        (Err(_), Err(_)) => {
            debug_assert!(KERNEL_VERSION.starts_with(&format!("{SERIES}.")));
            (KERNEL_VERSION.into(), KERNEL_SHA256.into())
        }
        _ => {
            eprintln!("xtask: set FERRO_KERNEL_VERSION and FERRO_KERNEL_SHA256 together (the hash from kernel.org's signed sha256sums.asc)");
            exit(1)
        }
    }
}

pub(crate) fn curl_text(url: &str) -> String {
    let out = Command::new("curl").args(["-fsSL", url]).output().expect("run curl");
    if !out.status.success() {
        eprintln!("xtask: download failed: {url}");
        exit(1);
    }
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run_builder(inst: &Installer, initrd: &Path, out_img: &Path, extra_disks: &[&Path]) {
    run_builder_with(inst, initrd, out_img, extra_disks, &[]);
}

/// run_builder, with more QEMU arguments (such as devices to plug in).
fn run_builder_with(inst: &Installer, initrd: &Path, out_img: &Path, extra_disks: &[&Path], qemu: &[&str]) {
    // At most 4 unless FERRO_VM_CPUS says otherwise: the build PC powers off
    // under a sustained load of more than about 5 cores.
    let most = std::env::var("FERRO_VM_CPUS").ok().and_then(|v| v.parse().ok()).unwrap_or(4usize);
    let cpus = std::thread::available_parallelism().map_or(2, |n| n.get()).min(most).max(1);
    let accel = if cfg!(windows) { "whpx" } else { "kvm" };
    println!("xtask: starting builder VM ({cpus} CPUs, {BUILDER_RAM} MB RAM, accel {accel}, fallback tcg)");
    let mut cmd = Command::new(qemu_binary());
    cmd.args(["-accel", accel, "-accel", "tcg", "-smp", &cpus.to_string(), "-m", BUILDER_RAM])
        .args(["-display", "none", "-no-reboot", "-serial", "stdio"])
        .arg("-kernel")
        .arg(&inst.linux)
        .arg("-initrd")
        .arg(initrd)
        .args(["-append", "console=ttyS0 quiet no_timer_check"])
        .args(["-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0"])
        .arg("-drive")
        .arg(format!("file={},format=raw,if=virtio", out_img.display()));
    for d in extra_disks {
        cmd.arg("-drive").arg(format!("file={},format=raw,if=virtio", d.display()));
    }
    cmd.args(qemu);
    check(&mut cmd);
}

/// A build VM's initramfs: the installer's own initrd, followed by a second
/// archive the kernel unpacks over it. That one replaces /init with
/// tools/vm/init.sh, and adds `script` as the VM's job (/builder/run.sh), the
/// drivers and debootstrap, and `extra` files. `tmpfs` sizes the RAM disk
/// Debian is installed into.
fn vm_initrd(inst: &Installer, name: &str, script: &str, tmpfs: &str, extra: &[(String, Vec<u8>)]) -> PathBuf {
    let cache = cache_dir().join("builder");
    let init = fs::read_to_string(crate::root().join("tools/vm/init.sh"))
        .expect("read tools/vm/init.sh")
        .replace('\r', "")
        .replace("@SUITE@", debian::SUITE)
        .replace("@TMPFS@", tmpfs);
    let mut cpio = Cpio::default();
    let mut dirs = std::collections::BTreeSet::new();
    let mut parents = |cpio: &mut Cpio, path: &str| {
        let mut acc = String::new();
        for part in path.split('/').collect::<Vec<_>>().split_last().map_or(&[][..], |(_, d)| d) {
            acc = if acc.is_empty() { (*part).to_owned() } else { format!("{acc}/{part}") };
            if dirs.insert(acc.clone()) {
                cpio.dir(&acc);
            }
        }
    };
    parents(&mut cpio, "dev/console");
    cpio.chardev("dev/console", 5, 1, 0o600);
    cpio.file("init", init.as_bytes(), 0o755);
    parents(&mut cpio, "builder/modules/order");
    cpio.file("builder/run.sh", script.replace('\r', "").as_bytes(), 0o755);
    let mut order = String::new();
    let screen: &[&str] = if name == "screen-vm" { &["bochs"] } else { &[] };
    for m in inst.modules(&[&BUILDER_MODULES, screen].concat()) {
        cpio.file(&format!("builder/modules/{}.ko", m.name), &m.data, 0o644);
        order.push_str(&format!("{}\n", m.name));
    }
    cpio.file("builder/modules/order", order.as_bytes(), 0o644);
    // debootstrap installs Debian; bootstrap-base has the helper it uses
    // where there's no perl.
    for package in ["debootstrap-udeb", "bootstrap-base"] {
        for f in debian::udeb(&cache, package) {
            if !f.path.contains("debootstrap") {
                continue;
            }
            parents(&mut cpio, &f.path);
            match &f.link {
                Some(target) => cpio.symlink(&f.path, target),
                None => cpio.file(&f.path, &f.data, f.mode),
            }
        }
    }
    for (path, data) in extra {
        parents(&mut cpio, path);
        cpio.file(path, data, 0o644);
    }
    let mut image = fs::read(&inst.initrd).expect("read installer initrd");
    // The kernel only looks for the next archive at a multiple of 4 bytes.
    image.resize(image.len().next_multiple_of(4), 0);
    image.extend_from_slice(&cpio.finish());
    let initrd = cache.join(format!("{name}.cpio"));
    fs::write(&initrd, image).expect("write VM initramfs");
    initrd
}

/// `cargo xtask tor-build`: builds Arti (Tor in Rust) as one static binary
/// in a throwaway VM, into build/programs/arti. It goes on the programs disk,
/// not into the RAM-backed root, so Tor costs no RAM while it's off.
pub fn tor_build() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/tor/builder-tor.sh")).expect("read builder-tor.sh");
    // Bigger than the VM's RAM: the scratch disk backs it as swap.
    let initrd = vm_initrd(&inst, "tor-vm", &script, "14G", &[]);
    let out_img = cache.join("tor-out.img");
    let scratch = cache.join("scratch.img");
    for (img, size) in [(&out_img, 128u64 << 20), (&scratch, 12u64 << 30)] {
        let f = fs::File::create(img).expect("create VM disk");
        f.set_len(size).expect("size VM disk"); // sparse
    }
    run_builder(&inst, &initrd, &out_img, &[&scratch]);
    let _ = fs::remove_file(&scratch);
    let _ = fs::remove_file(&initrd);

    let dest = programs_dir();
    fs::create_dir_all(&dest).unwrap();
    let mut archive = tar::Archive::new(fs::File::open(&out_img).unwrap());
    let mut found = false;
    for entry in archive.entries().expect("read result").flatten() {
        let mut entry = entry;
        let name = entry.path().map(|p| p.to_string_lossy().trim_start_matches("./").to_owned()).unwrap_or_default();
        if name == "arti" || name == "arti.version" {
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            fs::write(dest.join(&name), &data).unwrap();
            found |= name == "arti";
        }
    }
    let _ = fs::remove_file(&out_img);
    if !found {
        eprintln!("xtask: the Tor build VM produced no binary; see its log above");
        exit(1);
    }
    let version = fs::read_to_string(dest.join("arti.version")).unwrap_or_default();
    println!(
        "xtask: Tor service ready: build/programs/arti ({} KB, {}). Rebuild with `cargo xtask initramfs` to include it.",
        fs::metadata(dest.join("arti")).unwrap().len() / 1024,
        version.trim()
    );
}

/// `cargo xtask debian-build`: builds the Debian layer in a throwaway VM,
/// into build/programs/debian.img: a compressed, read-only image of a minimal
/// Debian's /usr. FerroOS mounts it so programs built for ordinary Linux
/// (glibc) run; it rides on the ISO, so installing needs no network.
pub fn debian_build() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let inst = debian::installer(&cache);
    let script =
        fs::read_to_string(crate::root().join("tools/debian/builder-debian.sh")).expect("read builder-debian.sh").replace("@SUITE@", debian::SUITE);
    let initrd = vm_initrd(&inst, "debian-vm", &script, "95%", &[]);
    let out_img = cache.join("debian-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(512 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);

    let dest = programs_dir();
    fs::create_dir_all(&dest).unwrap();
    let mut archive = tar::Archive::new(fs::File::open(&out_img).unwrap());
    let mut found = false;
    for entry in archive.entries().expect("read result").flatten() {
        let mut entry = entry;
        let name = entry.path().map(|p| p.to_string_lossy().trim_start_matches("./").to_owned()).unwrap_or_default();
        if name == "debian.img" || name == "debian.version" || name == "debian.verity" {
            io::copy(&mut entry, &mut fs::File::create(dest.join(&name)).unwrap()).expect("write Debian layer");
            found |= name == "debian.img";
        }
    }
    let _ = fs::remove_file(&out_img);
    if !found {
        eprintln!("xtask: the Debian build VM produced no image; see its log above");
        exit(1);
    }
    let version = fs::read_to_string(dest.join("debian.version")).unwrap_or_default();
    println!(
        "xtask: Debian layer ready: build/programs/debian.img ({} MB, Debian {}). Rebuild with `cargo xtask initramfs` to include it.",
        fs::metadata(layer_image()).unwrap().len() >> 20,
        version.trim()
    );
}

/// What every FerroOS kernel command line has. The *hash_entries keep the
/// kernel's lookup tables at desktop sizes instead of growing them with RAM.
const CMDLINE: &str =
    "quiet loglevel=3 console=ttyS0 init_on_alloc=1 init_on_free=1 dhash_entries=32768 ihash_entries=16384 thash_entries=4096 uhash_entries=512";

/// The files a machine starts FerroOS from, Secure Boot on or off.
struct BootFiles {
    /// Debian's shim, signed by Microsoft: what firmware starts.
    shim: Vec<u8>,
    /// shim's key manager, for approving this build's key.
    key_manager: Vec<u8>,
    /// Kernel + FerroOS + command line in one signed file, for installed disks.
    installed: Vec<u8>,
    /// The same for the installation medium (a live session).
    live: Vec<u8>,
    /// This build's key, as the key manager reads it.
    certificate: Vec<u8>,
}

/// Signs `kernel` and `initramfs` in a throwaway VM (tools/boot). The key
/// is made on the first run and kept in build/secureboot: whoever has it
/// can sign things your machine will start, so it stays on this computer.
fn boot_files(inst: &Installer, kernel: &[u8], initramfs: &[u8]) -> BootFiles {
    let cache = cache_dir().join("builder");
    let keys = build_dir().join("secureboot");
    fs::create_dir_all(&keys).expect("create build/secureboot");
    // A root prompt on the serial port, for test images only.
    let rescue = if std::env::var("FERRO_RESCUE").is_ok_and(|v| v == "1") { " ferro.rescue" } else { "" };
    let mut extra = vec![
        ("in/bzImage".to_owned(), kernel.to_vec()),
        ("in/initramfs.cpio".to_owned(), initramfs.to_vec()),
        ("in/cmdline-installed".to_owned(), format!("ferro.vault=PARTLABEL=ferro-vault {CMDLINE}{rescue}").into_bytes()),
        ("in/cmdline-live".to_owned(), format!("ferro.live {CMDLINE}{rescue}").into_bytes()),
    ];
    for name in ["ferro-mok.key", "ferro-mok.crt"] {
        if let Ok(data) = fs::read(keys.join(name)) {
            extra.push((format!("in/{name}"), data));
        }
    }
    let script = fs::read_to_string(crate::root().join("tools/boot/builder-boot.sh")).expect("read builder-boot.sh");
    let initrd = vm_initrd(inst, "boot-vm", &script, "95%", &extra);
    let out_img = cache.join("boot-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(256 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);

    let mut found = std::collections::HashMap::new();
    let mut archive = tar::Archive::new(fs::File::open(&out_img).unwrap());
    for entry in archive.entries().expect("read result").flatten() {
        let mut entry = entry;
        let name = entry.path().map(|p| p.to_string_lossy().trim_start_matches("./").to_owned()).unwrap_or_default();
        let mut data = Vec::new();
        if entry.header().entry_type().is_file() && entry.read_to_end(&mut data).is_ok() {
            found.insert(name, data);
        }
    }
    let _ = fs::remove_file(&out_img);
    let mut take = |name: &str| {
        found.remove(name).unwrap_or_else(|| {
            eprintln!("xtask: the boot-file VM produced no {name}; see its log above");
            exit(1)
        })
    };
    let files = BootFiles {
        shim: take("shimx64.efi"),
        key_manager: take("mmx64.efi"),
        installed: take("ferro-installed.efi"),
        live: take("ferro-live.efi"),
        certificate: take("ferro-mok.der"),
    };
    for name in ["ferro-mok.key", "ferro-mok.crt", "ferro-mok.der"] {
        if !keys.join(name).exists() {
            let data = if name == "ferro-mok.der" { files.certificate.clone() } else { take(name) };
            fs::write(keys.join(name), data).expect("save signing key");
            println!("xtask: saved build/secureboot/{name}");
        }
    }
    files
}

/// `cargo xtask iso`: build/ferroos.iso, a hybrid (BIOS + UEFI, DVD or USB
/// stick) image with a GRUB menu: try FerroOS live, or install it. The
/// installation payload rides along as an extra partition, and the Debian
/// layer as another. On UEFI it starts through shim, so it boots (and
/// installs systems that boot) with Secure Boot on, once this build's key is
/// approved.
pub fn iso() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let kernel = fs::read(build_dir().join("bzImage")).expect("build/bzImage (run `cargo xtask kernel-build`)");
    let initramfs = fs::read(build_dir().join("initramfs.cpio")).expect("build/initramfs.cpio");
    let inst = debian::installer(&cache);
    let boot = boot_files(&inst, &kernel, &initramfs);
    let mut files = vec![
        ("bootx64.efi".to_owned(), boot.shim.clone()),
        ("grubx64.efi".to_owned(), boot.installed),
        ("mmx64.efi".to_owned(), boot.key_manager.clone()),
        ("mok.der".to_owned(), boot.certificate.clone()),
    ];
    match fs::read(programs_dir().join("arti")) {
        Ok(arti) => files.push(("arti".into(), arti)),
        Err(_) => println!("xtask: no Tor service (run `cargo xtask tor-build` to include it)"),
    }
    let payload = cache.join("payload.img");
    write_package(&payload, &files);

    let script = fs::read_to_string(crate::root().join("tools/iso/builder-iso.sh")).expect("read builder-iso.sh");
    let mut extra = vec![
        ("in/bzImage".to_owned(), kernel),
        ("in/initramfs.cpio".to_owned(), initramfs),
        ("in/payload.img".to_owned(), fs::read(&payload).unwrap()),
        ("in/boot/shimx64.efi".to_owned(), boot.shim),
        ("in/boot/grubx64.efi".to_owned(), boot.live),
        ("in/boot/mmx64.efi".to_owned(), boot.key_manager),
        ("in/boot/ferro-mok.der".to_owned(), boot.certificate),
    ];
    match fs::read(layer_image()) {
        Ok(layer) => extra.push(("in/debian.img".to_owned(), layer)),
        Err(_) => println!("xtask: no Debian layer (run `cargo xtask debian-build` to include it)"),
    }
    let initrd = vm_initrd(&inst, "iso-vm", &script, "95%", &extra);
    let out_img = cache.join("iso-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(1 << 30).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);
    let _ = fs::remove_file(&payload);

    let dest = build_dir().join("ferroos.iso");
    let mut archive = tar::Archive::new(fs::File::open(&out_img).unwrap());
    let mut found = false;
    for entry in archive.entries().expect("read result").flatten() {
        let mut entry = entry;
        if entry.path().is_ok_and(|p| p.to_string_lossy().trim_start_matches("./") == "ferroos.iso") {
            io::copy(&mut entry, &mut fs::File::create(&dest).unwrap()).expect("write ferroos.iso");
            found = true;
        }
    }
    let _ = fs::remove_file(&out_img);
    if !found {
        eprintln!("xtask: the ISO build VM produced no image; see its log above");
        exit(1);
    }
    println!(
        "xtask: {} ({} MB). Write it to a USB stick (e.g. with Rufus or Balena Etcher), or boot it in a VM.",
        dest.display(),
        fs::metadata(&dest).unwrap().len() >> 20
    );
}

/// `cargo xtask heavy-iso`: build/ferroos-heavy.iso, FerroOS Heavy: a small
/// Debian base with our own desktop (ferro-wm) and the hardening in heavy/.
/// It runs straight from the medium and installs to a disk with no network
/// (`ferro-install`): LUKS2, Debian's signed boot chain for Secure Boot.
/// Drivers, Steam and the like are `apt install`ed afterwards.
///
/// `FERRO_HEAVY_TEST=1` makes a test image that also logs on over the
/// serial line, so a VM can be driven without its screen.
pub fn heavy_iso() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let root = crate::root();
    let heavy = root.join("heavy");
    let read = |rel: &str| fs::read_to_string(heavy.join(rel)).unwrap_or_else(|e| panic!("heavy/{rel}: {e}")).replace('\r', "");
    let packages: Vec<String> =
        read("packages.txt").lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect();
    let test = std::env::var("FERRO_HEAVY_TEST").is_ok_and(|v| v == "1");
    if test {
        println!("xtask: TEST image: logs on by itself over the serial line");
    }
    let programs: Vec<(String, Vec<u8>)> = [
        "ferro-wm",
        "ferro-files",
        "ferro-properties",
        "ferro-rename",
        "ferro-askpass",
        "ferro-cmd",
        "ferro-logon",
        "ferro-setup",
        "ferro-taskmgr",
        "ferro-appearance",
        "ferro-network",
        "ferro-volume",
        "ferro-enhancer",
        "ferro-datetime",
        "ferro-associations",
        "ferro-screensaver",
        "ferro-viewer",
        "ferro-archive",
        "ferro-jail",
        "ferro-program-props",
        "ferro-snip",
        "ferro-info",
        "ferro-settings",
        "ferro-notifications",
        "ferro-clipboard",
        "ferro-flyout",
        "ferro-backup",
        "ferro-automount",
        "ferro-restrict",
        "ferro-usbkill",
        "ferro-updates",
        "ferro-programs",
        "ferro-drives",
        "ferro-share",
        "ferro-shared",
        "ferro-xgate",
        "ferro-echo",
    ]
    .iter()
    .map(|name| (format!("in/bin/{name}"), fs::read(crate::build_static(name)).unwrap_or_else(|e| panic!("{name}: {e}"))))
    .collect();
    let script = fs::read_to_string(root.join("tools/heavy/builder-base.sh"))
        .expect("read builder-base.sh")
        .replace("@SUITE@", debian::SUITE)
        .replace("@PACKAGES@", &packages.join(" "))
        .replace("@BOOT_OPTIONS@", if test { "console=tty0 console=ttyS0,115200 ferro.test" } else { "" });
    // The Debian packages the image has and the ones it no longer has, one a
    // line: ferro-update adds and removes them on installed systems.
    let removed: Vec<String> =
        read("packages-removed.txt").lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect();
    let mut extra = vec![
        ("in/heavy/packages.list".to_owned(), format!("{}\n", packages.join("\n")).into_bytes()),
        ("in/heavy/packages-removed.list".to_owned(), removed.iter().map(|p| format!("{p}\n")).collect::<String>().into_bytes()),
        ("in/heavy/harden.sh".to_owned(), read("harden.sh").replace("@SUITE@", debian::SUITE).into_bytes()),
        ("in/heavy/ferro-install".to_owned(), read("ferro-install").into_bytes()),
        ("in/heavy/ferro-heavy".to_owned(), read("ferro-heavy").into_bytes()),
        ("in/heavy/ferro-terminal".to_owned(), read("ferro-terminal").into_bytes()),
        ("in/heavy/ferro-tor".to_owned(), read("ferro-tor").into_bytes()),
        ("in/heavy/ferro-portal".to_owned(), read("ferro-portal").into_bytes()),
        ("in/heavy/ferro-restore".to_owned(), read("ferro-restore").into_bytes()),
        ("in/heavy/ferro-switch-hardware".to_owned(), read("ferro-switch-hardware").into_bytes()),
        ("in/heavy/ferro-vpn".to_owned(), read("ferro-vpn").into_bytes()),
        ("in/heavy/ferro-shared-gate".to_owned(), read("ferro-shared-gate").into_bytes()),
        ("in/heavy/ferro-vm-vpn-killswitch".to_owned(), read("ferro-vm-vpn-killswitch").into_bytes()),
        ("in/heavy/ferro-endtask".to_owned(), read("ferro-endtask").into_bytes()),
        ("in/heavy/ferroguard.slice".to_owned(), read("ferroguard.slice").into_bytes()),
        ("in/heavy/ferro-vpn-watch.service".to_owned(), read("ferro-vpn-watch.service").into_bytes()),
        ("in/heavy/ferro-firewall-keep.conf".to_owned(), read("ferro-firewall-keep.conf").into_bytes()),
        ("in/heavy/ferro-limit".to_owned(), read("ferro-limit").into_bytes()),
        ("in/heavy/ferro-tmp-clean".to_owned(), read("ferro-tmp-clean").into_bytes()),
        ("in/heavy/ferro-tmp-clean.service".to_owned(), read("ferro-tmp-clean.service").into_bytes()),
        ("in/heavy/ferro-tmp-clean.timer".to_owned(), read("ferro-tmp-clean.timer").into_bytes()),
        ("in/heavy/ferro-usb-lock".to_owned(), read("ferro-usb-lock").into_bytes()),
        ("in/heavy/help.txt".to_owned(), read("help.txt").into_bytes()),
        ("in/heavy/ferro-torbrowser".to_owned(), read("ferro-torbrowser").into_bytes()),
        ("in/heavy/tor-bridges.conf".to_owned(), read("tor-bridges.conf").into_bytes()),
        ("in/heavy/ferro-inhibit".to_owned(), read("ferro-inhibit").into_bytes()),
        ("in/heavy/ferro-vm".to_owned(), read("ferro-vm").into_bytes()),
        ("in/heavy/ferro-uninstall".to_owned(), read("ferro-uninstall").into_bytes()),
        ("in/heavy/ferro-installer".to_owned(), read("ferro-installer").into_bytes()),
        ("in/heavy/ferro-video".to_owned(), read("ferro-video").into_bytes()),
        ("in/heavy/mpv-command".to_owned(), read("mpv-command").into_bytes()),
        ("in/heavy/ferro-update".to_owned(), read("ferro-update").into_bytes()),
        ("in/heavy/ferro-wisp-update".to_owned(), read("ferro-wisp-update").into_bytes()),
        ("in/heavy/ferro-folio-update".to_owned(), read("ferro-folio-update").into_bytes()),
        ("in/heavy/ferro-leaflet-update".to_owned(), read("ferro-leaflet-update").into_bytes()),
        ("in/heavy/leaflet".to_owned(), read("leaflet").into_bytes()),
        ("in/heavy/leaflet.desktop".to_owned(), read("leaflet.desktop").into_bytes()),
        ("in/heavy/pawkey.desktop".to_owned(), read("pawkey.desktop").into_bytes()),
        ("in/heavy/ferro-update-hold".to_owned(), read("ferro-update-hold").into_bytes()),
        ("in/heavy/ferro-trim".to_owned(), read("ferro-trim").into_bytes()),
        ("in/heavy/components.list".to_owned(), read("components.list").into_bytes()),
        ("in/heavy/ferro-drive".to_owned(), read("ferro-drive").into_bytes()),
        ("in/heavy/ferro-drives.service".to_owned(), read("ferro-drives.service").into_bytes()),
        ("in/heavy/ferro-usbkill.service".to_owned(), read("ferro-usbkill.service").into_bytes()),
        ("in/heavy/ferro-wipe-keys".to_owned(), read("ferro-wipe-keys").into_bytes()),
        ("in/heavy/ferro-bootcheck".to_owned(), read("ferro-bootcheck").into_bytes()),
        ("in/heavy/ferro-boot-password".to_owned(), read("ferro-boot-password").into_bytes()),
        ("in/heavy/ferro-mem-encrypt".to_owned(), read("ferro-mem-encrypt").into_bytes()),
        ("in/heavy/ferro-bootcheck.service".to_owned(), read("ferro-bootcheck.service").into_bytes()),
        ("in/heavy/ferro-pkexec".to_owned(), read("ferro-pkexec").into_bytes()),
        ("in/heavy/ferro-sound".to_owned(), read("ferro-sound").into_bytes()),
        ("in/heavy/ferro-gpu".to_owned(), read("ferro-gpu").into_bytes()),
        ("in/heavy/ferro-audio".to_owned(), read("ferro-audio").into_bytes()),
        ("in/heavy/ferro-quiet".to_owned(), read("ferro-quiet").into_bytes()),
        // The Sound Enhancer's plugin, which alsa-lib runs in each program.
        ("in/heavy/ferro-enhancer.so".to_owned(), fs::read(crate::build_plugin()).expect("read the Sound Enhancer's plugin")),
        ("in/heavy/dunst/50-ferro.conf".to_owned(), read("dunst/50-ferro.conf").into_bytes()),
        ("in/heavy/alacritty.toml".to_owned(), read("alacritty.toml").into_bytes()),
    ];
    // Which release this is, when the release workflow has said (heavy/release).
    if let Ok(tag) = fs::read(heavy.join("release")) {
        extra.push(("in/heavy/release".to_owned(), tag));
    }
    // The Video Player's mpv settings and scripts.
    extra.extend(
        ["mpv.conf", "input.conf", "osc.lua", "ferro-thumbs.lua", "ferro-delete.lua", "ferro-menu.lua", "ferro-awake.lua"]
            .map(|name| (format!("in/heavy/mpv/{name}"), read(&format!("mpv/{name}")).into_bytes())),
    );
    // The logon screen's scripts.
    extra.extend(
        [
            "logon",
            "logon-session",
            "desktop-session",
            "check-password",
            "unlock-disk",
            "initramfs-duress",
            "ferro-reserve",
            "ferro-compress",
            "ferrodesktop.slice",
            "ferro-logon-share.conf",
        ]
        .map(|name| (format!("in/heavy/{name}"), read(name).into_bytes())),
    );
    // The system sounds (tools/make-sounds.py makes them).
    for name in ["startup", "error", "ding"] {
        let file = format!("sounds/{name}.wav");
        extra.push((format!("in/heavy/{file}"), fs::read(heavy.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"))));
    }
    let wp_dir = heavy.join("wallpapers");
    if let Ok(entries) = fs::read_dir(&wp_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Ok(bytes) = fs::read(&p) {
                    let file_name = p.file_name().unwrap().to_string_lossy();
                    extra.push((format!("in/heavy/wallpapers/{file_name}"), bytes));
                }
            }
        }
    }
    extra.extend(programs);
    // Wisp, the web browser, built by tools/heavy/build-wisp.sh into
    // build/wisp: the program and its plugins.
    let wisp = build_dir().join("wisp");
    match fs::read_to_string(wisp.join("commit")) {
        Ok(built) if built.trim() == read("wisp.commit").trim() => {}
        _ => {
            eprintln!("xtask: build Wisp first (the commit in heavy/wisp.commit), on Debian or in a container:");
            eprintln!("  docker run --rm -v \"$PWD:/src\" -w /src debian:trixie tools/heavy/build-wisp.sh build/wisp");
            exit(1);
        }
    }
    extra.push(("in/wisp/wisp".to_owned(), fs::read(wisp.join("wisp")).expect("build/wisp/wisp")));
    extra.push(("in/wisp/commit".to_owned(), fs::read(wisp.join("commit")).expect("build/wisp/commit")));
    let mut dirs = vec![wisp.join("plugins")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten() {
            let p = entry.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.is_file() {
                let rel = p.strip_prefix(&wisp).unwrap().to_string_lossy().replace('\\', "/");
                extra.push((format!("in/wisp/{rel}"), fs::read(&p).unwrap_or_else(|e| panic!("{rel}: {e}"))));
            }
        }
    }
    // Folio, the text editor, fetched by tools/heavy/get-folio.sh into
    // build/folio: folio.py, its ui/ and icons/.
    let folio = build_dir().join("folio");
    match fs::read_to_string(folio.join("commit")) {
        Ok(got) if got.trim() == read("folio.commit").trim() => {}
        _ => {
            eprintln!("xtask: get Folio first (the commit in heavy/folio.commit):");
            eprintln!("  tools/heavy/get-folio.sh build/folio");
            exit(1);
        }
    }
    let mut dirs = vec![folio.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten() {
            let p = entry.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.is_file() {
                let rel = p.strip_prefix(&folio).unwrap().to_string_lossy().replace('\\', "/");
                extra.push((format!("in/folio/{rel}"), fs::read(&p).unwrap_or_else(|e| panic!("{rel}: {e}"))));
            }
        }
    }
    // Leaflet, the PDF and document app, fetched (its signed release) by
    // tools/heavy/get-leaflet.sh into build/leaflet.
    let leaflet = build_dir().join("leaflet");
    match fs::read_to_string(leaflet.join("commit")) {
        Ok(got) if got.trim() == read("leaflet.commit").trim() => {}
        _ => {
            eprintln!("xtask: get Leaflet first (the commit in heavy/leaflet.commit):");
            eprintln!("  tools/heavy/get-leaflet.sh build/leaflet");
            exit(1);
        }
    }
    let mut dirs = vec![leaflet.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten() {
            let p = entry.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.is_file() {
                let rel = p.strip_prefix(&leaflet).unwrap().to_string_lossy().replace('\\', "/");
                extra.push((format!("in/leaflet/{rel}"), fs::read(&p).unwrap_or_else(|e| panic!("{rel}: {e}"))));
            }
        }
    }
    // PawKey, the authenticator, fetched (the release in heavy/pawkey.release)
    // by tools/heavy/get-pawkey.sh into build/pawkey.
    let pawkey = build_dir().join("pawkey");
    match fs::read_to_string(pawkey.join("release")) {
        Ok(got) if got.trim() == read("pawkey.release").trim() => {}
        _ => {
            eprintln!("xtask: get PawKey first (the release in heavy/pawkey.release):");
            eprintln!("  tools/heavy/get-pawkey.sh build/pawkey");
            exit(1);
        }
    }
    for name in ["pawkey", "pawkey.svg", "LICENSE-MIT", "LICENSE-APACHE", "release"] {
        extra.push((format!("in/pawkey/{name}"), fs::read(pawkey.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))));
    }
    let inst = debian::installer(&cache);
    // The system is unpacked, packed and copied into the ISO, all in the
    // VM's RAM disk: bigger than the VM's RAM (the full desktop, WebKitGTK,
    // firmware, and the updates being installed), so the
    // scratch disk backs it as swap, as for the Tor build.
    let initrd = vm_initrd(&inst, "heavy-vm", &script, "14G", &extra);
    let out_img = cache.join("heavy-out.img");
    let scratch = cache.join("heavy-scratch.img");
    for (img, size) in [(&out_img, 2u64 << 30), (&scratch, 12u64 << 30)] {
        let f = fs::File::create(img).expect("create VM disk");
        f.set_len(size).expect("size VM disk"); // sparse
    }
    run_builder(&inst, &initrd, &out_img, &[&scratch]);
    let _ = fs::remove_file(&scratch);
    let _ = fs::remove_file(&initrd);

    let dest = build_dir().join("ferroos-heavy.iso");
    let mut archive = tar::Archive::new(fs::File::open(&out_img).unwrap());
    let mut found = false;
    for entry in archive.entries().expect("read result").flatten() {
        let mut entry = entry;
        let name = entry.path().map(|p| p.to_string_lossy().trim_start_matches("./").to_owned()).unwrap_or_default();
        if name == "ferroos-heavy.iso" {
            io::copy(&mut entry, &mut fs::File::create(&dest).unwrap()).expect("write ferroos-heavy.iso");
            found = true;
        } else if name == "ferroos-heavy-update.tar.gz" {
            // FerroOS's own programs from this image, for ferro-update.
            io::copy(&mut entry, &mut fs::File::create(build_dir().join(&name)).unwrap()).expect("write the update bundle");
        }
    }
    let _ = fs::remove_file(&out_img);
    if !found {
        eprintln!("xtask: the Heavy build VM produced no image; see its log above");
        exit(1);
    }
    println!("xtask: {} ({} MB)", dest.display(), fs::metadata(&dest).unwrap().len() >> 20);
}

/// `cargo xtask wm-test`: runs ferro-wm (FerroOS Heavy's window manager) on
/// a virtual screen in a throwaway VM, with ordinary programs and a scripted
/// mouse, and saves a screenshot of each step in build/wm-test.
pub fn wm_test() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let extra: Vec<(String, Vec<u8>)> = [
        "ferro-wm",
        "ferro-files",
        "ferro-properties",
        "ferro-taskmgr",
        "ferro-appearance",
        "ferro-network",
        "ferro-volume",
        "ferro-datetime",
        "ferro-associations",
        "ferro-screensaver",
        "ferro-viewer",
        "ferro-xgate",
        "ferro-askpass",
        "ferro-flyout",
        "ferro-archive",
        "ferro-programs",
        "ferro-logon",
        "ferro-usbkill",
        "ferro-settings",
        "ferro-jail",
        "ferro-notifications",
    ]
    .iter()
    .map(|name| (format!("in/{name}"), fs::read(crate::build_static(name)).unwrap_or_else(|e| panic!("{name}: {e}"))))
    // The root scripts whose rules it checks too.
    .chain(
        [
            "ferro-drive",
            "check-password",
            "desktop-session",
            "ferro-video",
            "mpv-command",
            "mpv/mpv.conf",
            "mpv/input.conf",
            "mpv/osc.lua",
            "mpv/ferro-thumbs.lua",
            "mpv/ferro-delete.lua",
            "mpv/ferro-menu.lua",
            "mpv/ferro-awake.lua",
            "dunst/50-ferro.conf",
            "ferro-vpn",
            "harden.sh",
            "ferro-update",
            "ferro-heavy",
            "logon-session",
            "ferro-installer",
            "ferro-uninstall",
            "ferro-switch-hardware",
            "ferro-tor",
            "ferro-terminal",
        ]
        .iter()
        .map(|name| {
            let path = crate::root().join("heavy").join(name);
            (format!("in/heavy/{name}"), fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        }),
    )
    .collect();
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/heavy/wm-test.sh")).expect("read wm-test.sh");
    let initrd = vm_initrd(&inst, "wm-vm", &script, "95%", &extra);
    let out_img = cache.join("wm-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(64 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);

    let dest = build_dir().join("wm-test");
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(&dest).unwrap();
    let mut archive = tar::Archive::new(fs::File::open(&out_img).unwrap());
    let mut count = 0;
    for entry in archive.entries().expect("read result").flatten() {
        let mut entry = entry;
        let name = entry.path().map(|p| p.to_string_lossy().trim_start_matches("./").to_owned()).unwrap_or_default();
        if entry.header().entry_type().is_file() && !name.contains('/') {
            io::copy(&mut entry, &mut fs::File::create(dest.join(&name)).unwrap()).expect("write result");
            count += usize::from(name.ends_with(".png"));
        }
    }
    let _ = fs::remove_file(&out_img);
    println!("xtask: {count} screenshots in {}", dest.display());
}

/// `cargo xtask vpn-test`: ferro-vpn against two WireGuard servers in a
/// VM (each in a network namespace of its own): when the one in use stops
/// answering, its watcher must switch to the other. Prints PASS/FAIL lines.
pub fn vpn_test() {
    script_test("vpn", "tools/heavy/vpn-test.sh", &["heavy/ferro-vpn", "heavy/harden.sh", "heavy/ferro-update"]);
}

/// `cargo xtask switch-test`: the microphone, camera and network switches
/// (heavy/ferro-switch-hardware) in a VM: the network's kept over a
/// firewall reload.
pub fn switch_test() {
    script_test("switch", "tools/heavy/switch-test.sh", &["heavy/ferro-switch-hardware", "heavy/ferro-update"]);
}

/// `cargo xtask terminal-test`: the Command Prompt (heavy/ferro-terminal) in
/// Alacritty on a virtual screen in a VM, LXTerminal when Alacritty can't
/// start, and fish's settings. Prints PASS/FAIL lines.
pub fn terminal_test() {
    script_test("terminal", "tools/heavy/terminal-test.sh", &["heavy/ferro-terminal", "heavy/alacritty.toml", "heavy/harden.sh"]);
}

/// `cargo xtask gpu-test`: which card ferro-gpu gives the desktop as the
/// monitor moves between two, and NVIDIA's driver told to run monitors and
/// given its Vulkan packages.
pub fn gpu_test() {
    script_test("gpu", "tools/heavy/gpu-test.sh", &["heavy/ferro-gpu", "heavy/ferro-update"]);
}

/// `cargo xtask grub-test`: the boot menu Debian's script makes with
/// FerroOS's settings has no recovery-mode entry, and ferro-update's
/// catch-up adds the setting safely. Prints PASS/FAIL lines.
pub fn grub_test() {
    script_test("grub", "tools/heavy/grub-test.sh", &["heavy/harden.sh", "heavy/ferro-update", "heavy/ferro-mem-encrypt"]);
}

/// `cargo xtask viewer-test`: the Image Viewer, in its sandbox, keeps the
/// page a comic was left at. Prints PASS/FAIL lines.
pub fn viewer_test() {
    pictured_test("viewer", &["ferro-viewer"]);
}

/// `cargo xtask apps-test`: Folio, Leaflet, PawKey and the Sound Enhancer,
/// put where the image has them, open. Prints PASS/FAIL lines.
pub fn apps_test() {
    // Folio and Leaflet as tools/heavy/get-*.sh fetched them, or, to try a
    // change of theirs, the checkouts in the folder FERRO_APPS names.
    let build = build_dir();
    let apps = std::env::var_os("FERRO_APPS").map_or(build.clone(), PathBuf::from);
    let mut files = Vec::new();
    // Wisp as tools/heavy/build-wisp.sh built it, or the one in the folder
    // FERRO_WISP names (`wisp` and `plugins`).
    let wisp = std::env::var_os("FERRO_WISP").map_or(build.join("wisp"), PathBuf::from);
    for (top, name) in [(apps.join("folio"), "folio"), (apps.join("leaflet"), "leaflet"), (build.join("pawkey"), "pawkey"), (wisp, "wisp")] {
        let mut dirs = vec![top.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten() {
                let p = entry.path();
                let rel = p.strip_prefix(&top).unwrap().to_string_lossy().replace('\\', "/");
                if rel.starts_with(".git") || rel.contains("__pycache__") {
                    continue;
                }
                if p.is_dir() {
                    dirs.push(p);
                } else if p.is_file() {
                    files.push((format!("in/{name}/{rel}"), fs::read(&p).unwrap_or_else(|e| panic!("{rel}: {e}"))));
                }
            }
        }
    }
    let starter = crate::root().join("heavy/leaflet");
    files.push(("in/heavy/leaflet".to_owned(), fs::read(&starter).expect("read heavy/leaflet")));
    pictured_test_with("apps", &["ferro-wm", "ferro-enhancer"], files);
}

/// `cargo xtask screen-test`: Display Properties' Screen tab on a screen that
/// really changes its size (QEMU's graphics card). Prints PASS/FAIL lines.
pub fn screen_test() {
    pictured_test("screen", &["ferro-wm", "ferro-appearance"]);
}

/// `cargo xtask snip-test`: the Snipping Tool keeps a picture and a recording
/// of a box, with nothing on disk before they're saved. Prints PASS/FAIL lines.
pub fn snip_test() {
    pictured_test("snip", &["ferro-wm", "ferro-snip"]);
}

/// Runs tools/heavy/NAME-test.sh in the installer's VM with our `programs`
/// under /in, and puts its screenshots into build/NAME-test.
fn pictured_test(name: &str, programs: &[&str]) {
    pictured_test_with(name, programs, Vec::new());
}
fn pictured_test_with(name: &str, programs: &[&str], files: Vec<(String, Vec<u8>)>) {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let mut extra: Vec<(String, Vec<u8>)> =
        programs.iter().map(|p| (format!("in/{p}"), fs::read(crate::build_static(p)).unwrap_or_else(|e| panic!("{p}: {e}")))).collect();
    extra.extend(files);
    let inst = debian::installer(&cache);
    let script = crate::root().join(format!("tools/heavy/{name}-test.sh"));
    let script = fs::read_to_string(&script).unwrap_or_else(|e| panic!("{}: {e}", script.display()));
    let initrd = vm_initrd(&inst, &format!("{name}-vm"), &script, "95%", &extra);
    let out_img = cache.join(format!("{name}-out.img"));
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(16 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);
    let dest = build_dir().join(format!("{name}-test"));
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(&dest).unwrap();
    if let Ok(f) = fs::File::open(&out_img) {
        for entry in tar::Archive::new(f).entries().into_iter().flatten().flatten() {
            let mut entry = entry;
            let name = entry.path().map(|p| p.to_string_lossy().trim_start_matches("./").to_owned()).unwrap_or_default();
            if entry.header().entry_type().is_file() && name.ends_with(".png") && !name.contains('/') {
                let _ = io::copy(&mut entry, &mut fs::File::create(dest.join(&name)).unwrap());
            }
        }
    }
    let _ = fs::remove_file(&out_img);
}

/// `cargo xtask memory-test`: with memory and the processor full, the
/// pointer still moves, a window's X closes it and the Task Manager opens.
/// FERRO_OLD=folder: an earlier release's programs, to compare with.
pub fn memory_test() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let ours = ["ferro-xgate", "ferro-wm", "ferro-taskmgr"];
    let mut extra: Vec<(String, Vec<u8>)> =
        ours.iter().map(|name| (format!("in/{name}"), fs::read(crate::build_static(name)).unwrap_or_else(|e| panic!("{name}: {e}")))).collect();
    if let Some(old) = std::env::var_os("FERRO_OLD") {
        for name in ours {
            extra.push((format!("in/old/{name}"), fs::read(Path::new(&old).join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))));
        }
    }
    extra.push(("in/ferro-usbkill".to_owned(), fs::read(crate::build_static("ferro-usbkill")).expect("read ferro-usbkill")));
    for name in ["ferro-reserve", "ferro-compress", "ferrodesktop.slice", "ferroguard.slice", "harden.sh"] {
        extra.push((format!("in/heavy/{name}"), fs::read(crate::root().join("heavy").join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))));
    }
    if let Ok(only) = std::env::var("FERRO_ONLY") {
        extra.push(("in/only".to_owned(), only.into_bytes()));
    }
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/heavy/memory-test.sh")).expect("read memory-test.sh");
    let initrd = vm_initrd(&inst, "memory-vm", &script, "60%", &extra);
    let out_img = cache.join("memory-out.img");
    let f = fs::File::create(&out_img).expect("create the programs' disk");
    f.set_len(2 << 30).expect("size the programs' disk"); // sparse
    drop(f);
    // The encrypted disk, about as quick as a busy one, and not through this
    // PC's own memory.
    let slow_img = cache.join("memory-slow.img");
    let f = fs::File::create(&slow_img).expect("create the encrypted disk");
    f.set_len(3 << 30).expect("size the encrypted disk"); // sparse
    drop(f);
    let slow =
        format!("file={},format=raw,if=virtio,cache=none,discard=unmap,throttling.bps-total=80000000,throttling.iops-total=4000", slow_img.display());
    // Less memory than the other tests: it's filled.
    run_builder_with(&inst, &initrd, &out_img, &[], &["-drive", &slow, "-m", "3072"]);
    let _ = fs::remove_file(&slow_img);
    let _ = fs::remove_file(&initrd);
    let _ = fs::remove_file(&out_img);
}

/// `cargo xtask limit-test`: the Task Manager's priority and limits, the
/// desktop's share and the cleaning of /tmp, under a real systemd. Prints
/// PASS/FAIL lines.
pub fn limit_test() {
    let files = [
        "heavy/ferro-limit",
        "heavy/ferro-tmp-clean",
        "heavy/ferro-tmp-clean.service",
        "heavy/ferro-tmp-clean.timer",
        "heavy/ferro-reserve",
        "heavy/ferro-compress",
        "heavy/ferrodesktop.slice",
        "heavy/ferro-logon-share.conf",
        "heavy/ferroguard.slice",
        "heavy/ferro-usbkill.service",
        "heavy/ferro-vpn-watch.service",
    ];
    script_test("limit", "tools/heavy/limit-test.sh", &files);
}

/// `cargo xtask keywipe-test`: on real encrypted volumes, the duress PIN
/// and the last step of every shutdown take the disk's key out of memory.
pub fn keywipe_test() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let mut extra = vec![("in/ferro-usbkill".to_owned(), fs::read(crate::build_static("ferro-usbkill")).expect("read ferro-usbkill"))];
    for name in ["check-password", "ferro-wipe-keys"] {
        let path = crate::root().join("heavy").join(name);
        extra.push((format!("in/heavy/{name}"), fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))));
    }
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/heavy/keywipe-test.sh")).expect("read keywipe-test.sh");
    let initrd = vm_initrd(&inst, "keywipe-vm", &script, "95%", &extra);
    let out_img = cache.join("keywipe-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(16 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);
    let _ = fs::remove_file(&out_img);
}

/// `cargo xtask echo-test`: echo cancelling (ferro-audio's settings and
/// ferro-echo) in a VM whose "speakers" play straight into its
/// "microphone" (a second loopback card): what's played is taken back out
/// of what's recorded, a voice is kept, and playing still works.
pub fn echo_test() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let mut extra = vec![("in/ferro-echo".to_owned(), fs::read(crate::build_static("ferro-echo")).expect("read ferro-echo"))];
    for name in ["ferro-audio", "harden.sh"] {
        let path = crate::root().join("heavy").join(name);
        extra.push((format!("in/heavy/{name}"), fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))));
    }
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/heavy/echo-test.sh")).expect("read echo-test.sh");
    let initrd = vm_initrd(&inst, "echo-vm", &script, "95%", &extra);
    let out_img = cache.join("echo-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(16 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);
    let _ = fs::remove_file(&out_img);
}

/// `cargo xtask wifi-test`: joining Wi-Fi as the Network window does
/// (ferro-network --join), in a VM with simulated Wi-Fi cards: WPA2, WPA3
/// and open test networks, under FerroOS's NetworkManager settings.
pub fn wifi_test() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let mut extra = vec![("in/ferro-network".to_owned(), fs::read(crate::build_static("ferro-network")).expect("read ferro-network"))];
    let harden = crate::root().join("heavy/harden.sh");
    extra.push(("in/heavy/harden.sh".to_owned(), fs::read(&harden).expect("read harden.sh")));
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/heavy/wifi-test.sh")).expect("read wifi-test.sh");
    let initrd = vm_initrd(&inst, "wifi-vm", &script, "95%", &extra);
    let out_img = cache.join("wifi-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(16 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);
    let _ = fs::remove_file(&out_img);
}

/// `cargo xtask shared-test`: the Shared Drive (ferro-shared) between PCs in
/// network namespaces of one VM, behind FerroOS's firewall and the VPN's
/// kill switch: pairing, the drive, what may be read and changed, a
/// stranger, a PC going away and coming back. Prints PASS/FAIL lines.
pub fn shared_test() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let mut extra = vec![("in/ferro-shared".to_owned(), fs::read(crate::build_static("ferro-shared")).expect("read ferro-shared"))];
    // What opens pictures and films: its jail must still see the drive.
    extra.push(("in/ferro-jail".to_owned(), fs::read(crate::build_static("ferro-jail")).expect("read ferro-jail")));
    for name in ["ferro-shared-gate", "harden.sh", "ferro-vpn"] {
        let path = crate::root().join("heavy").join(name);
        extra.push((format!("in/heavy/{name}"), fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))));
    }
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/heavy/shared-test.sh")).expect("read shared-test.sh");
    let initrd = vm_initrd(&inst, "shared-vm", &script, "95%", &extra);
    let out_img = cache.join("shared-out.img");
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(16 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder(&inst, &initrd, &out_img, &[]);
    let _ = fs::remove_file(&initrd);
    let _ = fs::remove_file(&out_img);
}

/// `cargo xtask usblock-test`: the USB lock (heavy/ferro-usb-lock and its
/// udev rule in harden.sh) with a USB keyboard and tablet plugged into the
/// VM: while locked, the keyboard dropping off and coming back is let back
/// in, and a device that comes back different stays out.
pub fn usblock_test() {
    script_test_with(
        "usblock",
        "tools/heavy/usblock-test.sh",
        &["heavy/ferro-usb-lock", "heavy/harden.sh"],
        &["-device", "qemu-xhci,id=xhci", "-device", "usb-kbd,bus=xhci.0", "-device", "usb-tablet,bus=xhci.0"],
    );
}

/// Runs `script` in the installer's VM, with `files` from the repo under /in.
fn script_test(name: &str, script: &str, files: &[&str]) {
    script_test_with(name, script, files, &[]);
}

/// script_test, with more QEMU arguments.
fn script_test_with(name: &str, script: &str, files: &[&str], qemu: &[&str]) {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let extra: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|f| {
            let path = crate::root().join(f);
            (format!("in/{f}"), fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        })
        .collect();
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join(script)).unwrap_or_else(|e| panic!("{script}: {e}"));
    let initrd = vm_initrd(&inst, &format!("{name}-vm"), &script, "95%", &extra);
    let out_img = cache.join(format!("{name}-out.img"));
    let f = fs::File::create(&out_img).expect("create result disk");
    f.set_len(16 << 20).expect("size result disk"); // sparse
    drop(f);
    run_builder_with(&inst, &initrd, &out_img, &[], qemu);
    let _ = fs::remove_file(&initrd);
    let _ = fs::remove_file(&out_img);
}

/// `cargo xtask wg-test-server`: a throwaway WireGuard VPN server in a VM,
/// for testing FerroOS's VPN without a provider. It forwards its clients'
/// traffic to the internet, and writes a client profile to
/// build/import/wg-test.conf (drive D: in FerroOS). Stop it with Ctrl+C.
pub fn wg_test_server() {
    let cache = cache_dir().join("builder");
    fs::create_dir_all(&cache).expect("create builder cache");
    let inst = debian::installer(&cache);
    let script = fs::read_to_string(crate::root().join("tools/wg-test/server.sh")).expect("read server.sh");
    let initrd = vm_initrd(&inst, "wg-vm", &script, "95%", &[]);
    let accel = if cfg!(windows) { "whpx" } else { "kvm" };
    println!("xtask: starting WireGuard test server (UDP 51820 on this machine)");
    let mut child = Command::new(qemu_binary())
        .args(["-accel", accel, "-accel", "tcg", "-smp", "2", "-m", "2048"])
        .args(["-display", "none", "-no-reboot", "-serial", "stdio"])
        .arg("-kernel")
        .arg(&inst.linux)
        .arg("-initrd")
        .arg(&initrd)
        .args(["-append", "console=ttyS0 quiet no_timer_check"])
        .args(["-netdev", "user,id=n0,hostfwd=udp:127.0.0.1:51820-:51820", "-device", "virtio-net-pci,netdev=n0"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start QEMU");
    let mut conf: Option<String> = None;
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        let line = line.trim_end_matches('\r').to_owned();
        match (&mut conf, line.as_str()) {
            (_, "FERRO-WG-CONFIG-BEGIN") => conf = Some(String::new()),
            (Some(c), "FERRO-WG-CONFIG-END") => {
                let dir = build_dir().join("import");
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("wg-test.conf"), c.as_bytes()).unwrap();
                println!("xtask: client profile written to build/import/wg-test.conf (D:\\wg-test.conf in FerroOS)");
                conf = None;
            }
            (Some(c), l) => {
                c.push_str(l);
                c.push('\n');
            }
            (None, l) => {
                println!("{l}");
                let _ = io::stdout().flush();
            }
        }
    }
    let _ = child.wait();
}

fn unpack_result(out_img: &Path) {
    let dest = build_dir().join("kernel");
    let _ = fs::remove_dir_all(&dest);
    fs::create_dir_all(&dest).unwrap();
    let mut archive = tar::Archive::new(fs::File::open(out_img).unwrap());
    // Module trees contain symlinks (build/source) we don't need.
    let mut count = 0;
    for entry in archive.entries().expect("read result") {
        let mut entry = entry.expect("result entry");
        if entry.header().entry_type().is_symlink() {
            continue;
        }
        entry.unpack_in(&dest).expect("unpack result");
        count += 1;
    }
    let bz = dest.join("bzImage");
    if count == 0 || !bz.exists() {
        eprintln!("xtask: the builder VM produced no kernel; see its log above");
        exit(1);
    }
    fs::copy(&bz, build_dir().join("bzImage")).unwrap();
    fs::write(build_dir().join("kernel-source"), "custom").unwrap();
    let version = fs::read_to_string(dest.join("VERSION")).unwrap_or_default();
    println!(
        "xtask: custom kernel {} ready: build/bzImage ({} KB), modules in build/kernel/lib/modules",
        version.trim(),
        fs::metadata(&bz).unwrap().len() / 1024
    );
}
