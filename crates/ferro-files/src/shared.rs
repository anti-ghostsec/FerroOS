//! Sharing a folder on the Shared Drive (ferro-shared) from its right-click
//! menu, and stopping. ferro-shared does it; this only asks.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TOOL: &str = "/usr/local/bin/ferro-shared";

pub fn installed() -> bool {
    Path::new(TOOL).exists()
}

fn shares_file() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default();
    base.join("ferro/shared/shares")
}

/// The name a folder is shared by, if it's shared (the shares file's lines:
/// `ro|rw`, name, folder, a tab between).
pub fn name_in(shares: &str, folder: &Path) -> Option<String> {
    shares.lines().find_map(|l| {
        let f: Vec<&str> = l.splitn(3, '\t').collect();
        (f.len() == 3 && Path::new(f[2]) == folder).then(|| f[1].to_owned())
    })
}

pub fn name_of(folder: &Path) -> Option<String> {
    let real = std::fs::canonicalize(folder).ok()?;
    name_in(&std::fs::read_to_string(shares_file()).ok()?, &real)
}

/// Inside the Shared Drive itself: not shared again from there.
pub fn in_drive(path: &Path) -> bool {
    let run = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_default();
    !run.as_os_str().is_empty() && path.starts_with(run.join("Shared Drive"))
}

fn ask(args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let o = Command::new(TOOL)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|_| "The Shared Drive isn't installed.".to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().trim_start_matches("ferro-shared: ").to_owned())
    }
}

/// Shares the folder read-only (Settings > Shared Drive lets others change it).
pub fn share(folder: &Path) -> Result<String, String> {
    ask(&[std::ffi::OsStr::new("share"), folder.as_os_str()])?;
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(format!("'{name}' is on the Shared Drive now, read-only (Settings > Shared Drive to let others change it)."))
}

pub fn stop(folder: &Path) -> Result<String, String> {
    let name = name_of(folder).ok_or("That folder isn't shared.")?;
    ask(&[std::ffi::OsStr::new("unshare"), std::ffi::OsStr::new(&name)])?;
    Ok(format!("'{name}' isn't on the Shared Drive any more."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_shared_folder() {
        let s = "ro\tMovies\t/home/a/Movies\nrw\tPics\t/home/a/My Pictures\n";
        assert_eq!(name_in(s, Path::new("/home/a/My Pictures")).as_deref(), Some("Pics"));
        assert_eq!(name_in(s, Path::new("/home/a/Music")), None);
    }
}
