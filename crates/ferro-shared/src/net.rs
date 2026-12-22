//! The home network as this PC sees it: its addresses there, and which
//! network it is.

use std::net::Ipv4Addr;

/// One of this PC's IPv4 addresses on a home network (not the VPN's, not
/// loopback).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lan {
    pub iface: String,
    pub addr: Ipv4Addr,
    pub broadcast: Ipv4Addr,
}

/// Interfaces that are tunnels, never the home network.
fn is_tunnel(name: &str) -> bool {
    if ["wg", "tun", "tap", "ppp", "virbr", "docker", "veth", "br-", "lo"].iter().any(|p| name.starts_with(p)) {
        return true;
    }
    // A VPN can be called anything: a home network's interface is Ethernet
    // or Wi-Fi (type 1); WireGuard's has none (65534), tun's and ppp's
    // their own.
    std::fs::read_to_string(format!("/sys/class/net/{name}/type")).is_ok_and(|t| t.trim() != "1")
}

/// Addresses a home network may have: private ones only, so nothing is
/// ever sent to, or taken from, the internet.
pub fn is_private(a: Ipv4Addr) -> bool {
    a.is_private() || a.is_link_local()
}

pub fn lans() -> Vec<Lan> {
    let mut out = Vec::new();
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list we free below.
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 {
        return out;
    }
    let mut p = ifap;
    while !p.is_null() {
        // SAFETY: p walks the list getifaddrs gave.
        let ifa = unsafe { &*p };
        p = ifa.ifa_next;
        if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
            continue;
        }
        // SAFETY: a valid sockaddr; its family says what it is.
        if unsafe { (*ifa.ifa_addr).sa_family } as i32 != libc::AF_INET {
            continue;
        }
        let name = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }.to_string_lossy().into_owned();
        let up = ifa.ifa_flags & libc::IFF_UP as u32 != 0;
        if !up || is_tunnel(&name) || ifa.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
            continue;
        }
        let v4 = |sa: *const libc::sockaddr| -> Option<Ipv4Addr> {
            if sa.is_null() {
                return None;
            }
            // SAFETY: an AF_INET sockaddr.
            let sin = unsafe { &*(sa as *const libc::sockaddr_in) };
            Some(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)))
        };
        let Some(addr) = v4(ifa.ifa_addr) else { continue };
        if !is_private(addr) {
            continue;
        }
        let mask = v4(ifa.ifa_netmask).unwrap_or(Ipv4Addr::new(255, 255, 255, 0));
        let broadcast = Ipv4Addr::from(u32::from(addr) | !u32::from(mask));
        out.push(Lan { iface: name, addr, broadcast });
    }
    // SAFETY: freeing the list getifaddrs made.
    unsafe { libc::freeifaddrs(ifap) };
    out
}

/// Which network this is, as a short code: made from the router's own
/// hardware address (which stays the same, unlike its IP address), never
/// shown and never sent anywhere. `None` when there's no router.
pub fn network_id() -> Option<String> {
    home_network().map(|(id, _)| id)
}

/// The network's code (as [`network_id`]) and the interface it's on.
pub fn home_network() -> Option<(String, String)> {
    let routes = std::fs::read_to_string("/proc/net/route").ok()?;
    // The main table's default route: through the router, even with the
    // VPN on (wg-quick puts its own default in a table of its own).
    let mut gw = None;
    for line in routes.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() > 2 && f[1] == "00000000" && !is_tunnel(f[0]) {
            let g = u32::from_str_radix(f[2], 16).ok()?;
            gw = Some((f[0].to_owned(), Ipv4Addr::from(u32::from_be(g))));
            break;
        }
    }
    let (iface, gw) = gw?;
    let arp = std::fs::read_to_string("/proc/net/arp").ok()?;
    for line in arp.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 6 && f[0] == gw.to_string() && f[5] == iface && f[3] != "00:00:00:00:00:00" {
            let d = ring::digest::digest(&ring::digest::SHA256, format!("ferro-shared home {}", f[3]).as_bytes());
            return Some((d.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect(), iface));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_only() {
        assert!(is_private("192.168.1.4".parse().unwrap()));
        assert!(is_private("10.0.0.2".parse().unwrap()));
        assert!(is_private("172.20.1.1".parse().unwrap()));
        assert!(!is_private("8.8.8.8".parse().unwrap()));
        assert!(!is_private("100.64.0.1".parse().unwrap()));
        assert!(is_tunnel("wg0"));
        assert!(!is_tunnel("wlan0"));
        assert!(!is_tunnel("enp3s0"));
    }
}
