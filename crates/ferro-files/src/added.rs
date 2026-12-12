//! Folders added to the places down the left (a folder's right-click menu:
//! Add to the side), as Windows' Quick access has them. Kept in
//! ~/.config/ferro/places.conf, written only when one is added, renamed or
//! removed: a line each, the name shown on the side, a tab, the folder.

use std::path::{Path, PathBuf};

/// More than this many aren't added (the side has room for so many).
pub const MOST: usize = 30;
/// A name on the side, at most this many letters.
pub const NAME_ROOM: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub label: String,
    pub path: PathBuf,
}

fn file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config").join("ferro").join("places.conf"))
}

/// What the file says: lines it can't read are left out.
pub fn parse(text: &str) -> Vec<Added> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .filter(|(label, path)| !label.trim().is_empty() && path.starts_with('/'))
        .map(|(label, path)| Added { label: label.trim().to_owned(), path: PathBuf::from(path) })
        .take(MOST)
        .collect()
}

/// What the file is to say.
pub fn text(list: &[Added]) -> String {
    let mut out = String::from("# Folders added to File Explorer's side (Add to the side): name, a tab, folder\n");
    for a in list {
        out.push_str(&format!("{}\t{}\n", a.label, a.path.display()));
    }
    out
}

pub fn load() -> Vec<Added> {
    file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| parse(&t)).unwrap_or_default()
}

/// Written whole, then put in place: never half a file.
fn save(list: &[Added]) -> Result<(), String> {
    let f = file().ok_or("There's no home folder to keep the list in.")?;
    let dir = f.parent().ok_or("No folder for the list.")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't keep the list: {e}"))?;
    let tmp = dir.join(".places.conf.new");
    std::fs::write(&tmp, text(list)).and_then(|()| std::fs::rename(&tmp, &f)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Couldn't keep the list: {e}")
    })
}

pub fn has(list: &[Added], path: &Path) -> bool {
    list.iter().any(|a| a.path == path)
}

/// `list` with `path` added at its end, named as the folder is.
pub fn with(list: &[Added], path: &Path) -> Result<Vec<Added>, String> {
    let Some(text) = path.to_str().filter(|t| t.starts_with('/') && !t.contains(['\t', '\n', '\r'])) else {
        return Err("That folder's name has letters the list can't keep.".into());
    };
    if has(list, path) {
        return Err("It's on the side already.".into());
    }
    if list.len() >= MOST {
        return Err(format!("The side has {MOST} folders added already: remove one first."));
    }
    let name = path.file_name().map_or_else(|| text.to_owned(), |n| n.to_string_lossy().into_owned());
    let mut out = list.to_vec();
    out.push(Added { label: name.chars().take(NAME_ROOM).collect(), path: PathBuf::from(text) });
    Ok(out)
}

/// `list` with `path` shown as `name` (the folder itself keeps its name).
pub fn renamed(list: &[Added], path: &Path, name: &str) -> Result<Vec<Added>, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Type a name for it.".into());
    }
    if name.contains(['\t', '\n', '\r']) || name.starts_with('#') {
        return Err("A name can't have tabs or start with #.".into());
    }
    if name.chars().count() > NAME_ROOM {
        return Err(format!("A name has at most {NAME_ROOM} letters."));
    }
    let mut out = list.to_vec();
    let a = out.iter_mut().find(|a| a.path == path).ok_or("It's not on the side any more.")?;
    a.label = name.to_owned();
    Ok(out)
}

/// The one shown on the side next to `path`, above it (`up`) or below:
/// where it would move to. Ones not shown (a drive not there) are passed by.
fn neighbour(list: &[Added], path: &Path, up: bool, shown: impl Fn(&Path) -> bool) -> Option<(usize, usize)> {
    let i = list.iter().position(|a| a.path == path)?;
    let j = if up { (0..i).rev().find(|&j| shown(&list[j].path))? } else { (i + 1..list.len()).find(|&j| shown(&list[j].path))? };
    Some((i, j))
}

/// Whether `path` can move up (or down) the side.
pub fn can_move(list: &[Added], path: &Path, up: bool, shown: impl Fn(&Path) -> bool) -> bool {
    neighbour(list, path, up, shown).is_some()
}

/// `list` with `path` and the one shown next to it changing places.
pub fn moved(list: &[Added], path: &Path, up: bool, shown: impl Fn(&Path) -> bool) -> Result<Vec<Added>, String> {
    let (i, j) = neighbour(list, path, up, shown).ok_or(if up { "It's at the top already." } else { "It's at the bottom already." })?;
    let mut out = list.to_vec();
    out.swap(i, j);
    Ok(out)
}

pub fn without(list: &[Added], path: &Path) -> Vec<Added> {
    list.iter().filter(|a| a.path != path).cloned().collect()
}

/// Changes the list as `change` says and keeps it.
pub fn change(change: impl FnOnce(&[Added]) -> Result<Vec<Added>, String>) -> Result<(), String> {
    save(&change(&load())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_and_read_back() {
        let list = with(&[], Path::new("/home/a/Comics")).unwrap();
        let list = with(&list, Path::new("/media/b/My Stuff")).unwrap();
        assert_eq!(list[0], Added { label: "Comics".into(), path: "/home/a/Comics".into() });
        assert_eq!(parse(&text(&list)), list);
        let list = renamed(&list, Path::new("/media/b/My Stuff"), "  Stuff  ").unwrap();
        assert_eq!(list[1].label, "Stuff");
        assert_eq!(list[1].path, PathBuf::from("/media/b/My Stuff"));
        assert_eq!(without(&list, Path::new("/home/a/Comics")), vec![list[1].clone()]);
    }

    #[test]
    fn what_is_refused() {
        let list = with(&[], Path::new("/home/a/Comics")).unwrap();
        assert!(with(&list, Path::new("/home/a/Comics")).is_err(), "twice");
        assert!(with(&[], Path::new("/home/a/tab\there")).is_err(), "a tab in the path");
        assert!(with(&[], Path::new("/home/a/line\nbreak")).is_err(), "a line break");
        assert!(with(&[], Path::new("relative")).is_err(), "not a whole path");
        assert!(renamed(&list, Path::new("/home/a/Comics"), "  ").is_err(), "no name");
        assert!(renamed(&list, Path::new("/home/a/Comics"), "a\tb").is_err(), "a tab");
        assert!(renamed(&list, Path::new("/home/a/Comics"), "#x").is_err(), "a comment");
        assert!(renamed(&list, Path::new("/home/a/Comics"), &"x".repeat(NAME_ROOM + 1)).is_err(), "too long");
        assert!(renamed(&list, Path::new("/elsewhere"), "x").is_err(), "not on the side");
        let full: Vec<Added> = (0..MOST).map(|i| Added { label: format!("{i}"), path: format!("/f{i}").into() }).collect();
        assert!(with(&full, Path::new("/one-more")).is_err(), "full");
    }

    #[test]
    fn moving_up_and_down() {
        let list: Vec<Added> = ["/a", "/gone", "/b", "/c"].iter().map(|p| Added { label: p[1..].into(), path: p.into() }).collect();
        let shown = |p: &Path| p != Path::new("/gone");
        let order = |l: &[Added]| l.iter().map(|a| a.label.clone()).collect::<Vec<_>>().join(" ");
        assert!(!can_move(&list, Path::new("/a"), true, shown), "the first can't go up");
        assert!(!can_move(&list, Path::new("/c"), false, shown), "the last can't go down");
        // Past the one not shown: /b and /a change places.
        assert_eq!(order(&moved(&list, Path::new("/b"), true, shown).unwrap()), "b gone a c");
        assert_eq!(order(&moved(&list, Path::new("/a"), false, shown).unwrap()), "b gone a c");
        assert_eq!(order(&moved(&list, Path::new("/b"), false, shown).unwrap()), "a gone c b");
        assert!(moved(&list, Path::new("/a"), true, shown).is_err());
        assert!(moved(&list, Path::new("/nowhere"), true, shown).is_err());
    }

    #[test]
    fn a_damaged_file_still_reads() {
        let got = parse("# comment\nno tab here\n\t/no/name\nName\trelative\nGood\t/home/a/Good\n");
        assert_eq!(got, vec![Added { label: "Good".into(), path: "/home/a/Good".into() }]);
    }
}
