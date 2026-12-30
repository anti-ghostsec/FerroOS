//! `org.freedesktop.FileManager1`: how other programs ask for a folder to be
//! shown ("Show in folder" in a browser, an editor, a chat program). Without
//! it they look for GNOME's file manager, or hand the folder to the browser.
//!
//! The session bus starts `ferro-files --bus` when a program first asks. It
//! opens the folder in a File Explorer window of its own, and goes away once
//! nobody has asked for a while, so nothing stays in memory for it.

use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use ferro_bus::{call_daemon, connect, login, pad, put_text, read_message, text_list, unescaped, Message};

const NAME: &str = "org.freedesktop.FileManager1";
/// How long it waits for another request before it ends.
const IDLE: Duration = Duration::from_secs(10);
/// The most windows one request opens.
const MOST: usize = 8;

const INTROSPECTION: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="org.freedesktop.FileManager1">
    <method name="ShowFolders"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
    <method name="ShowItems"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
    <method name="ShowItemProperties"><arg type="as" name="URIs" direction="in"/><arg type="s" name="StartupId" direction="in"/></method>
  </interface>
</node>
"#;

/// The path a `file:` address is for (`file:///home/me/A%20folder`), or
/// `text` itself when it's a path already. `None`: some other address.
pub fn path_of(text: &str) -> Option<PathBuf> {
    let Some(rest) = text.strip_prefix("file:") else {
        let scheme = text.split_once(':').is_some_and(|(s, _)| s.len() > 1 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)));
        return (!scheme || Path::new(text).exists()).then(|| PathBuf::from(text));
    };
    let path = match rest.strip_prefix("//") {
        // After the computer's name, if one is given: this one or nobody's.
        Some(r) => {
            let slash = r.find('/')?;
            if !matches!(&r[..slash], "" | "localhost") {
                return None;
            }
            &r[slash..]
        }
        None => rest,
    };
    let out = unescaped(path);
    (out.first() == Some(&b'/') && !out.contains(&0)).then(|| PathBuf::from(std::ffi::OsString::from_vec(out)))
}

/// The windows to open for a request: the program, and what it's to show.
/// Several files in one folder are one window, with the first selected.
fn windows(member: &str, uris: &[String]) -> Vec<(&'static str, PathBuf)> {
    let program = if member == "ShowItemProperties" { "ferro-properties" } else { "ferro-files" };
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for path in uris.iter().filter_map(|u| path_of(u)).filter(|p| p.is_absolute()) {
        let group = if member == "ShowItems" { path.parent().unwrap_or(&path).to_path_buf() } else { path.clone() };
        if out.len() < MOST && !folders.contains(&group) {
            folders.push(group);
            // A folder asked for as an item is shown where it is, selected.
            out.push((program, path));
        }
    }
    out
}

/// Answers requests until none has come for a while.
pub fn serve() -> std::io::Result<()> {
    let mut bus = connect()?;
    bus.set_read_timeout(Some(IDLE))?;
    login(&mut bus)?;
    let mut serial = 0u32;
    let mut send = |bus: &mut UnixStream, m: Message| -> std::io::Result<()> {
        serial += 1;
        bus.write_all(&m.bytes(serial))
    };
    send(&mut bus, call_daemon("org.freedesktop.DBus", "Hello", "", Vec::new()))?;
    let mut ask = Vec::new();
    put_text(&mut ask, NAME);
    pad(&mut ask, 4);
    ask.extend(4u32.to_le_bytes()); // Not queued behind another file manager.
    send(&mut bus, call_daemon("org.freedesktop.DBus", "RequestName", "su", ask))?;

    let mut last = std::time::Instant::now();
    loop {
        let call = match read_message(&mut bus) {
            Ok(m) => m,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        // Signals and answers to our own two calls don't count as asking.
        if call.kind != 1 {
            // "Someone has the name already" (3): this one isn't needed.
            if call.kind == 2 && call.reply_to == Some(2) && call.body.first() == Some(&3) {
                return Ok(());
            }
            if last.elapsed() > IDLE {
                return Ok(());
            }
            continue;
        }
        last = std::time::Instant::now();
        let member = call.member.as_deref().unwrap_or("");
        let mut answer = Message { kind: 2, destination: call.sender.clone(), reply_to: Some(call.serial), ..Message::default() };
        match (call.interface.as_deref().unwrap_or(NAME), member) {
            (NAME, "ShowFolders" | "ShowItems" | "ShowItemProperties") => match text_list(&call.body, call.big_endian) {
                Some(uris) => {
                    for (program, path) in windows(member, &uris) {
                        open(program, (member == "ShowItems").then_some("--select"), &path);
                    }
                }
                None => refuse(&mut answer, "org.freedesktop.DBus.Error.InvalidArgs", "A list of addresses is needed"),
            },
            ("org.freedesktop.DBus.Introspectable", "Introspect") => {
                answer.signature = "s";
                put_text(&mut answer.body, INTROSPECTION);
            }
            ("org.freedesktop.DBus.Peer", "Ping") => {}
            _ => refuse(&mut answer, "org.freedesktop.DBus.Error.UnknownMethod", "File Explorer doesn't do that"),
        }
        if call.flags & 1 == 0 {
            send(&mut bus, answer)?;
        }
    }
}

fn refuse(answer: &mut Message, error: &str, why: &str) {
    answer.kind = 3;
    answer.error = Some(error.into());
    answer.signature = "s";
    put_text(&mut answer.body, why);
}

fn open(program: &str, flag: Option<&str>, path: &Path) {
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(program))).filter(|p| p.exists());
    let mut c = Command::new(beside.unwrap_or_else(|| program.into()));
    match c.args(flag).arg(path).stdin(Stdio::null()).spawn() {
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(e) => eprintln!("ferro-files: {program}: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_paths() {
        assert_eq!(path_of("file:///home/me/A%20folder%2f"), Some("/home/me/A folder/".into()));
        assert_eq!(path_of("file://localhost/tmp"), Some("/tmp".into()));
        assert_eq!(path_of("file:/tmp/50%"), Some("/tmp/50%".into()));
        assert_eq!(path_of("/tmp/a:b"), Some("/tmp/a:b".into()));
        assert_eq!(path_of(r"C:\Users"), Some(r"C:\Users".into()));
        for no in ["file://elsewhere/tmp", "https://example.org/", "file://", "file:///a%00b", "mailto:x"] {
            assert_eq!(path_of(no), None, "{no}");
        }
    }

    #[test]
    fn one_window_for_a_folders_files() {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let two = list(&["file:///a/one", "file:///a/two", "file:///b/three", "https://x.org/"]);
        assert_eq!(windows("ShowItems", &two), [("ferro-files", "/a/one".into()), ("ferro-files", "/b/three".into())]);
        assert_eq!(windows("ShowFolders", &two).len(), 3);
        assert_eq!(windows("ShowItemProperties", &two)[0].0, "ferro-properties");
        let many: Vec<String> = (0..50).map(|i| format!("file:///f{i}")).collect();
        assert_eq!(windows("ShowFolders", &many).len(), MOST);
    }
}
