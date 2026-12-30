//! The programs on the Start menu: every installed program that describes
//! itself with a `.desktop` file, which is how Debian packages (and Steam,
//! and Steam's games) announce themselves.

/// One Start menu entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub name: String,
    /// The command line, ready for `sh -c`.
    pub exec: String,
    /// Wants a terminal window to run in.
    pub terminal: bool,
    pub category: String,
    /// The `.desktop` file it came from (for Properties and Uninstall).
    pub file: String,
}

pub const CATEGORIES: &[&str] = &["Accessories", "Internet", "Multimedia", "System Tools", "Development", "Games"];

pub fn category_icon(category: &str) -> ferro_gfx::icons::Icon {
    match category {
        "Internet" => ferro_gfx::icons::BROWSER,
        "Multimedia" => ferro_gfx::icons::SPEAKER,
        "System Tools" => ferro_gfx::icons::TASKMGR,
        "Development" => ferro_gfx::icons::TERMINAL,
        "Games" => ferro_gfx::icons::COMPUTER,
        _ => ferro_gfx::icons::FOLDER,
    }
}

/// Reads one `.desktop` file. `None` for entries that aren't programs to
/// show (hidden ones, links, folders).
pub fn parse_desktop(text: &str) -> Option<App> {
    let mut in_entry = false;
    let (mut name, mut exec, mut terminal, mut raw_cat) = (None, None, false, String::new());
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "Name" => name = Some(value.to_owned()),
            "Exec" => exec = Some(strip_field_codes(value)),
            "Terminal" => terminal = value == "true",
            "Categories" => raw_cat = value.to_lowercase(),
            "Type" if value != "Application" => return None,
            "NoDisplay" | "Hidden" if value == "true" => return None,
            _ => {}
        }
    }
    let (name, exec) = (name?, exec?);
    let name_low = name.to_lowercase();
    let category = if raw_cat.contains("game") || name_low.contains("steam") {
        "Games".to_string()
    } else if raw_cat.contains("network")
        || raw_cat.contains("webbrowser")
        || raw_cat.contains("email")
        || raw_cat.contains("chat")
        || raw_cat.contains("irc")
        || name_low.contains("browser")
        || name_low.contains("wisp")
        || name_low.contains("librewolf")
        || name_low.contains("firefox")
        || name_low.contains("tor")
    {
        "Internet".to_string()
    } else if raw_cat.contains("audiovideo")
        || raw_cat.contains("audio")
        || raw_cat.contains("video")
        || raw_cat.contains("player")
        || raw_cat.contains("recorder")
        || name_low.contains("mpv")
        || name_low.contains("media")
        || name_low.contains("volume")
    {
        "Multimedia".to_string()
    } else if raw_cat.contains("system")
        || raw_cat.contains("settings")
        || raw_cat.contains("packagemanager")
        || raw_cat.contains("monitor")
        || name_low.contains("task manager")
        || name_low.contains("install")
        || name_low.contains("add programs")
        || name_low.contains("command prompt")
        || name_low.contains("veracrypt")
    {
        "System Tools".to_string()
    } else if raw_cat.contains("development") || raw_cat.contains("ide") {
        "Development".to_string()
    } else {
        "Accessories".to_string()
    };
    (!name.is_empty() && !exec.is_empty()).then_some(App { name, exec, terminal, category, file: String::new() })
}

// `%f`, `%U` and the like stand for files to open; started from the menu
// there are none.
use ferro_associations::strip_field_codes;

/// The programs hidden from the Start menu (its right-click Hide), by
/// their `.desktop` file's name, one a line in ~/.config/ferro/start-hidden.
/// Nothing installed is changed: Show Hidden Programs empties the list.
fn hidden_list() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/ferro/start-hidden"))
}

pub fn hidden() -> std::collections::HashSet<String> {
    hidden_list()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The name a program is hidden by: its `.desktop` file's, without the folder.
pub fn hide_key(file: &str) -> String {
    file.rsplit('/').next().unwrap_or(file).to_owned()
}

pub fn hide(file: &str) {
    let Some(path) = hidden_list() else { return };
    let mut list = hidden();
    list.insert(hide_key(file));
    let mut lines: Vec<String> = list.into_iter().collect();
    lines.sort();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, lines.join("\n") + "\n");
}

pub fn show_all_hidden() {
    if let Some(path) = hidden_list() {
        let _ = std::fs::remove_file(path);
    }
}

/// `apps` without the hidden ones.
pub fn visible(apps: Vec<App>, hidden: &std::collections::HashSet<String>) -> Vec<App> {
    apps.into_iter().filter(|a| !hidden.contains(&hide_key(&a.file))).collect()
}

/// Every program in `dirs`, by name. Later directories don't override
/// earlier ones (a user's own entry wins over the system's).
pub fn installed<P: AsRef<std::path::Path>>(dirs: &[P]) -> Vec<App> {
    let overrides = load_categories();
    let mut seen = std::collections::HashSet::new();
    let mut apps = Vec::new();
    for (at, dir) in dirs.iter().enumerate() {
        for entry in std::fs::read_dir(dir.as_ref()).into_iter().flatten().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if !file.ends_with(".desktop") || seen.contains(&file) {
                continue;
            }
            let app = std::fs::read_to_string(entry.path()).ok().and_then(|t| parse_desktop(&t));
            if app.as_ref().is_some_and(|a| ferro_share::stands_aside(&a.exec, &entry.file_name(), dirs, at)) {
                continue;
            }
            seen.insert(file.clone());
            if let Some(mut app) = app {
                app.file = entry.path().to_string_lossy().into_owned();
                if let Some(c) = overrides.get(&file) {
                    app.category = c.clone();
                }
                apps.push(app);
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.name == b.name);
    apps
}

/// Where the Start menu folders chosen in a program's Properties are kept:
/// `name.desktop=Category`, one a line.
pub fn categories_path() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config/ferro/start-menu.conf"))
}

/// The Start menu folder chosen for each program, by `.desktop` file name.
pub fn load_categories() -> std::collections::HashMap<String, String> {
    let text = categories_path().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    parse_categories(&text)
}

fn parse_categories(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(f, c)| (f.trim().to_owned(), c.trim().to_owned()))
        .filter(|(f, c)| f.ends_with(".desktop") && CATEGORIES.contains(&c.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dead_shortcut_doesnt_hide_the_systems() {
        let base = std::env::temp_dir().join(format!("ferro-wm-aside-{}", std::process::id()));
        let dirs = [base.join("own"), base.join("system")];
        for (dir, exec) in dirs.iter().zip(["python3 /no/such/folio.py %F", "folio %F"]) {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("folio.desktop"), format!("[Desktop Entry]\nType=Application\nName=Folio\nExec={exec}\n")).unwrap();
        }
        let apps = installed(&dirs);
        assert_eq!(apps.len(), 1);
        assert!(apps[0].file.starts_with(dirs[1].to_str().unwrap()), "{}", apps[0].file);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn hidden_programs_are_left_out() {
        let app = |name: &str, file: &str| App { name: name.into(), exec: "x".into(), terminal: false, category: String::new(), file: file.into() };
        let apps = vec![app("picom", "/usr/share/applications/picom.desktop"), app("Geany", "/usr/share/applications/geany.desktop")];
        let hidden: std::collections::HashSet<String> = [hide_key("/usr/share/applications/picom.desktop")].into_iter().collect();
        let names: Vec<String> = visible(apps, &hidden).into_iter().map(|a| a.name).collect();
        assert_eq!(names, ["Geany"]);
        assert_eq!(hide_key("/a/b/c.desktop"), "c.desktop");
    }

    #[test]
    fn reads_a_program() {
        let app = parse_desktop("[Desktop Entry]\nType=Application\nName=Steam\nName[de]=Dampf\nExec=/usr/games/steam %U\nTerminal=false\n\n[Desktop Action Library]\nName=Library\nExec=steam steam://open/games\n").unwrap();
        assert_eq!(
            app,
            App { name: "Steam".into(), exec: "/usr/games/steam".into(), terminal: false, category: "Games".into(), file: String::new() }
        );
    }

    #[test]
    fn skips_what_is_not_a_program_to_show() {
        assert_eq!(parse_desktop("[Desktop Entry]\nType=Application\nName=Helper\nExec=helper\nNoDisplay=true\n"), None);
        assert_eq!(parse_desktop("[Desktop Entry]\nType=Link\nName=Site\nURL=https://example.org\n"), None);
        assert_eq!(parse_desktop("[Desktop Entry]\nName=Nothing to run\n"), None);
    }

    #[test]
    fn drops_file_placeholders() {
        assert_eq!(strip_field_codes("vim %F"), "vim");
        assert_eq!(strip_field_codes("sh -c \"echo 100%% %u\""), "sh -c \"echo 100% \"");
        let app = parse_desktop("[Desktop Entry]\nName=Top\nExec=htop\nTerminal=true\n").unwrap();
        assert!(app.terminal);
    }

    #[test]
    fn parses_xdg_categories() {
        let browser = parse_desktop("[Desktop Entry]\nType=Application\nName=Wisp\nExec=wisp %U\nCategories=Network;WebBrowser;\n").unwrap();
        assert_eq!(browser.category, "Internet");

        let player = parse_desktop("[Desktop Entry]\nType=Application\nName=mpv\nExec=mpv\nCategories=AudioVideo;Audio;Video;Player;\n").unwrap();
        assert_eq!(player.category, "Multimedia");

        let geany = parse_desktop("[Desktop Entry]\nType=Application\nName=Geany\nExec=geany\nCategories=Development;IDE;\n").unwrap();
        assert_eq!(geany.category, "Development");

        let qview = parse_desktop("[Desktop Entry]\nType=Application\nName=qView\nExec=qview\nCategories=Graphics;Viewer;\n").unwrap();
        assert_eq!(qview.category, "Accessories");
    }

    #[test]
    fn chosen_folders_are_read_and_checked() {
        let c = parse_categories("geany.desktop=Games\nbad.txt=Games\nx.desktop=Nowhere\n  y.desktop = Internet \n");
        assert_eq!(c.get("geany.desktop").map(String::as_str), Some("Games"));
        assert_eq!(c.get("y.desktop").map(String::as_str), Some("Internet"));
        assert_eq!(c.len(), 2, "only real .desktop names and real folders");
    }
}
