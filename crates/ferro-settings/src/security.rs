//! The Security page (ferro-settings --security): each thing that keeps the
//! computer safe, whether it's as it should be, and a button to put right
//! what can be, as Windows Security has it.

use ferro_gfx::{color, ellipsize, Bevel, Rect, Surface, GLYPH_H, GLYPH_W};
use ferro_ui::{Key, Keymap, Res};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const W: i32 = 620;
const ROW_H: i32 = 46;

pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub said: String,
    /// The button that puts it right, and what it runs.
    pub fix: Option<(&'static str, &'static str)>,
}

/// What's to check, from what the system says about itself: `mounts` is
/// /proc/mounts, `switches` the Network & Privacy switches, `firewall`
/// whether nftables runs, `updated_days` since the package lists were
/// fetched, `lockdown` and `apparmor` the kernel's own files, and `more`
/// the rest (below).
pub fn checks(mounts: &str, switches: &str, firewall: bool, updated_days: Option<u64>, lockdown: &str, apparmor: &str, more: &More) -> Vec<Check> {
    let on = |key: &str| switches.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).is_some_and(|(_, v)| v.trim() == "true");
    let root = mounts.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|f| f.get(1) == Some(&"/"));
    let encrypted = root.is_some_and(|f| f[0].starts_with("/dev/mapper/") || f[0].starts_with("/dev/dm-"));
    let (mic, cam, vpn) = (on("microphone"), on("camera"), on("vpn"));
    let privacy = Some(("Change...", "ferro-network"));
    vec![
        Check { name: "Disk encryption", ok: encrypted, said: if encrypted { "Encrypted".into() } else { "Not encrypted".into() }, fix: None },
        Check {
            name: "Firewall",
            ok: firewall,
            said: if firewall { "On".into() } else { "Off".into() },
            fix: (!firewall).then_some(("Turn on", "ferro-programs --run 'Turning on the firewall' --root -- systemctl start nftables")),
        },
        Check {
            name: "Updates",
            ok: updated_days.is_some_and(|d| d < 7),
            said: match updated_days {
                Some(0) => "Checked today".into(),
                Some(1) => "Checked yesterday".into(),
                Some(d) => format!("Checked {d} days ago"),
                None => "Never checked".into(),
            },
            fix: Some(("Update now", "ferro-programs --run 'Updating FerroOS' --root -- /usr/local/bin/ferro-heavy --gui update")),
        },
        Check { name: "Microphone", ok: !mic, said: if mic { "On".into() } else { "Off".into() }, fix: privacy },
        Check { name: "Camera", ok: !cam, said: if cam { "On".into() } else { "Off".into() }, fix: privacy },
        Check { name: "VPN", ok: vpn, said: if vpn { "On".into() } else { "Off".into() }, fix: privacy },
        secure_boot_check(more.secure_boot),
        Check {
            name: "Kernel lockdown",
            ok: lockdown.contains("[integrity]") || lockdown.contains("[confidentiality]"),
            said: if lockdown.contains("[none]") || lockdown.is_empty() { "Off".into() } else { "On".into() },
            fix: None,
        },
        Check { name: "AppArmor", ok: apparmor.trim() == "Y", said: if apparmor.trim() == "Y" { "On".into() } else { "Off".into() }, fix: None },
        Check {
            name: "USB Kill",
            ok: more.usb_kill,
            said: if more.usb_kill { "On".into() } else { "Off: a plugged-in device can read or copy what's open".into() },
            fix: Some(("Set up...", "ferro-settings --usbkill")),
        },
        // Only with the disk encrypted: without, the disk is read directly.
        Check {
            name: "Boot menu password",
            ok: more.boot_password || !encrypted,
            said: match (more.boot_password, encrypted) {
                (true, _) => "On: changing how FerroOS starts asks for it".into(),
                (false, true) => "Off: anyone at the boot menu can change how FerroOS starts".into(),
                (false, false) => "Off (the disk isn't encrypted)".into(),
            },
            fix: if more.boot_password {
                Some((
                    "Show...",
                    "ferro-terminal -e sh -c 'sudo /usr/local/sbin/ferro-boot-password show; echo; echo Write it down somewhere safe.; read x'",
                ))
            } else if encrypted {
                Some(("Turn on", "ferro-programs --run 'Putting a password on the boot menu' --root -- /usr/local/sbin/ferro-boot-password setup"))
            } else {
                None
            },
        },
        Check {
            name: "Remote management (Intel AMT)",
            ok: !more.amt,
            said: if more.amt { "On: it reads memory over the network. Turn it off in the firmware".into() } else { "None found".into() },
            fix: None,
        },
        memory_check(&more.mem_encrypt),
    ]
}

/// Secure Boot, as the firmware says it: only signed boot loaders and
/// kernels start. None on a computer started the old BIOS way, where
/// there's nothing to turn on.
fn secure_boot_check(on: Option<bool>) -> Check {
    let said = match on {
        Some(true) => "On",
        Some(false) => "Off: turn it on in the firmware's settings",
        None => "None: this computer started the old BIOS way",
    };
    Check { name: "Secure Boot", ok: on != Some(false), said: said.into(), fix: None }
}

/// What the firmware's SecureBoot variable holds: four bytes of flags, then
/// 1 for on.
fn secure_boot_on(var: &[u8]) -> bool {
    var.get(4) == Some(&1)
}

/// Memory encryption (AMD's SME, or the firmware's own TSME), from `ferro-mem-encrypt status`: memory
/// taken out of the computer reads as noise. Off unless turned on, as some
/// graphics drivers black out with it, so off isn't shown as a problem;
/// asked for but not allowed by the firmware is.
pub fn memory_check(status: &str) -> Check {
    const ON: &str = "ferro-programs --run 'Memory encryption' --root -- /usr/local/sbin/ferro-mem-encrypt on";
    const OFF: &str = "ferro-programs --run 'Memory encryption' --root -- /usr/local/sbin/ferro-mem-encrypt off";
    let (ok, said, fix) = match status.trim() {
        "active" => (true, "On", Some(("Turn off", OFF))),
        // The firmware's alone: nothing here turns it off.
        "tsme" => (true, "On, by the firmware (TSME)", None),
        "restart" => (true, "On from the next restart", Some(("Turn off", OFF))),
        "firmware" => (false, "Turn on SMEE (or TSME) in the firmware's settings", Some(("Turn off", OFF))),
        "off" => (true, "Off (some NVIDIA cards go black with it on)", Some(("Turn on", ON))),
        _ => (true, "None on this processor (Intel: set in the firmware)", None),
    };
    Check { name: "Memory encryption", ok, said: said.into(), fix }
}

/// What else the Security page looks at.
#[derive(Default)]
pub struct More {
    /// USB Kill is on (ferro-usbkill status).
    pub usb_kill: bool,
    /// The boot menu has a password (ferro-boot-password).
    pub boot_password: bool,
    /// Intel AMT (vPro's remote management) is there and on: its parts of
    /// the Management Engine answer, or its serial-over-network port is a
    /// device. It reads memory over the network on its own, under the
    /// system, and only the firmware's settings switch it off.
    pub amt: bool,
    /// Whether Secure Boot is on; None when started the old BIOS way.
    pub secure_boot: Option<bool>,
    /// What `ferro-mem-encrypt status` says.
    pub mem_encrypt: String,
}

/// AMT's parts of the Management Engine (its host interface and its local
/// manageability service), as /sys/bus/mei/devices/*/uuid names them.
const AMT_UUIDS: [&str; 2] = ["12f80028-b4b7-4b2d-aca8-46e0ff65814c", "6733a4db-0476-4e7b-b3af-bcfc29bee7a7"];

/// Whether AMT is on: `mei_uuids` are the Management Engine's parts, `sol`
/// the vendor and class of PCI 00:16.3 (AMT's serial port over the network).
pub fn amt_on(mei_uuids: &[String], sol: Option<(&str, &str)>) -> bool {
    mei_uuids.iter().any(|u| AMT_UUIDS.contains(&u.trim().to_ascii_lowercase().as_str()))
        || sol.is_some_and(|(vendor, class)| vendor.trim() == "0x8086" && class.trim().starts_with("0x0700"))
}

fn read_more() -> More {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let uuids: Vec<String> = std::fs::read_dir("/sys/bus/mei/devices")
        .map(|d| d.flatten().filter_map(|e| std::fs::read_to_string(e.path().join("uuid")).ok()).collect())
        .unwrap_or_default();
    let (vendor, class) = (read("/sys/bus/pci/devices/0000:00:16.3/vendor"), read("/sys/bus/pci/devices/0000:00:16.3/class"));
    let usb_kill = std::process::Command::new("/usr/local/sbin/ferro-usbkill")
        .arg("status")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "on");
    let secure_boot = std::path::Path::new("/sys/firmware/efi")
        .exists()
        .then(|| std::fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c").is_ok_and(|v| secure_boot_on(&v)));
    More {
        usb_kill,
        secure_boot,
        boot_password: std::path::Path::new("/etc/grub.d/01_ferro-password").exists(),
        amt: amt_on(&uuids, (!vendor.is_empty()).then_some((vendor.as_str(), class.as_str()))),
        mem_encrypt: std::process::Command::new("/usr/local/sbin/ferro-mem-encrypt")
            .arg("status")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default(),
    }
}

fn read_checks() -> Vec<Check> {
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let switches = std::fs::read_to_string(home.join(".config/ferro/switches.conf")).unwrap_or_default();
    let firewall = std::process::Command::new("systemctl").args(["is-active", "--quiet", "nftables"]).status().is_ok_and(|s| s.success());
    let updated = std::fs::metadata("/var/lib/apt/lists").and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| d.as_secs() / 86400);
    checks(
        &read("/proc/mounts"),
        &switches,
        firewall,
        updated,
        &read("/sys/kernel/security/lockdown"),
        &read("/sys/module/apparmor/parameters/enabled"),
        &read_more(),
    )
}

fn row(i: usize) -> Rect {
    Rect::new(10, 40 + i as i32 * ROW_H, W - 20, ROW_H - 4)
}

fn fix_button(i: usize) -> Rect {
    let r = row(i);
    Rect::new(r.right() - 110, r.y + (r.h - 26) / 2, 100, 26)
}

fn draw(s: &mut Surface, checks: &[Check], h: i32) {
    s.fill(Rect::new(0, 0, W, h), color::FACE);
    let bad = checks.iter().filter(|c| !c.ok).count();
    let head = match bad {
        0 => "All good".to_string(),
        1 => "1 needs attention".to_string(),
        n => format!("{n} need attention"),
    };
    s.text_bold(14, 14, &head, if bad == 0 { 0x008000 } else { color::RED });
    for (i, c) in checks.iter().enumerate() {
        s.placed(row(i), |s, r| {
            s.fill(r, color::WHITE);
            s.bevel(r, Bevel::Sunken);
            let mark = if c.ok { 0x008000 } else { color::RED };
            s.fill(Rect::new(r.x + 10, r.y + (r.h - 12) / 2, 12, 12), mark);
            let room = ((r.w - 32 - 124) / GLYPH_W) as usize;
            // The two lines together, in the middle of a taller row.
            let top = r.y + (r.h - (ROW_H - 4)) / 2;
            s.text_bold(r.x + 32, top + 8, c.name, color::BLACK);
            s.text(r.x + 32, top + 8 + GLYPH_H + 6, &ellipsize(&c.said, room), color::BLACK);
            if let Some((label, _)) = c.fix {
                ferro_ui::button(s, Rect::new(r.right() - 110, r.y + (r.h - 26) / 2, 100, 26), label, true);
            }
        });
    }
}

pub fn run() -> Res<()> {
    let (conn, n) = RustConnection::connect(None)?;
    let screen = conn.setup().roots[n].clone();
    let mut list = read_checks();
    let h = row(list.len()).y + 6;
    let (win, gc) = (conn.generate_id()?, conn.generate_id()?);
    let (sw, sh) = (i32::from(screen.width_in_pixels), i32::from(screen.height_in_pixels));
    let mask = EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE;
    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        ((sw - W) / 2) as i16,
        ((sh - h) / 2) as i16,
        W as u16,
        h as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &CreateWindowAux::new().background_pixel(color::FACE).event_mask(mask),
    )?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;
    let atom = |name: &[u8]| -> Res<Atom> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
    let (wm_protocols, wm_delete) = (atom(b"WM_PROTOCOLS")?, atom(b"WM_DELETE_WINDOW")?);
    let title = "Security";
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    conn.change_property8(PropMode::REPLACE, win, atom(b"_NET_WM_NAME")?, atom(b"UTF8_STRING")?, title.as_bytes())?;
    conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete])?;
    let fit = ferro_ui::Fit::new(&conn, win, "ferro-settings-security", (W, h))?;
    conn.map_window(win)?;
    conn.flush()?;
    let keymap = Keymap::load(&conn)?;
    let paint = |list: &[Check]| -> Res<()> {
        let mut s = fit.surface(&[(0, &[(300, 480)])], &[(row(0).y, row(list.len()).y)]);
        draw(&mut s, list, h);
        fit.show(&conn, gc, screen.root_depth, &s)
    };
    loop {
        match fit.event(conn.wait_for_event()?) {
            Event::Expose(e) if e.count == 0 => paint(&list)?,
            // Back from putting something right: how it is now.
            Event::FocusIn(_) => {
                list = read_checks();
                paint(&list)?;
            }
            Event::ClientMessage(cm) if cm.data.as_data32()[0] == wm_delete => return Ok(()),
            Event::ButtonPress(b) if b.detail == 1 => {
                let (x, y) = (i32::from(b.event_x), i32::from(b.event_y));
                if let Some((_, command)) = (0..list.len()).find(|&i| fix_button(i).contains(x, y)).and_then(|i| list[i].fix) {
                    super::launch(command);
                }
            }
            Event::KeyPress(k) if keymap.typed(&k) == Key::Escape => return Ok(()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_needs_a_look() {
        let mounts = "/dev/mapper/ferro-system / ext4 rw 0 0\n";
        let good = More { usb_kill: true, boot_password: true, amt: false, secure_boot: Some(true), mem_encrypt: "off".into() };
        let c = checks(mounts, "microphone = false\ncamera = true\nvpn = true\n", true, Some(2), "none [integrity] confidentiality", "Y\n", &good);
        let bad: Vec<&str> = c.iter().filter(|c| !c.ok).map(|c| c.name).collect();
        assert_eq!(bad, ["Camera"]);
        let c =
            checks(mounts, "vpn = true\n", true, Some(2), "[confidentiality]", "Y", &More { amt: true, secure_boot: Some(false), ..More::default() });
        let bad: Vec<&str> = c.iter().filter(|c| !c.ok).map(|c| c.name).collect();
        assert_eq!(bad, ["Secure Boot", "USB Kill", "Boot menu password", "Remote management (Intel AMT)"]);
        let c = checks("/dev/sda1 / ext4 rw 0 0\n", "", false, None, "[none] integrity", "N", &More::default());
        assert!(c.iter().all(|c| !c.ok
            || c.name == "Microphone"
            || c.name == "Camera"
            || c.name == "Boot menu password"
            || c.name.starts_with("Remote")
            || c.name == "Secure Boot"
            || c.name == "Memory encryption"));
        assert!(c.iter().find(|c| c.name == "Boot menu password").is_some_and(|c| c.fix.is_none()));
        assert_eq!(c[2].said, "Never checked");
        assert!(c[1].fix.is_some());
        for i in 0..c.len() {
            assert!(fix_button(i).x > 32 + 30 * GLYPH_W);
        }
    }

    #[test]
    fn memory_encryption() {
        let room = ((row(0).w - 32 - 124) / GLYPH_W) as usize;
        for st in ["active", "tsme", "restart", "firmware", "off", "unsupported", ""] {
            let c = memory_check(st);
            assert!(c.said.len() <= room, "{st}: {}", c.said);
            assert_eq!(c.ok, st != "firmware", "{st}");
        }
        assert!(memory_check("off").fix.is_some_and(|(l, run)| l == "Turn on" && run.ends_with("ferro-mem-encrypt on")));
        assert!(memory_check("active").fix.is_some_and(|(l, run)| l == "Turn off" && run.ends_with("ferro-mem-encrypt off")));
        assert!(memory_check("tsme").fix.is_none());
        assert!(memory_check("unsupported").fix.is_none());
    }

    #[test]
    fn reads_secure_boot() {
        assert!(secure_boot_on(&[6, 0, 0, 0, 1]));
        assert!(!secure_boot_on(&[6, 0, 0, 0, 0]));
        assert!(!secure_boot_on(&[]));
        assert!(secure_boot_check(Some(true)).ok && secure_boot_check(None).ok && !secure_boot_check(Some(false)).ok);
    }

    #[test]
    fn finds_amt() {
        assert!(amt_on(&["12F80028-B4B7-4B2D-ACA8-46E0FF65814C\n".into()], None));
        assert!(amt_on(&[], Some(("0x8086\n", "0x070002\n"))));
        assert!(!amt_on(&["8e6a6715-9abc-4043-88ef-9e39c6f63e0f".into()], Some(("0x8086", "0x078000"))));
        assert!(!amt_on(&[], None));
    }
}
