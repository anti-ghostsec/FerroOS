//! The programs whose notifications don't pop up in the corner (they still
//! go in the list). dunst does the holding back, from rules in the person's
//! own settings: `~/.config/dunst/dunstrc.d/60-ferro-off.conf`, there only
//! while a program is off.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const RULES: &str = "60-ferro-off.conf";
/// How a rule's line with the program's name as it is begins.
const NAMED: &str = "# off: ";

pub struct Off {
    /// The person's settings folder for dunst.
    own: PathBuf,
    /// The system's.
    system: PathBuf,
}

/// A name on one line, as it's kept.
fn kept(app: &str) -> String {
    app.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// The pattern dunst knows it by: what would mean something to it (or end
/// the setting early) stands for any one letter.
fn pattern(app: &str) -> String {
    kept(app).chars().map(|c| if "*[]\\\"".contains(c) { '?' } else { c }).collect()
}

impl Off {
    pub fn here() -> Option<Off> {
        let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let config = var("XDG_CONFIG_HOME").filter(|p| p.is_absolute()).or_else(|| Some(var("HOME")?.join(".config")))?;
        Some(Off { own: config.join("dunst"), system: "/etc/xdg/dunst".into() })
    }

    fn rules(&self) -> PathBuf {
        self.own.join("dunstrc.d").join(RULES)
    }

    pub fn apps(&self) -> Vec<String> {
        let text = fs::read_to_string(self.rules()).unwrap_or_default();
        text.lines().filter_map(|l| l.strip_prefix(NAMED)).map(str::to_owned).collect()
    }

    #[cfg(test)]
    fn has(&self, app: &str) -> bool {
        self.apps().contains(&kept(app))
    }

    /// Turns `app`'s pop-ups off, or on again.
    pub fn set(&self, app: &str, off: bool) -> io::Result<()> {
        let mut apps = self.apps();
        apps.retain(|a| *a != kept(app));
        if off {
            apps.push(kept(app));
        }
        if apps.is_empty() {
            return self.clear();
        }
        self.follow_system()?;
        let mut text = "# Programs whose notifications don't pop up. Change them in Notifications (Windows+N), Apps...\n".to_owned();
        for (n, a) in apps.iter().enumerate() {
            text += &format!("\n{NAMED}{a}\n[ferro-off-{n}]\n    appname = \"{}\"\n    skip_display = yes\n", pattern(a));
        }
        let new = self.rules().with_extension("new");
        fs::write(&new, text)?;
        fs::rename(new, self.rules())
    }

    /// dunst reads one folder's settings only. Someone with none of their own
    /// has the system's there too, as links, so its updates still count.
    fn follow_system(&self) -> io::Result<()> {
        fs::create_dir_all(self.own.join("dunstrc.d"))?;
        let own = self.own.join("dunstrc");
        if own.symlink_metadata().is_ok() && !self.ours(&own) {
            return Ok(());
        }
        for (link, to) in self.links()? {
            if link.symlink_metadata().is_err() {
                std::os::unix::fs::symlink(to, link)?;
            }
        }
        Ok(())
    }

    /// Each link, and what in the system's settings it's to.
    fn links(&self) -> io::Result<Vec<(PathBuf, PathBuf)>> {
        let mut links = Vec::new();
        for entry in fs::read_dir(self.system.join("dunstrc.d")).into_iter().flatten() {
            let to = entry?.path();
            if to.extension().is_some_and(|e| e == "conf") {
                links.push((self.own.join("dunstrc.d").join(to.file_name().unwrap_or_default()), to));
            }
        }
        // Last: with it there, the rest count.
        links.push((self.own.join("dunstrc"), self.system.join("dunstrc")));
        Ok(links)
    }

    /// A link made here.
    fn ours(&self, link: &Path) -> bool {
        fs::read_link(link).is_ok_and(|to| to.starts_with(&self.system))
    }

    /// None off any more: what was made here goes, and nothing else.
    fn clear(&self) -> io::Result<()> {
        let mut made = vec![self.own.join("dunstrc")];
        made.extend(fs::read_dir(self.own.join("dunstrc.d")).into_iter().flatten().flatten().map(|e| e.path()));
        for link in made.iter().filter(|l| self.ours(l)) {
            fs::remove_file(link)?;
        }
        match fs::remove_file(self.rules()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        // (These stay if there's anything else in them.)
        let _ = fs::remove_dir(self.own.join("dunstrc.d"));
        let _ = fs::remove_dir(&self.own);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> (PathBuf, Off) {
        let dir = std::env::temp_dir().join(format!("ferro-off-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let system = dir.join("system");
        fs::create_dir_all(system.join("dunstrc.d")).unwrap();
        fs::write(system.join("dunstrc"), "a").unwrap();
        fs::write(system.join("dunstrc.d/50-ferro.conf"), "b").unwrap();
        (dir.clone(), Off { own: dir.join("own/dunst"), system })
    }

    #[test]
    fn off_and_on_again_leaves_nothing() {
        let (dir, off) = place("plain");
        off.set("Mail", true).unwrap();
        off.set("Mail", true).unwrap();
        off.set("a \"b\" *[c]\\\nd;#", true).unwrap();
        assert_eq!(off.apps(), ["Mail", "a \"b\" *[c]\\?d;#"]);
        assert!(off.has("Mail") && off.has("a \"b\" *[c]\\\nd;#") && !off.has("mail"));
        let rules = fs::read_to_string(off.rules()).unwrap();
        assert!(rules.contains("[ferro-off-0]\n    appname = \"Mail\"\n    skip_display = yes\n"), "{rules}");
        assert!(rules.contains("appname = \"a ?b? ??c???d;#\"\n"), "{rules}");
        // The system's settings still count.
        assert_eq!(fs::read_to_string(off.own.join("dunstrc")).unwrap(), "a");
        assert_eq!(fs::read_to_string(off.own.join("dunstrc.d/50-ferro.conf")).unwrap(), "b");
        off.set("Mail", false).unwrap();
        assert!(!off.has("Mail") && off.own.join("dunstrc").exists());
        off.set("a \"b\" *[c]\\\nd;#", false).unwrap();
        assert!(!off.own.exists());
        off.set("never off", false).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn someones_own_settings_are_left_alone() {
        let (dir, off) = place("own");
        fs::create_dir_all(off.own.join("dunstrc.d")).unwrap();
        fs::write(off.own.join("dunstrc"), "mine").unwrap();
        fs::write(off.own.join("dunstrc.d/10-mine.conf"), "mine too").unwrap();
        off.set("Mail", true).unwrap();
        assert!(!off.own.join("dunstrc.d/50-ferro.conf").exists());
        off.set("Mail", false).unwrap();
        assert_eq!(fs::read_to_string(off.own.join("dunstrc")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(off.own.join("dunstrc.d/10-mine.conf")).unwrap(), "mine too");
        assert!(!off.rules().exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
