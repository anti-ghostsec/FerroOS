//! What Shared Drive keeps: this PC's key and name, the PCs paired with
//! it, the folders it shares and the networks marked as home. All in
//! `~/.config/ferro/shared`, readable by you alone, plain text but the key.
//! Nothing else is written anywhere: no logs, no history.

use std::fs;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("FERRO_SHARED_DIR") {
        return PathBuf::from(d);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/nonexistent"));
    base.join("ferro").join("shared")
}

/// Writes a file whole, readable by you alone: a new file renamed over the
/// old, so it's never half written.
pub fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    let tmp = dir.join(format!(".{}.new", path.file_name().and_then(|n| n.to_str()).unwrap_or("f")));
    {
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// A PC paired with this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// Its public key (Ed25519): the pairing itself.
    pub key: [u8; 32],
    /// A secret only the two PCs know, from pairing: a PC that hasn't got
    /// it gets no answer at all.
    pub secret: [u8; 32],
    pub name: String,
    /// Where it was last seen.
    pub addr: Option<SocketAddr>,
}

/// A folder this PC shares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    pub name: String,
    pub path: PathBuf,
    pub writable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub name: String,
    pub peers: Vec<Peer>,
    pub shares: Vec<Shared>,
    /// Networks marked as home (see `home.rs`).
    pub homes: Vec<String>,
    /// Shared Drive turned off.
    pub off: bool,
}

/// Names a PC or a shared folder may have: what shows in File Explorer.
pub fn check_display_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Type a name.".into());
    }
    if name.trim() != name {
        return Err("A name can't start or end with a space.".into());
    }
    if name.chars().count() > 60 {
        return Err("That name is too long (60 characters at most).".into());
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | '\t' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) || name == "." || name == ".."
    {
        return Err("A name can't have / \\ : * ? \" < > | in it.".into());
    }
    Ok(())
}

impl Config {
    pub fn load() -> Config {
        Config::load_from(&dir())
    }

    pub fn load_from(d: &Path) -> Config {
        let read = |n: &str| fs::read_to_string(d.join(n)).unwrap_or_default();
        let mut c = Config { name: read("name").trim().to_owned(), off: d.join("off").exists(), ..Default::default() };
        for line in read("peers").lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 3 {
                continue;
            }
            let (Some(key), Some(secret)) = (unhex::<32>(f[0]), unhex::<32>(f[1])) else { continue };
            // Where a PC was isn't kept (older versions did, in a fourth
            // field): it's found on the home network each time.
            c.peers.push(Peer { key, secret, name: f[2].to_owned(), addr: None });
        }
        for line in read("shares").lines() {
            let f: Vec<&str> = line.splitn(3, '\t').collect();
            if f.len() == 3 && check_display_name(f[1]).is_ok() {
                c.shares.push(Shared { writable: f[0] == "rw", name: f[1].to_owned(), path: PathBuf::from(f[2]) });
            }
        }
        c.homes = read("homes").lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
        c
    }

    pub fn save(&self) -> io::Result<()> {
        self.save_to(&dir())
    }

    pub fn save_to(&self, d: &Path) -> io::Result<()> {
        write_private(&d.join("name"), format!("{}\n", self.name).as_bytes())?;
        let mut peers = String::new();
        for p in &self.peers {
            peers += &format!("{}\t{}\t{}\n", hex(&p.key), hex(&p.secret), p.name);
        }
        write_private(&d.join("peers"), peers.as_bytes())?;
        let mut shares = String::new();
        for s in &self.shares {
            shares += &format!("{}\t{}\t{}\n", if s.writable { "rw" } else { "ro" }, s.name, s.path.display());
        }
        write_private(&d.join("shares"), shares.as_bytes())?;
        let mut homes = String::new();
        for h in &self.homes {
            homes += &format!("{h}\n");
        }
        write_private(&d.join("homes"), homes.as_bytes())?;
        if self.off {
            write_private(&d.join("off"), b"")?;
        } else {
            let _ = fs::remove_file(d.join("off"));
        }
        Ok(())
    }
}

/// This PC's key (PKCS#8 Ed25519), made the first time it's needed.
pub fn identity() -> io::Result<Vec<u8>> {
    identity_in(&dir())
}

pub fn identity_in(d: &Path) -> io::Result<Vec<u8>> {
    let path = d.join("key");
    if let Ok(k) = fs::read(&path) {
        if ring::signature::Ed25519KeyPair::from_pkcs8(&k).is_ok() {
            return Ok(k);
        }
    }
    let rng = ring::rand::SystemRandom::new();
    let k = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| io::Error::other("couldn't make a key"))?;
    write_private(&path, k.as_ref())?;
    Ok(k.as_ref().to_vec())
}

pub fn public_key(pkcs8: &[u8]) -> [u8; 32] {
    use ring::signature::KeyPair;
    let kp = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8).expect("a checked key");
    kp.public_key().as_ref().try_into().expect("Ed25519 keys are 32 bytes")
}

/// The first characters of a key, to tell PCs apart where it's needed.
pub fn short_id(key: &[u8; 32]) -> String {
    hex(&key[..4])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads() {
        let d = std::env::temp_dir().join(format!("ferro-shared-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let c = Config {
            name: "desktop PC".into(),
            peers: vec![Peer { key: [1; 32], secret: [2; 32], name: "laptop".into(), addr: Some("192.168.1.5:47310".parse().unwrap()) }],
            shares: vec![Shared { name: "Movies".into(), path: "/home/a/My Movies".into(), writable: false }],
            homes: vec!["abc".into()],
            off: false,
        };
        c.save_to(&d).unwrap();
        // All but where the laptop was: that isn't kept.
        let mut without = c.clone();
        without.peers[0].addr = None;
        assert_eq!(Config::load_from(&d), without);
        assert!(!fs::read_to_string(d.join("peers")).unwrap().contains("192.168"));
        let mode = fs::metadata(d.join("peers")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let k = identity_in(&d).unwrap();
        assert_eq!(identity_in(&d).unwrap(), k);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn names() {
        assert!(check_display_name("Movies").is_ok());
        assert!(check_display_name("a/b").is_err());
        assert!(check_display_name("..").is_err());
        assert!(check_display_name(" x").is_err());
        assert!(check_display_name("").is_err());
    }
}
