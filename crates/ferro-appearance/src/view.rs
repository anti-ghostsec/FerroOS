//! What the Appearance / Display Properties dialog looks like and where its parts are.
//!
//! A classic Windows 95 Display Properties layout:
//! - Tabbed interface: [Background], [Screen Saver] and [Graphics].
//! - Monitor preview showing the current background wallpaper/color or screensaver.
//! - Wallpaper selector with next/previous buttons and logon screen option.
//! - Screensaver selector with Flying Stars, Matrix Rain, Digital Rain, Blank, or Custom scripts.
//! - Timeout adjustment and password protection toggle.
//! - Color palette presets (Teal, Dark Slate, Obsidian, Navy, Plum, Forest).
//! - Dark UI Mode toggle.
//! - Graphics: which graphics card draws the desktop, programs, and named
//!   programs (Wine on the second card, say), through ferro-gpu.
//! - Screen: its size, how big everything on it is, the desktop's icons, and
//!   other programs' text.
//! - OK, Cancel, Apply buttons.
//!
//! It's laid out at W x H and spread over whatever size the window has
//! (`room` says which parts take the extra; see ferro_ui::Fit).

use ferro_gfx::{color, ellipsize, text_width, Bands, Bevel, DecodedImage, Rect, Surface, Zones, GLYPH_H, GLYPH_W};
use ferro_ui::screens::{Choice, Showing, PERCENTS};
use ferro_ui::{button, default_button};
use std::time::{Duration, Instant};

pub const W: i32 = 380;
pub const H: i32 = 410;
/// How wide it opens: the tabs with room to breathe.
pub const OPENS_W: i32 = 440;

/// The desktop's icons, as the window manager takes them (its ICON_SIZES).
pub const ICON_SIZES: [(i32, &str); 4] = [(16, "Small"), (32, "Normal"), (48, "Large"), (64, "Extra large")];
/// How big other programs' text can be made, in percent.
pub const TEXT_SIZES: [i32; 8] = [80, 90, 100, 110, 125, 150, 175, 200];
/// How long a new screen size waits to be kept.
pub const ASK_FOR: Duration = Duration::from_secs(15);

/// The active title bar's colours (Windows tab); None is the theme's own.
pub const TITLE_COLORS: [(&str, Option<u32>); 9] = [
    ("Default", None),
    ("Brown", Some(0x6B3E1F)),
    ("Maroon", Some(0x7A1010)),
    ("Forest", Some(0x1F5A2E)),
    ("Teal", Some(0x006666)),
    ("Plum", Some(0x5A1A5A)),
    ("Slate", Some(0x3A4A5A)),
    ("Charcoal", Some(0x303030)),
    ("Olive", Some(0x55551F)),
];

/// The window border's colours; None is the theme's grey.
pub const BORDER_COLORS: [(&str, Option<u32>); 6] = [
    ("Default", None),
    ("Tan", Some(0xC8B08A)),
    ("Brown", Some(0x7A5634)),
    ("Olive", Some(0x8A8A5A)),
    ("Slate", Some(0x5A6672)),
    ("Charcoal", Some(0x3A3A3A)),
];

pub const PRESET_COLORS: [(&str, u32); 6] =
    [("Teal", 0x008080), ("Slate", 0x182026), ("Black", 0x000000), ("Navy", 0x000080), ("Plum", 0x550055), ("Forest", 0x005522)];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WallpaperItem {
    pub name: String,
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreensaverItem {
    pub name: String,
    pub mode: String, // "stars", "matrix", "rain", "blank", "custom"
    pub exec: Option<String>,
}

/// A graphics card, as `ferro-gpu list` numbers them: gpu0 has the monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuItem {
    pub pci: String,
    pub driver: String,
    pub monitor: bool,
    pub name: String,
}

/// A program given its own card: its name (or a pattern, wine*) and the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuRule {
    pub program: String,
    pub gpu: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    Color(u32),
    TitleColor(Option<u32>),
    BorderColor(Option<u32>),
    PrevWallpaper,
    NextWallpaper,
    BrowseWallpaper,
    BrowseLogonWallpaper,
    ToggleLogonWallpaper,
    ToggleDark,
    ToggleCompositor,
    ToggleSounds,
    PrevScreensaver,
    NextScreensaver,
    BrowseScreensaver,
    DecTimeout,
    IncTimeout,
    ToggleSsLock,
    PreviewScreensaver,
    OpenScreensaversFolder,
    PrevDesktopGpu,
    NextDesktopGpu,
    PrevAppsGpu,
    NextAppsGpu,
    SelectRule(usize),
    AddRule,
    RemoveRule,
    PrevRuleGpu,
    NextRuleGpu,
    /// A row of the Screen tab (`SCREEN_ROWS`), one step down or up.
    Screen(usize, i32),
    CustomSize,
    Ok,
    Cancel,
    Apply,
    Nothing,
}

pub struct State {
    pub tab: usize, // 0 = Background, 1 = Screen Saver, 2 = Graphics
    pub selected_color: u32,
    pub dark_mode: bool,
    /// Windows tab: the active title bar's and the border's colours (None:
    /// the theme's).
    pub title_color: Option<u32>,
    pub border_color: Option<u32>,
    /// Smooth drawing (picom, the compositor): VSync, no tearing, smooth
    /// dragging; off saves its memory.
    pub compositor: bool,
    /// System sounds (startup, errors, questions).
    pub sounds: bool,
    pub applied: bool,
    pub wallpapers: Vec<WallpaperItem>,
    pub selected_wallpaper: usize,
    pub logon_wallpaper: bool,
    pub cached_preview: Option<DecodedImage>,

    pub screensavers: Vec<ScreensaverItem>,
    pub selected_screensaver: usize,
    pub screensaver_timeout: u32, // minutes (1..=60)
    pub screensaver_lock: bool,
    /// Which of `controls` has the keyboard, if any (Tab moves it).
    pub focus: Option<usize>,

    pub gpus: Vec<GpuItem>,
    /// The desktop's card: None is automatic (the monitor's), else gpuN.
    pub gpu_desktop: Option<usize>,
    /// What the desktop's card was when the dialog opened (changing it asks
    /// ferro-gpu, as root, only when it was changed).
    pub gpu_desktop_saved: Option<usize>,
    /// Every program's card, unless a rule names it.
    pub gpu_apps: usize,
    pub gpu_rules: Vec<GpuRule>,
    pub gpu_rule_selected: Option<usize>,

    /// The screen as it is and as chosen here. None: its size can't be set.
    pub screen: Option<(Showing, Choice)>,
    /// How big the desktop's icons are, and other programs' text in percent.
    pub icon_size: i32,
    pub text_size: i32,
    /// Something to say about the screen, in red.
    pub screen_trouble: Option<&'static str>,
    /// A new screen size is showing, until then, unless it's kept.
    pub asking: Option<Instant>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            tab: 0,
            selected_color: 0x008080,
            dark_mode: false,
            title_color: None,
            border_color: None,
            compositor: false,
            sounds: false,
            applied: true,
            wallpapers: vec![WallpaperItem { name: "(None)".into(), path: None }],
            selected_wallpaper: 0,
            logon_wallpaper: false,
            cached_preview: None,

            screensavers: vec![
                ScreensaverItem { name: "(None)".into(), mode: "none".into(), exec: None },
                ScreensaverItem { name: "Flying Stars".into(), mode: "stars".into(), exec: None },
                ScreensaverItem { name: "Green Rain".into(), mode: "matrix".into(), exec: None },
                ScreensaverItem { name: "Digital Rain".into(), mode: "rain".into(), exec: None },
                ScreensaverItem { name: "Creepy Maze".into(), mode: "maze".into(), exec: None },
                ScreensaverItem { name: "Blank Screen".into(), mode: "blank".into(), exec: None },
            ],
            selected_screensaver: 1, // default to Flying Stars
            screensaver_timeout: 5,
            screensaver_lock: true,
            focus: None,

            gpus: Vec::new(),
            gpu_desktop: None,
            gpu_desktop_saved: None,
            gpu_apps: 0,
            gpu_rules: Vec::new(),
            gpu_rule_selected: None,

            screen: None,
            icon_size: 32,
            text_size: 100,
            screen_trouble: None,
            asking: None,
        }
    }
}

/// The next of `all` after `now` going up (`by` 1) or down (-1), if any.
fn stepped<T: PartialOrd + Copy>(all: &[T], now: T, by: i32) -> Option<T> {
    if by > 0 {
        all.iter().copied().find(|v| *v > now)
    } else {
        all.iter().rev().copied().find(|v| *v < now)
    }
}

impl State {
    pub fn reload_preview(&mut self) {
        self.cached_preview = self.wallpapers.get(self.selected_wallpaper).and_then(|w| w.path.as_deref()).and_then(DecodedImage::load_from_file);
    }

    /// The Screen tab's choices, had the row's `<` or `>` been pressed. None:
    /// there's no more that way.
    fn screen_step(&self, row: usize, by: i32) -> Option<(Option<Choice>, i32, i32)> {
        let (mut choice, mut icons, mut text) = (self.screen.as_ref().map(|s| s.1), self.icon_size, self.text_size);
        match row {
            0 => {
                let (s, c) = self.screen.as_ref()?;
                choice = Some(self.sized(stepped(&s.sizes, c.size, by)?)?);
            }
            1 => {
                let (s, c) = self.screen.as_ref()?;
                let fits: Vec<i32> = PERCENTS.iter().copied().filter(|&p| c.at(p, s.most).is_some()).collect();
                choice = c.at(stepped(&fits, c.percent, by)?, s.most);
            }
            2 => icons = stepped(&ICON_SIZES.map(|s| s.0), icons, by)?,
            _ => text = stepped(&TEXT_SIZES, text, by)?,
        }
        Some((choice, icons, text))
    }

    /// The screen at `size`, everything on it as big as chosen if that still
    /// leaves room. None: more than the graphics card takes.
    pub fn sized(&self, size: (i32, i32)) -> Option<Choice> {
        let (s, c) = self.screen.as_ref()?;
        let plain = Choice { size, percent: 100 };
        (size.0 <= s.most.0 && size.1 <= s.most.1).then(|| plain.at(c.percent, s.most).unwrap_or(plain))
    }

    pub fn step_screen(&mut self, row: usize, by: i32) {
        let Some((choice, icons, text)) = self.screen_step(row, by) else { return };
        if let (Some(s), Some(c)) = (&mut self.screen, choice) {
            s.1 = c;
        }
        (self.icon_size, self.text_size, self.applied, self.screen_trouble) = (icons, text, false, None);
    }
}

// Geometry constants
const TABS: [(Rect, &str); 5] = [
    (Rect::new(8, 6, 84, 20), "Background"),
    (Rect::new(92, 6, 100, 20), "Screen Saver"),
    (Rect::new(192, 6, 68, 20), "Graphics"),
    (Rect::new(260, 6, 60, 20), "Windows"),
    (Rect::new(320, 6, 52, 20), "Screen"),
];
/// Which of them is the screen's.
pub const SCREEN_TAB: usize = 4;

/// What takes the room when the window's bigger than laid out, on each tab:
/// the tabs share it, then the boxes and the picture, and the buttons at the
/// bottom keep to the right.
pub fn room(tab: usize) -> (Zones<'static>, Bands<'static>) {
    const TOP: (i32, Bands) = (0, &[(18, 82), (102, 182), (202, 250), (270, 310), (330, 362)]);
    const FOOT: (i32, Bands) = (365, &[(20, 100)]);
    const SWATCHES: Bands = &[(70, 125), (185, 240), (300, 355)];
    const PICTURE: Bands = &[(40, 140)];
    match tab {
        0 => (&[TOP, (26, &[(100, 280)]), (170, &[(120, 200)]), (238, SWATCHES), (295, &[(210, 235)]), FOOT], PICTURE),
        1 => (&[TOP, (26, &[(100, 280)]), (170, &[(120, 200)]), (205, &[(300, 340)]), FOOT], PICTURE),
        2 => (&[TOP, (26, &[(120, 280)]), (165, &[(150, 235)]), (272, &[(190, 203)]), FOOT], &[(186, 268)]),
        3 => (&[TOP, (26, &[(100, 280)]), (165, SWATCHES), FOOT], PICTURE),
        _ => (&[TOP, (26, &[(100, 280)]), (170, &[(120, 200)]), FOOT], PICTURE),
    }
}

// Windows Tab Geometry
const TITLE_ROW_Y: i32 = 172;
const BORDER_ROW_Y: i32 = 270;
const ROW_STEP: i32 = 26;

const MONITOR_OUTER: Rect = Rect::new(90, 32, 200, 115);
const MONITOR_SCREEN: Rect = Rect::new(104, 42, 172, 95);
/// Where the preview goes: as big as fits, in the middle.
const MONITOR_ROOM: Rect = Rect::new(30, 32, 320, 115);

// Background Tab Geometry
const WP_BOX: Rect = Rect::new(30, 174, 175, 22);
const WP_PREV_BTN: Rect = Rect::new(210, 174, 25, 22);
const WP_NEXT_BTN: Rect = Rect::new(238, 174, 25, 22);
const WP_BROWSE_BTN: Rect = Rect::new(268, 174, 82, 22);
const LOGON_CHECK: Rect = Rect::new(30, 202, 235, 20);
const LOGON_BROWSE_BTN: Rect = Rect::new(268, 202, 82, 22);

const COLOR_ROW1_Y: i32 = 240;
const COLOR_ROW2_Y: i32 = 266;
const SWATCH_W: i32 = 100;
const SWATCH_H: i32 = 22;

const DARK_CHECK: Rect = Rect::new(30, 312, 200, 20);
const COMPOSITOR_CHECK: Rect = Rect::new(30, 334, 320, 20);
const SOUNDS_CHECK: Rect = Rect::new(240, 312, 125, 20);

// Screensaver Tab Geometry
const SS_BOX: Rect = Rect::new(30, 174, 175, 22);
const SS_PREV_BTN: Rect = Rect::new(210, 174, 25, 22);
const SS_NEXT_BTN: Rect = Rect::new(238, 174, 25, 22);
const SS_BROWSE_BTN: Rect = Rect::new(268, 174, 82, 22);

const SS_TIMEOUT_DEC: Rect = Rect::new(110, 215, 24, 22);
const SS_TIMEOUT_INC: Rect = Rect::new(174, 215, 24, 22);
const SS_LOCK_CHECK: Rect = Rect::new(30, 252, 260, 20);

const SS_PREVIEW_BTN: Rect = Rect::new(30, 288, 90, 24);
const SS_FOLDER_BTN: Rect = Rect::new(130, 288, 160, 24);

// Graphics Tab Geometry
const GPU_LIST: Rect = Rect::new(30, 48, 320, 50);
const GPU_DESKTOP_BOX: Rect = Rect::new(110, 108, 180, 22);
const GPU_DESKTOP_PREV: Rect = Rect::new(295, 108, 25, 22);
const GPU_DESKTOP_NEXT: Rect = Rect::new(323, 108, 25, 22);
const GPU_APPS_BOX: Rect = Rect::new(110, 136, 180, 22);
const GPU_APPS_PREV: Rect = Rect::new(295, 136, 25, 22);
const GPU_APPS_NEXT: Rect = Rect::new(323, 136, 25, 22);
const GPU_RULES: Rect = Rect::new(30, 184, 320, 86);
/// Its rows, inside the frame.
pub const GPU_RULE_LIST: Rect = Rect::new(32, 186, 316, 82);
pub const GPU_RULE_ROW_H: i32 = 14;
const GPU_ADD_BTN: Rect = Rect::new(30, 276, 75, 22);
const GPU_REMOVE_BTN: Rect = Rect::new(110, 276, 75, 22);
const GPU_RULE_PREV: Rect = Rect::new(295, 276, 25, 22);
const GPU_RULE_NEXT: Rect = Rect::new(323, 276, 25, 22);

// Screen Tab Geometry: what each row sets, over its box.
const SCREEN_ROWS: [(i32, &str); 4] =
    [(172, "Screen size:"), (218, "Size of everything on it:"), (264, "Desktop icons:"), (310, "Text in other programs:")];
const CUSTOM_BTN: Rect = Rect::new(268, 172, 82, 22);

fn screen_box(row: usize) -> Rect {
    Rect::new(30, SCREEN_ROWS[row].0, 175, 22)
}

/// A row's `<` (`by` -1) or `>` (1).
fn screen_btn(row: usize, by: i32) -> Rect {
    Rect::new(if by < 0 { 210 } else { 238 }, SCREEN_ROWS[row].0, 25, 22)
}

/// Every one of them, with what it does.
fn screen_btns() -> impl Iterator<Item = (Rect, Hit)> {
    (0..SCREEN_ROWS.len()).flat_map(|row| [-1, 1].map(|by| (screen_btn(row, by), Hit::Screen(row, by))))
}

// Bottom buttons
pub const OK_BTN: Rect = Rect::new(110, 370, 75, 24);
const CANCEL_BTN: Rect = Rect::new(195, 370, 75, 24);
const APPLY_BTN: Rect = Rect::new(280, 370, 75, 24);

/// What can be clicked on the tab shown, in Tab order.
pub fn controls(state: &State) -> Vec<Rect> {
    let mut c: Vec<Rect> = TABS.iter().map(|t| t.0).collect();
    if state.tab == SCREEN_TAB {
        c.extend(screen_btns().map(|b| b.0));
        c.insert(TABS.len() + 2, CUSTOM_BTN);
    } else if state.tab == 3 {
        c.extend((0..TITLE_COLORS.len()).map(|i| win_swatch_rect(TITLE_ROW_Y, i)));
        c.extend((0..BORDER_COLORS.len()).map(|i| win_swatch_rect(BORDER_ROW_Y, i)));
    } else if state.tab == 2 {
        if state.gpus.len() > 1 {
            c.extend([GPU_DESKTOP_PREV, GPU_DESKTOP_NEXT, GPU_APPS_PREV, GPU_APPS_NEXT]);
            c.extend((0..state.gpu_rules.len().min(rule_rows())).map(rule_rect));
            c.extend([GPU_ADD_BTN, GPU_REMOVE_BTN, GPU_RULE_PREV, GPU_RULE_NEXT]);
        }
    } else if state.tab == 0 {
        c.extend([WP_PREV_BTN, WP_NEXT_BTN, WP_BROWSE_BTN, LOGON_CHECK, LOGON_BROWSE_BTN]);
        c.extend((0..PRESET_COLORS.len()).map(swatch_rect));
        c.extend([DARK_CHECK, SOUNDS_CHECK, COMPOSITOR_CHECK]);
    } else {
        c.extend([SS_PREV_BTN, SS_NEXT_BTN, SS_BROWSE_BTN, SS_TIMEOUT_DEC, SS_TIMEOUT_INC, SS_LOCK_CHECK, SS_PREVIEW_BTN, SS_FOLDER_BTN]);
    }
    c.extend([OK_BTN, CANCEL_BTN, APPLY_BTN]);
    c
}

fn rule_rows() -> usize {
    (GPU_RULE_LIST.h / GPU_RULE_ROW_H) as usize
}

pub fn rule_rect(idx: usize) -> Rect {
    Rect::new(GPU_RULE_LIST.x, GPU_RULE_LIST.y + idx as i32 * GPU_RULE_ROW_H, GPU_RULE_LIST.w, GPU_RULE_ROW_H)
}

/// A card as the dialog names it: gpu0 (the monitor's), gpu1...
pub fn gpu_label(i: usize) -> String {
    if i == 0 {
        "gpu0 (monitor)".to_string()
    } else {
        format!("gpu{i}")
    }
}

/// `text` cut to fit the box `r`, wherever that is now.
fn cut(s: &Surface, text: &str, r: Rect) -> String {
    ellipsize(text, ((s.place(r).w - 12) / GLYPH_W).max(0) as usize)
}

/// A sunken white box with `text` in it.
fn field(s: &mut Surface, r: Rect, text: &str) {
    s.fill(r, color::WHITE);
    s.bevel(r, Bevel::Sunken);
    let text = cut(s, text, r);
    s.text(r.x + 6, r.y + (r.h - GLYPH_H) / 2, &text, color::BLACK);
}

/// A colour to pick: its square, its name, and two lines round the one chosen.
fn swatch(s: &mut Surface, r: Rect, name: &str, col: u32, selected: bool) {
    button(s, r, "", selected);
    s.placed(r, |s, r| {
        let box_r = Rect::new(r.x + 4, r.y + 3, 16, 16);
        s.fill(box_r, col);
        s.bevel(box_r, Bevel::Sunken);
        s.text(r.x + 26, r.y + (r.h - GLYPH_H) / 2, name, color::BLACK);
        if selected {
            let f = r.inset(2);
            s.hline(f.x, f.y, f.w, color::BLACK);
            s.hline(f.x, f.bottom() - 1, f.w, color::BLACK);
        }
    });
}

/// A tick box with what it's for.
fn check(s: &mut Surface, r: Rect, label: &str, on: bool) {
    let b = Rect::new(r.x, r.y + 3, 14, 14);
    s.fill(b, color::WHITE);
    s.bevel(b, Bevel::Sunken);
    if on {
        s.text_bold(b.x + 3, b.y + 3, "x", color::BLACK);
    }
    s.text(r.x + 20, r.y + (r.h - GLYPH_H) / 2, label, color::BLACK);
}

/// A swatch on the Windows tab: three to a row from `top`.
fn win_swatch_rect(top: i32, idx: usize) -> Rect {
    let (col, row) = ((idx % 3) as i32, (idx / 3) as i32);
    Rect::new(30 + col * (SWATCH_W + 15), top + row * ROW_STEP, SWATCH_W, SWATCH_H)
}

/// The Windows tab below the preview: title bar and border colours.
fn draw_window_colours(s: &mut Surface, state: &State) {
    let row = |s: &mut Surface, top: i32, colours: &[(&str, Option<u32>)], chosen: Option<u32>, default: u32| {
        for (i, (name, col)) in colours.iter().enumerate() {
            swatch(s, win_swatch_rect(top, i), name, col.unwrap_or(default), chosen == *col);
        }
    };
    s.text(30, 158, "Title bar:", color::BLACK);
    row(s, TITLE_ROW_Y, &TITLE_COLORS, state.title_color, if state.dark_mode { 0x1E3A5F } else { color::NAVY });
    s.text(30, BORDER_ROW_Y - 14, "Window border:", color::BLACK);
    row(s, BORDER_ROW_Y, &BORDER_COLORS, state.border_color, if state.dark_mode { 0x282828 } else { color::FACE });
}

fn swatch_rect(idx: usize) -> Rect {
    let col = idx % 3;
    let row = idx / 3;
    let x = 30 + col as i32 * (SWATCH_W + 15);
    let y = if row == 0 { COLOR_ROW1_Y } else { COLOR_ROW2_Y };
    Rect::new(x, y, SWATCH_W, SWATCH_H)
}

/// What's at (x, y) as laid out; `row` is the line of the programs' list the
/// pointer is on (those keep their height, so more of them may show).
pub fn hit(x: i32, y: i32, row: Option<usize>, state: &State) -> Hit {
    if OK_BTN.contains(x, y) {
        return Hit::Ok;
    }
    if CANCEL_BTN.contains(x, y) {
        return Hit::Cancel;
    }
    if APPLY_BTN.contains(x, y) {
        return Hit::Apply;
    }
    if let Some(i) = TABS.iter().position(|(r, _)| r.contains(x, y)) {
        return Hit::Tab(i);
    }

    if state.tab == SCREEN_TAB {
        if CUSTOM_BTN.contains(x, y) {
            return Hit::CustomSize;
        }
        return screen_btns().find(|(r, _)| r.contains(x, y)).map_or(Hit::Nothing, |b| b.1);
    }

    if state.tab == 3 {
        if let Some(i) = (0..TITLE_COLORS.len()).find(|&i| win_swatch_rect(TITLE_ROW_Y, i).contains(x, y)) {
            return Hit::TitleColor(TITLE_COLORS[i].1);
        }
        if let Some(i) = (0..BORDER_COLORS.len()).find(|&i| win_swatch_rect(BORDER_ROW_Y, i).contains(x, y)) {
            return Hit::BorderColor(BORDER_COLORS[i].1);
        }
        return Hit::Nothing;
    }

    if state.tab == 2 {
        if state.gpus.len() < 2 {
            return Hit::Nothing;
        }
        let hits = [
            (GPU_DESKTOP_PREV, Hit::PrevDesktopGpu),
            (GPU_DESKTOP_NEXT, Hit::NextDesktopGpu),
            (GPU_APPS_PREV, Hit::PrevAppsGpu),
            (GPU_APPS_NEXT, Hit::NextAppsGpu),
            (GPU_ADD_BTN, Hit::AddRule),
            (GPU_REMOVE_BTN, Hit::RemoveRule),
            (GPU_RULE_PREV, Hit::PrevRuleGpu),
            (GPU_RULE_NEXT, Hit::NextRuleGpu),
        ];
        if let Some((_, h)) = hits.iter().find(|(r, _)| r.contains(x, y)) {
            return *h;
        }
        return row.filter(|&i| i < state.gpu_rules.len()).map_or(Hit::Nothing, Hit::SelectRule);
    }

    if state.tab == 0 {
        if WP_PREV_BTN.contains(x, y) {
            return Hit::PrevWallpaper;
        }
        if WP_NEXT_BTN.contains(x, y) {
            return Hit::NextWallpaper;
        }
        if WP_BROWSE_BTN.contains(x, y) {
            return Hit::BrowseWallpaper;
        }
        if LOGON_BROWSE_BTN.contains(x, y) {
            return Hit::BrowseLogonWallpaper;
        }
        if LOGON_CHECK.contains(x, y) {
            return Hit::ToggleLogonWallpaper;
        }
        if DARK_CHECK.contains(x, y) {
            return Hit::ToggleDark;
        }
        if COMPOSITOR_CHECK.contains(x, y) {
            return Hit::ToggleCompositor;
        }
        if SOUNDS_CHECK.contains(x, y) {
            return Hit::ToggleSounds;
        }
        for (i, (_, c)) in PRESET_COLORS.iter().enumerate() {
            if swatch_rect(i).contains(x, y) {
                return Hit::Color(*c);
            }
        }
    } else {
        if SS_PREV_BTN.contains(x, y) {
            return Hit::PrevScreensaver;
        }
        if SS_NEXT_BTN.contains(x, y) {
            return Hit::NextScreensaver;
        }
        if SS_BROWSE_BTN.contains(x, y) {
            return Hit::BrowseScreensaver;
        }
        if SS_TIMEOUT_DEC.contains(x, y) {
            return Hit::DecTimeout;
        }
        if SS_TIMEOUT_INC.contains(x, y) {
            return Hit::IncTimeout;
        }
        if SS_LOCK_CHECK.contains(x, y) {
            return Hit::ToggleSsLock;
        }
        if SS_PREVIEW_BTN.contains(x, y) {
            return Hit::PreviewScreensaver;
        }
        if SS_FOLDER_BTN.contains(x, y) {
            return Hit::OpenScreensaversFolder;
        }
    }

    Hit::Nothing
}

pub fn draw(s: &mut Surface, state: &State) {
    s.fill(Rect::new(0, 0, W, H), color::FACE);

    // Tab Bar: as in the other windows, the one in front a little taller,
    // and open to the page under it.
    s.hline(8, TABS[0].0.bottom(), W - 16, color::WHITE);
    for (k, (tab, label)) in TABS.iter().enumerate() {
        s.placed(*tab, |s, tab| {
            let r = if state.tab == k { Rect::new(tab.x - 2, tab.y - 2, tab.w + 4, tab.h + 3) } else { tab };
            s.fill(r, color::FACE);
            s.hline(r.x + 1, r.y, r.w - 2, color::WHITE);
            s.vline(r.x, r.y + 1, r.h - 1, color::WHITE);
            s.vline(r.right() - 1, r.y + 1, r.h - 1, color::BLACK);
            s.vline(r.right() - 2, r.y + 1, r.h - 1, color::SHADOW);
            s.text(r.x + (r.w - text_width(label)) / 2, tab.y + 6, label, color::BLACK);
        });
    }

    if state.tab != 2 {
        s.scaled(MONITOR_OUTER, MONITOR_ROOM, |s| {
            s.fill(MONITOR_OUTER, color::SHADOW);
            s.bevel(MONITOR_OUTER, Bevel::Raised);
            match state.tab {
                1 => draw_saver_preview(s, state),
                SCREEN_TAB => draw_screen_preview(s, state),
                _ => draw_desktop_preview(s, state),
            }
        });
    }
    match state.tab {
        0 => draw_background(s, state),
        1 => draw_saver(s, state),
        2 => draw_graphics(s, state),
        3 => draw_window_colours(s, state),
        _ => draw_screen(s, state),
    }

    default_button(s, OK_BTN, "OK", true);
    button(s, CANCEL_BTN, "Cancel", true);
    button(s, APPLY_BTN, "Apply", true);

    // OK, the default button, has its dotted outline already.
    if let Some(r) = state.focus.and_then(|i| controls(state).get(i).copied()).filter(|&r| r != OK_BTN) {
        if state.tab == 2 && (GPU_RULE_LIST.y..GPU_RULE_LIST.bottom()).contains(&r.y) {
            s.rows(GPU_RULE_LIST, GPU_RULE_ROW_H, |s, _| ferro_ui::focus_rect(s, r.inset(2)));
        } else {
            ferro_ui::focus_rect(s, r.inset(2));
        }
    }
    if let Some(until) = state.asking {
        draw_question(s, until.saturating_duration_since(Instant::now()).as_secs() + 1);
    }
}

/// The desktop's picture, or its colour.
fn draw_desktop(s: &mut Surface, state: &State) {
    if let Some(img) = &state.cached_preview {
        s.draw_image_scaled(MONITOR_SCREEN, img);
    } else {
        s.fill(MONITOR_SCREEN, state.selected_color);
    }
    s.bevel(MONITOR_SCREEN, Bevel::Sunken);
}

/// A window at `r` in the colours chosen, its title bar `title` high.
fn mini_window(s: &mut Surface, r: Rect, title: i32, state: &State) {
    s.fill(r, state.border_color.unwrap_or(if state.dark_mode { 0x282828 } else { color::FACE }));
    s.bevel(r, Bevel::Window);
    s.fill(Rect::new(r.x + 2, r.y + 2, r.w - 4, title), state.title_color.unwrap_or(if state.dark_mode { 0x1E3A5F } else { color::NAVY }));
    let client = Rect::new(r.x + 6, r.y + title + 6, r.w - 12, r.h - title - 12);
    s.fill(client, if state.dark_mode { 0x1E1E1E } else { color::WHITE });
    s.bevel(client, Bevel::Sunken);
}

fn draw_desktop_preview(s: &mut Surface, state: &State) {
    draw_desktop(s, state);
    let win = Rect::new(MONITOR_SCREEN.x + 20, MONITOR_SCREEN.y + 15, 120, 60);
    mini_window(s, win, 12, state);
    s.text(win.x + 6, win.y + 4, "Display Demo", color::WHITE);
}

/// The desktop with a window and icons as big, for the screen, as they'd be.
fn draw_screen_preview(s: &mut Surface, state: &State) {
    draw_desktop(s, state);
    // Against the screen at its own size with nothing made bigger.
    let percent = state.screen.as_ref().map_or(100, |(s, c)| (s.own.0 * 100 / c.area().0.max(1)).clamp(50, 200));
    let of = |v: i32| v * percent / 100;
    let icon = of(state.icon_size / 4).max(3);
    let m = MONITOR_SCREEN.inset(4);
    for k in 0..3 {
        let y = m.y + k * (icon + of(4).max(2));
        if y + icon <= m.bottom() {
            s.fill(Rect::new(m.x, y, icon, icon), 0xE8D070);
            s.bevel(Rect::new(m.x, y, icon, icon), Bevel::Raised);
        }
    }
    let x = m.x + icon + 8;
    mini_window(s, Rect::new(x, m.y + 6, of(70).min(m.right() - x), of(44).min(m.h - 10)), of(8), state);
}

fn draw_saver_preview(s: &mut Surface, state: &State) {
    s.fill(MONITOR_SCREEN, color::BLACK);
    s.bevel(MONITOR_SCREEN, Bevel::Sunken);

    let ss_item = state.screensavers.get(state.selected_screensaver);
    let ss_name = ss_item.map_or("(None)", |s| &s.name);

    if ss_item.is_some_and(|s| s.mode == "stars") {
        // Little star dots in monitor preview
        s.text(MONITOR_SCREEN.x + 30, MONITOR_SCREEN.y + 20, "*", color::WHITE);
        s.text(MONITOR_SCREEN.x + 110, MONITOR_SCREEN.y + 35, "*", color::LIGHT);
        s.text(MONITOR_SCREEN.x + 70, MONITOR_SCREEN.y + 60, "*", color::WHITE);
        s.text(MONITOR_SCREEN.x + 140, MONITOR_SCREEN.y + 70, ".", color::LIGHT);
    } else if ss_item.is_some_and(|s| s.mode == "matrix") {
        s.text(MONITOR_SCREEN.x + 40, MONITOR_SCREEN.y + 25, "1 0 1", 0x00FF33);
        s.text(MONITOR_SCREEN.x + 70, MONITOR_SCREEN.y + 45, "0 1 0", 0x00AA22);
        s.text(MONITOR_SCREEN.x + 100, MONITOR_SCREEN.y + 65, "1 1 0", 0x005511);
    } else if ss_item.is_some_and(|s| s.mode == "maze") {
        // A way into the dark, with something in it.
        let m = MONITOR_SCREEN.inset(2);
        let far = Rect::new(m.x + 60, m.y + 30, m.w - 120, m.h - 56);
        for (x, y, fx, fy) in [
            (m.x, m.y, far.x, far.y),
            (m.right() - 1, m.y, far.right() - 1, far.y),
            (m.x, m.bottom() - 1, far.x, far.bottom() - 1),
            (m.right() - 1, m.bottom() - 1, far.right() - 1, far.bottom() - 1),
        ] {
            s.line(x, y, fx, fy, 0x7A5AA0);
        }
        s.hline(far.x, far.y, far.w, 0x7A5AA0);
        s.hline(far.x, far.bottom() - 1, far.w, 0x7A5AA0);
        s.vline(far.x, far.y, far.h, 0x7A5AA0);
        s.vline(far.right() - 1, far.y, far.h, 0x7A5AA0);
        for x in [far.x + far.w / 2 - 9, far.x + far.w / 2 + 4] {
            s.fill(Rect::new(x, far.y + far.h / 2 - 3, 5, 4), 0xFF8000);
        }
    } else if ss_item.is_some_and(|s| s.mode == "rain") {
        // Falls of short strokes, each from dark down to nearly white.
        for (x, y, len) in [(18, 8, 5), (40, 30, 7), (62, 14, 4), (84, 38, 6), (106, 6, 8), (128, 26, 5)] {
            for i in 0..len {
                let col = if i == len - 1 { 0xE8FFEE } else { (0x30 + 0xB0 * i as u32 / len as u32) << 8 };
                s.fill(Rect::new(MONITOR_SCREEN.x + x, MONITOR_SCREEN.y + y + i * 7, 4, 5), col);
            }
        }
    } else {
        let cx = MONITOR_SCREEN.x + (MONITOR_SCREEN.w - (ss_name.len() as i32 * GLYPH_W)) / 2;
        s.text(cx, MONITOR_SCREEN.y + 40, ss_name, color::SHADOW);
    }
}

fn draw_saver(s: &mut Surface, state: &State) {
    s.text(30, 158, "Screen Saver:", color::BLACK);
    field(s, SS_BOX, state.screensavers.get(state.selected_screensaver).map_or("(None)", |s| &s.name));
    button(s, SS_PREV_BTN, "<", true);
    button(s, SS_NEXT_BTN, ">", true);
    button(s, SS_BROWSE_BTN, "Browse...", true);

    s.text(30, 222, "Wait:", color::BLACK);
    button(s, SS_TIMEOUT_DEC, "<", true);
    let mins = state.screensaver_timeout.to_string();
    s.text(138 + (32 - text_width(&mins)) / 2, 222, &mins, color::NAVY);
    button(s, SS_TIMEOUT_INC, ">", true);
    s.text(206, 222, if state.screensaver_timeout == 1 { "minute" } else { "minutes" }, color::BLACK);

    check(s, SS_LOCK_CHECK, "Password protect on resume", state.screensaver_lock);
    button(s, SS_PREVIEW_BTN, "Preview", true);
    button(s, SS_FOLDER_BTN, "My Screensavers...", true);
}

fn draw_background(s: &mut Surface, state: &State) {
    s.text(30, 158, "Wallpaper / Background Image:", color::BLACK);
    field(s, WP_BOX, state.wallpapers.get(state.selected_wallpaper).map_or("(None)", |w| &w.name));
    button(s, WP_PREV_BTN, "<", true);
    button(s, WP_NEXT_BTN, ">", true);
    button(s, WP_BROWSE_BTN, "Browse...", true);
    check(s, LOGON_CHECK, "Use for the Logon screen", state.logon_wallpaper);
    button(s, LOGON_BROWSE_BTN, "Logon...", true);

    s.text(30, 226, "Desktop Background Color:", color::BLACK);
    for (i, (name, col)) in PRESET_COLORS.iter().enumerate() {
        swatch(s, swatch_rect(i), name, *col, state.selected_color == *col && state.cached_preview.is_none());
    }

    s.text(30, 298, "Theme Options:", color::BLACK);
    check(s, DARK_CHECK, "Dark mode", state.dark_mode);
    check(s, SOUNDS_CHECK, "System sounds", state.sounds);
    check(s, COMPOSITOR_CHECK, "Smooth drawing (about 60 MB)", state.compositor);
}

/// `1920 x 1080`.
fn size_text((w, h): (i32, i32)) -> String {
    format!("{w} x {h}")
}

fn draw_screen(s: &mut Surface, state: &State) {
    let icons = ICON_SIZES.iter().find(|i| i.0 == state.icon_size).map_or("Normal", |i| i.1);
    let (size, percent) = match &state.screen {
        Some((s, c)) => (size_text(c.size) + if c.size == s.own { " (recommended)" } else { "" }, format!("{}%", c.percent)),
        None => ("As it is".into(), "100%".into()),
    };
    for (row, value) in [size, percent, icons.into(), format!("{}%", state.text_size)].iter().enumerate() {
        s.text(30, SCREEN_ROWS[row].0 - 13, SCREEN_ROWS[row].1, color::BLACK);
        field(s, screen_box(row), value);
        for (by, label) in [(-1, "<"), (1, ">")] {
            button(s, screen_btn(row, by), label, state.screen_step(row, by).is_some());
        }
    }
    button(s, CUSTOM_BTN, "Custom...", state.screen.is_some());

    let mut y = 342;
    let mut note = |s: &mut Surface, text: &str, c: u32| {
        s.text(30, y, text, c);
        y += 12;
    };
    match (&state.screen, state.screen_trouble) {
        (_, Some(trouble)) => note(s, trouble, color::RED),
        (None, _) => note(s, "This screen's size can't be set.", color::NAVY),
        (Some((_, c)), _) if c.percent != 100 => note(s, &format!("The desktop is drawn {}.", size_text(c.area())), color::NAVY),
        _ => {}
    }
    note(s, "Text changes in programs opened after.", color::NAVY);
}

/// The question over everything, and its two answers, for a window this big.
fn question((w, h): (i32, i32)) -> (Rect, Rect, Rect) {
    let b = Rect::new((w - 330) / 2, (h - 110) / 2, 330, 110);
    (b, Rect::new(b.x + 75, b.y + 74, 80, 24), Rect::new(b.x + 175, b.y + 74, 80, 24))
}

/// Asks whether a new screen size is kept.
fn draw_question(s: &mut Surface, left: u64) {
    s.set_grow(None);
    let (b, keep, back) = question((s.width as i32, s.height as i32));
    s.fill(b, color::FACE);
    s.bevel(b, Bevel::Window);
    s.text(b.x + 16, b.y + 18, "Keep this screen size?", color::BLACK);
    let secs = if left == 1 { "second" } else { "seconds" };
    s.text(b.x + 16, b.y + 40, &format!("It goes back by itself in {left} {secs}."), color::BLACK);
    default_button(s, keep, "Keep", true);
    button(s, back, "Go back", true);
}

/// The answer at (x, y) of a window `size` big: kept or not.
pub fn answered((x, y): (i32, i32), size: (i32, i32)) -> Option<bool> {
    let (_, keep, back) = question(size);
    if keep.contains(x, y) {
        Some(true)
    } else {
        back.contains(x, y).then_some(false)
    }
}

fn draw_graphics(s: &mut Surface, state: &State) {
    s.text(30, 34, "Graphics cards:", color::BLACK);
    s.fill(GPU_LIST, color::WHITE);
    s.bevel(GPU_LIST, Bevel::Sunken);
    for (i, g) in state.gpus.iter().take(3).enumerate() {
        let line = format!("gpu{i}  {}  ({}{})", g.name, g.driver, if g.monitor { ", monitor" } else { "" });
        s.text(GPU_LIST.x + 6, GPU_LIST.y + 6 + i as i32 * 14, &cut(s, &line, GPU_LIST), color::BLACK);
    }
    if state.gpus.len() < 2 {
        let msg = if state.gpus.is_empty() { "No graphics cards were found." } else { "This computer has one graphics card:" };
        s.text(30, 112, msg, color::BLACK);
        s.text(30, 128, "everything is drawn on it.", color::BLACK);
        return;
    }

    let row = |s: &mut Surface, label: &str, value: &str, bx: Rect, prev: Rect, next: Rect| {
        s.text(30, bx.y + (bx.h - GLYPH_H) / 2, label, color::BLACK);
        field(s, bx, value);
        button(s, prev, "<", true);
        button(s, next, ">", true);
    };
    let desktop = state.gpu_desktop.map_or_else(|| "Automatic (gpu0)".to_string(), gpu_label);
    row(s, "Desktop:", &desktop, GPU_DESKTOP_BOX, GPU_DESKTOP_PREV, GPU_DESKTOP_NEXT);
    row(s, "Programs:", &gpu_label(state.gpu_apps), GPU_APPS_BOX, GPU_APPS_PREV, GPU_APPS_NEXT);

    s.text(30, 170, "Programs on a card of their own:", color::BLACK);
    s.fill(GPU_RULES, color::WHITE);
    s.bevel(GPU_RULES, Bevel::Sunken);
    let name_w = s.place(Rect::new(GPU_RULE_LIST.x, GPU_RULE_LIST.y, 210, 1)).w;
    s.rows(GPU_RULE_LIST, GPU_RULE_ROW_H, |s, n| {
        for (i, r) in state.gpu_rules.iter().take(n).enumerate() {
            let rr = rule_rect(i);
            let selected = state.gpu_rule_selected == Some(i);
            let fg = if selected { color::WHITE } else { color::BLACK };
            if selected {
                s.fill(rr, color::NAVY);
            }
            s.text(rr.x + 4, rr.y + (rr.h - GLYPH_H) / 2, &ellipsize(&r.program, (name_w / GLYPH_W) as usize - 2), fg);
            s.text(rr.x + 210, rr.y + (rr.h - GLYPH_H) / 2, &format!("gpu{}", r.gpu), fg);
        }
    });
    if state.gpu_rules.is_empty() {
        s.text(GPU_RULES.x + 6, GPU_RULES.y + 8, "(none: Add... wine, steam...)", color::SHADOW);
    }
    button(s, GPU_ADD_BTN, "Add...", true);
    button(s, GPU_REMOVE_BTN, "Remove", state.gpu_rule_selected.is_some());
    s.text(205, GPU_RULE_PREV.y + (GPU_RULE_PREV.h - GLYPH_H) / 2, "Card:", color::BLACK);
    button(s, GPU_RULE_PREV, "<", state.gpu_rule_selected.is_some());
    button(s, GPU_RULE_NEXT, ">", state.gpu_rule_selected.is_some());

    let note =
        if state.gpu_desktop != state.gpu_desktop_saved { "The desktop moves at the next log on." } else { "Programs switch at their next start." };
    s.text(30, 314, note, color::NAVY);
    // nouveau can't draw 3D on newer NVIDIA cards without their firmware:
    // Mesa then draws on the processor, slowly, and says nothing.
    if let Some(i) = state.gpus.iter().skip(1).position(|g| g.driver == "nouveau") {
        s.text(30, 332, &format!("gpu{} has nouveau: 3D may fall back", i + 1), color::RED);
        s.text(30, 346, "to the CPU. NVIDIA's own driver won't.", color::RED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_testing_tabs_and_buttons() {
        let state = State::default();
        assert_eq!(hit(OK_BTN.x + 2, OK_BTN.y + 2, None, &state), Hit::Ok);
        assert_eq!(hit(CANCEL_BTN.x + 2, CANCEL_BTN.y + 2, None, &state), Hit::Cancel);
        assert_eq!(hit(APPLY_BTN.x + 2, APPLY_BTN.y + 2, None, &state), Hit::Apply);
        assert_eq!(hit(TABS[0].0.x + 2, TABS[0].0.y + 2, None, &state), Hit::Tab(0));
        assert_eq!(hit(TABS[1].0.x + 2, TABS[1].0.y + 2, None, &state), Hit::Tab(1));
        assert_eq!(hit(TABS[2].0.x + 2, TABS[2].0.y + 2, None, &state), Hit::Tab(2));
    }

    fn two_cards() -> State {
        let card = |pci: &str, monitor| GpuItem { pci: pci.into(), driver: "amdgpu".into(), monitor, name: "Card".into() };
        State {
            tab: 2,
            gpus: vec![card("0000:0a:00.0", true), card("0000:03:00.0", false)],
            gpu_rules: vec![GpuRule { program: "wine*".into(), gpu: 1 }],
            ..State::default()
        }
    }

    #[test]
    fn graphics_tab_hits() {
        let state = two_cards();
        assert_eq!(hit(GPU_DESKTOP_NEXT.x + 2, GPU_DESKTOP_NEXT.y + 2, None, &state), Hit::NextDesktopGpu);
        assert_eq!(hit(GPU_APPS_PREV.x + 2, GPU_APPS_PREV.y + 2, None, &state), Hit::PrevAppsGpu);
        assert_eq!(hit(rule_rect(0).x + 2, rule_rect(0).y + 2, Some(0), &state), Hit::SelectRule(0));
        // Below the one rule there's nothing to pick.
        assert_eq!(hit(rule_rect(1).x + 2, rule_rect(1).y + 2, Some(1), &state), Hit::Nothing);
        assert_eq!(hit(GPU_ADD_BTN.x + 2, GPU_ADD_BTN.y + 2, None, &state), Hit::AddRule);
        // With one card there's nothing to choose.
        let one = State { gpus: vec![state.gpus[0].clone()], ..two_cards() };
        assert_eq!(hit(GPU_ADD_BTN.x + 2, GPU_ADD_BTN.y + 2, None, &one), Hit::Nothing);
    }

    #[test]
    fn graphics_tab_draws() {
        let mut s = Surface::new(W as usize, H as usize);
        draw(&mut s, &two_cards());
        assert_eq!(controls(&two_cards()).len(), 5 + 4 + 1 + 4 + 3);
    }

    #[test]
    fn windows_tab_picks_colours() {
        let state = State { tab: 3, ..State::default() };
        let mut s = Surface::new(W as usize, H as usize);
        draw(&mut s, &state);
        assert_eq!(controls(&state).len(), 5 + TITLE_COLORS.len() + BORDER_COLORS.len() + 3);
        let brown = win_swatch_rect(TITLE_ROW_Y, 1);
        assert_eq!(hit(brown.x + 5, brown.y + 5, None, &state), Hit::TitleColor(Some(0x6B3E1F)));
        let default = win_swatch_rect(BORDER_ROW_Y, 0);
        assert_eq!(hit(default.x + 5, default.y + 5, None, &state), Hit::BorderColor(None));
        // The last rows stay clear of OK/Cancel/Apply.
        assert!(win_swatch_rect(BORDER_ROW_Y, BORDER_COLORS.len() - 1).bottom() < OK_BTN.y);
    }

    #[test]
    fn long_names_fit() {
        let s = Surface::new(W as usize, H as usize);
        let r = Rect::new(0, 0, 92, 22);
        assert_eq!(cut(&s, "short", r), "short");
        assert_eq!(cut(&s, "NVIDIA Corporation TU116", r), "NVIDIA ...");
    }

    fn hd(size: (i32, i32), percent: i32) -> State {
        let own = (1920, 1080);
        let now = Choice { size: own, percent: 100 };
        let s = Showing { name: "A".into(), own, sizes: vec![(1024, 768), (1280, 720), own], most: (16384, 16384), now };
        State { tab: SCREEN_TAB, screen: Some((s, Choice { size, percent })), ..State::default() }
    }
    fn chosen(s: &State) -> ((i32, i32), i32) {
        s.screen.as_ref().map(|s| (s.1.size, s.1.percent)).unwrap_or_default()
    }

    #[test]
    fn screen_sizes_step() {
        let mut s = hd((1920, 1080), 100);
        s.step_screen(0, 1);
        assert_eq!(chosen(&s), ((1920, 1080), 100), "no bigger");
        s.step_screen(1, 1);
        s.step_screen(1, 1);
        assert_eq!(chosen(&s), ((1920, 1080), 125));
        // Everything that big leaves too little of a smaller screen.
        s.step_screen(0, -1);
        assert_eq!(chosen(&s), ((1280, 720), 100));
        // From one of a person's own, to the next there is.
        let mut s = hd((1600, 900), 100);
        s.step_screen(0, -1);
        assert_eq!(chosen(&s), ((1280, 720), 100));
        assert_eq!(s.sized((20000, 900)), None);
        s.step_screen(2, 1);
        s.step_screen(3, -1);
        assert_eq!((s.icon_size, s.text_size), (48, 90));
        // Without a screen to set, only the icons and the text.
        let mut s = State::default();
        for row in 0..4 {
            s.step_screen(row, 1);
        }
        assert_eq!((s.screen.is_none(), s.icon_size, s.text_size), (true, 48, 110));
    }

    #[test]
    fn screen_tab_is_clicked() {
        let s = hd((1920, 1080), 100);
        assert_eq!(controls(&s).len(), 5 + 9 + 3);
        for (r, h) in screen_btns() {
            assert_eq!(hit(r.x + 3, r.y + 3, None, &s), h);
        }
        assert_eq!(hit(CUSTOM_BTN.x + 3, CUSTOM_BTN.y + 3, None, &s), Hit::CustomSize);
        let (_, keep, back) = question((440, 410));
        assert_eq!(answered((keep.x + 2, keep.y + 2), (440, 410)), Some(true));
        assert_eq!(answered((back.x + 2, back.y + 2), (440, 410)), Some(false));
        assert_eq!(answered((0, 0), (440, 410)), None);
    }

    /// Every tab at three sizes, as pictures to look at, in the folder
    /// `FERRO_PICTURES` names.
    #[test]
    #[ignore = "writes pictures"]
    fn pictures() {
        let Some(dir) = std::env::var_os("FERRO_PICTURES").map(std::path::PathBuf::from) else { return };
        for (w, h) in [(OPENS_W, H), (640, 520), (1100, 760)] {
            for tab in 0..5 {
                for asking in [false, true] {
                    if asking && tab != SCREEN_TAB {
                        continue;
                    }
                    let s4 = State { gpu_rule_selected: Some(0), ..two_cards() };
                    let mut st = State { tab, gpus: s4.gpus, gpu_rules: s4.gpu_rules, gpu_rule_selected: Some(0), ..hd((1920, 1080), 125) };
                    st.tab = tab;
                    st.asking = asking.then(|| Instant::now() + ASK_FOR);
                    let (xs, ys) = room(tab);
                    let mut s = Surface::new(w as usize, h as usize);
                    s.set_grow(Some(ferro_gfx::Grow::new((w - W, h - H), xs, ys)));
                    draw(&mut s, &st);
                    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                    out.extend(s.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
                    let name = format!("{w}-{tab}{}.ppm", if asking { "-asking" } else { "" });
                    assert!(std::fs::write(dir.join(name), out).is_ok());
                }
            }
        }
    }
}
