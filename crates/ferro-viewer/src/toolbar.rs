//! The viewer's toolbar: a little picture over a word on each button, in
//! groups with an etched line between them, as Windows 95's own programs
//! had. A button lights up under the pointer (and the status bar says what
//! it does), sinks while it's held, and does its work when let go on it.

use ferro_gfx::icons::Icon;
use ferro_gfx::{color, text_width, Bevel, Rect, Surface};

pub const TOOLBAR_H: i32 = 46;
const BTN_Y: i32 = 3;
const BTN_H: i32 = 40;
/// Between two groups, with the etched line in its middle.
const GROUP_GAP: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Prev,
    Next,
    ZoomOut,
    ZoomIn,
    Actual,
    Fit,
    Strip,
    Slideshow,
    Edit,
    Delete,
    Help,
    // Edit mode's own.
    Undo,
    SaveAs,
    BoxZoom,
    Crop,
    Black,
}

impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Tool::Prev => "Prev",
            Tool::Next => "Next",
            Tool::ZoomOut => "Out",
            Tool::ZoomIn => "In",
            Tool::Actual => "1:1",
            Tool::Fit => "Fit",
            Tool::Strip => "Web comic",
            Tool::Slideshow => "Play",
            Tool::Edit => "Edit",
            Tool::Delete => "Delete",
            Tool::Help => "Help",
            Tool::Undo => "Undo",
            Tool::SaveAs => "Save As",
            Tool::BoxZoom => "Zoom",
            Tool::Crop => "Crop",
            Tool::Black => "Black box",
        }
    }

    /// What it does, said in the status bar while the pointer's on it.
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Prev => "The one before (Left)",
            Tool::Next => "The next one (Right)",
            Tool::ZoomOut => "Smaller (-)",
            Tool::ZoomIn => "Bigger (+)",
            Tool::Actual => "Actual size (1)",
            Tool::Fit => "Fit the window (F)",
            Tool::Strip => "Pages joined in one long strip (W)",
            Tool::Slideshow => "Slideshow (S)",
            Tool::Edit => "Crop or black out (E)",
            Tool::Delete => "To the Recycle Bin (Delete)",
            Tool::Help => "The keys (F1)",
            Tool::Undo => "Undo the last change (Ctrl+Z)",
            Tool::SaveAs => "Save as a new file (Ctrl+S)",
            Tool::BoxZoom => "Zoom to the box (Z)",
            Tool::Crop => "Cut to the box (C)",
            Tool::Black => "Paint the box black (B)",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Tool::Prev => PREV,
            Tool::Next => NEXT,
            Tool::ZoomOut => ZOOM_OUT,
            Tool::ZoomIn => ZOOM_IN,
            Tool::Actual => ACTUAL,
            Tool::Fit => FIT,
            Tool::Strip => STRIP,
            Tool::Slideshow => PLAY,
            Tool::Edit => PENCIL,
            Tool::Delete => BIN,
            Tool::Help => HELP,
            Tool::Undo => UNDO,
            Tool::SaveAs => DISK,
            Tool::BoxZoom => BOX_ZOOM,
            Tool::Crop => CROP,
            Tool::Black => BLACK_BOX,
        }
    }

    fn width(self) -> i32 {
        (text_width(self.label()) + 10).max(38)
    }
}

const VIEWING: &[&[Tool]] = &[
    &[Tool::Prev, Tool::Next],
    &[Tool::ZoomOut, Tool::ZoomIn, Tool::Actual, Tool::Fit],
    &[Tool::Strip, Tool::Slideshow],
    &[Tool::Edit, Tool::Delete],
    &[Tool::Help],
];
const EDITING: &[&[Tool]] =
    &[&[Tool::Undo, Tool::SaveAs], &[Tool::ZoomOut, Tool::ZoomIn, Tool::Fit, Tool::BoxZoom], &[Tool::Crop, Tool::Black], &[Tool::Edit]];

/// Every button's place, and where the lines between the groups go.
pub fn layout(editing: bool) -> (Vec<(Tool, Rect)>, Vec<i32>) {
    let (mut buttons, mut lines) = (Vec::new(), Vec::new());
    let mut x = 4;
    for (i, group) in (if editing { EDITING } else { VIEWING }).iter().enumerate() {
        if i > 0 {
            lines.push(x + GROUP_GAP / 2 - 1);
            x += GROUP_GAP;
        }
        for &t in *group {
            buttons.push((t, Rect::new(x, BTN_Y, t.width(), BTN_H)));
            x += t.width();
        }
    }
    (buttons, lines)
}

/// The button at a point, if there's one.
pub fn at(editing: bool, x: i32, y: i32) -> Option<Tool> {
    layout(editing).0.into_iter().find(|(_, r)| r.contains(x, y)).map(|(t, _)| t)
}

/// How a button looks now.
#[derive(Clone, Copy, Default)]
pub struct Look {
    pub enabled: bool,
    /// A switch that's on: stays sunk, on a lighter face.
    pub on: bool,
    pub held: bool,
    pub hover: bool,
}

pub fn draw(s: &mut Surface, w: i32, editing: bool, look: impl Fn(Tool) -> Look) {
    let (buttons, lines) = layout(editing);
    for (t, r) in buttons {
        draw_button(s, t, r, look(t));
    }
    for x in lines {
        s.etched_vline(x, BTN_Y + 2, BTN_H - 4);
    }
    s.etched_hline(0, TOOLBAR_H - 2, w);
}

fn draw_button(s: &mut Surface, t: Tool, r: Rect, look: Look) {
    let down = look.enabled && (look.on || look.held);
    let lit = look.enabled && (look.on || look.hover);
    s.fill(r, if lit { color::LIGHT } else { color::FACE });
    s.bevel(r, if down { Bevel::Pressed } else { Bevel::Raised });
    let d = i32::from(down);
    // Playing, the button stops it.
    let (icon, label) = if t == Tool::Slideshow && look.on { (STOP, "Stop") } else { (t.icon(), t.label()) };
    let (ix, iy) = (r.x + (r.w - 16) / 2 + d, r.y + 6 + d);
    let (tx, ty) = (r.x + (r.w - text_width(label)) / 2 + d, r.y + 27 + d);
    if look.enabled {
        s.sprite(ix, iy, icon, 1);
        s.text(tx, ty, label, color::BLACK);
    } else {
        // Greyed: its lines only, etched.
        let lines: Vec<String> =
            icon.iter().map(|l| l.chars().map(|c| if matches!(c, 'k' | 'b' | 'd' | 'R') { 'k' } else { '.' }).collect()).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        s.sprite_mono(ix + 1, iy + 1, &lines, color::WHITE);
        s.sprite_mono(ix, iy, &lines, color::SHADOW);
        s.text_disabled(tx, ty, label);
    }
}

const PREV: Icon = &[
    "................",
    "................",
    ".......kk.......",
    "......kbk.......",
    ".....kbbk.......",
    "....kbbbkkkkkkk.",
    "...kbBBBBBBBBbk.",
    "..kbBBBBBBBBBbk.",
    "..kbBBBBBBBBBbk.",
    "...kbBBBBBBBBbk.",
    "....kbbbkkkkkkk.",
    ".....kbbk.......",
    "......kbk.......",
    ".......kk.......",
    "................",
    "................",
];
const NEXT: Icon = &[
    "................",
    "................",
    ".......kk.......",
    ".......kbk......",
    ".......kbbk.....",
    ".kkkkkkkbbbk....",
    ".kbBBBBBBBBbk...",
    ".kbBBBBBBBBBbk..",
    ".kbBBBBBBBBBbk..",
    ".kbBBBBBBBBbk...",
    ".kkkkkkkbbbk....",
    ".......kbbk.....",
    ".......kbk......",
    ".......kk.......",
    "................",
    "................",
];
const ZOOM_OUT: Icon = &[
    "................",
    "....kkkkk.......",
    "..kkwwwwwkk.....",
    "..kwwwwwwwk.....",
    ".kwwwwwwwwwk....",
    ".kwwwwwwwwwk....",
    ".kwwbbbbbwwk....",
    ".kwwwwwwwwwk....",
    ".kwwwwwwwwwk....",
    "..kwwwwwwwk.....",
    "..kkwwwwwkkk....",
    "....kkkkk.kYk...",
    "...........kYk..",
    "............kYk.",
    ".............kk.",
    "................",
];
const ZOOM_IN: Icon = &[
    "................",
    "....kkkkk.......",
    "..kkwwwwwkk.....",
    "..kwwwwwwwk.....",
    ".kwwwwbwwwwk....",
    ".kwwwwbwwwwk....",
    ".kwwbbbbbwwk....",
    ".kwwwwbwwwwk....",
    ".kwwwwbwwwwk....",
    "..kwwwwwwwk.....",
    "..kkwwwwwkkk....",
    "....kkkkk.kYk...",
    "...........kYk..",
    "............kYk.",
    ".............kk.",
    "................",
];
const ACTUAL: Icon = &[
    "................",
    ".kkkkkkkkkkkkkk.",
    ".kwwwwwwwwwwwwk.",
    ".kwwbwwwwwwbwwk.",
    ".kwbbwwwwwbbwwk.",
    ".kwwbwwbwwwbwwk.",
    ".kwwbwwbwwwbwwk.",
    ".kwwbwwwwwwbwwk.",
    ".kwwbwwbwwwbwwk.",
    ".kwwbwwbwwwbwwk.",
    ".kwbbbwwwwbbbwk.",
    ".kwwwwwwwwwwwwk.",
    ".kkkkkkkkkkkkkk.",
    "................",
    "................",
    "................",
];
const FIT: Icon = &[
    "................",
    ".kkkkkkkkkkkkkk.",
    ".kbbbwwwwwwbbbk.",
    ".kbbwwwwwwwwbbk.",
    ".kbwbwwwwwwbwbk.",
    ".kwwwbwwwwbwwwk.",
    ".kwwwwwwwwwwwwk.",
    ".kwwwwwwwwwwwwk.",
    ".kwwwbwwwwbwwwk.",
    ".kbwbwwwwwwbwbk.",
    ".kbbwwwwwwwwbbk.",
    ".kbbbwwwwwwbbbk.",
    ".kkkkkkkkkkkkkk.",
    "................",
    "................",
    "................",
];
/// Pages one under the other with nothing between, and the way they go.
const STRIP: Icon = &[
    ".kkkkkkkkk......",
    ".kwwwwwwwk......",
    ".kwcccccwk......",
    ".kwcccccwk..kk..",
    ".kwcccccwk..kk..",
    ".kwoooccwk..kk..",
    ".kwoooccwk..kk..",
    ".kdodododk..kk..",
    ".kwoooyywk..kk..",
    ".kwoooyywk..kk..",
    ".kwyyyyywkkkkkkk",
    ".kwyyyyywk.kkkk.",
    ".kwyyyyywk..kk..",
    ".kwwwwwwwk......",
    ".kkkkkkkkk......",
    "................",
];
const PLAY: Icon = &[
    "................",
    ".kkkkkkkkkkkkkk.",
    ".kwwwwwwwwwwwwk.",
    ".kwwwkkwwwwwwwk.",
    ".kwwwkGkkwwwwwk.",
    ".kwwwkGGGkkwwwk.",
    ".kwwwkGGGGGkwwk.",
    ".kwwwkGGGkkwwwk.",
    ".kwwwkGkkwwwwwk.",
    ".kwwwkkwwwwwwwk.",
    ".kwwwwwwwwwwwwk.",
    ".kkkkkkkkkkkkkk.",
    ".......kk.......",
    ".....kkkkkk.....",
    "................",
    "................",
];
const STOP: Icon = &[
    "................",
    ".kkkkkkkkkkkkkk.",
    ".kwwwwwwwwwwwwk.",
    ".kwwwkkkkkkwwwk.",
    ".kwwwkooookwwwk.",
    ".kwwwkooookwwwk.",
    ".kwwwkooookwwwk.",
    ".kwwwkooookwwwk.",
    ".kwwwkkkkkkwwwk.",
    ".kwwwwwwwwwwwwk.",
    ".kwwwwwwwwwwwwk.",
    ".kkkkkkkkkkkkkk.",
    ".......kk.......",
    ".....kkkkkk.....",
    "................",
    "................",
];
const PENCIL: Icon = &[
    "................",
    "...........kk...",
    "..........kook..",
    ".........kyook..",
    "........kyyyk...",
    ".......kyyyk....",
    "......kyyyk.....",
    ".....kyyyk......",
    "....kyyyk.......",
    "...kyyyk........",
    "..kwyyk.........",
    "..kwwk..........",
    "..kkk...........",
    "..k.............",
    "....ddddddddd...",
    "................",
];
const BIN: Icon = &[
    "................",
    "......kkkk......",
    "..kkkkkkkkkkkk..",
    "..kwggggggggdk..",
    "..kkkkkkkkkkkk..",
    "...kwgdgdgddk...",
    "...kwgdgdgddk...",
    "...kwgdgdgddk...",
    "...kwgdgdgddk...",
    "...kwgdgdgddk...",
    "...kwgdgdgddk...",
    "...kwgdgdgddk...",
    "...kwggggggdk...",
    "...kkkkkkkkkk...",
    "................",
    "................",
];
const HELP: Icon = &[
    "................",
    "....kkkkkkk.....",
    "...kyyyyyyyk....",
    "..kyykkkkyyyk...",
    "..kykkyykkyyk...",
    "..kyyyyykkyyk...",
    "..kyyyykkyyyk...",
    "..kyyykkyyyyk...",
    "..kyyykkyyyyk...",
    "..kyyyyyyyyyk...",
    "..kyyykkyyyyk...",
    "...kyykkyyyk....",
    "....kkkkkyyk....",
    "........kyyk....",
    ".........kkk....",
    "................",
];
const UNDO: Icon = &[
    "................",
    "................",
    "....k...........",
    "...kk...........",
    "..kbkkkkkk......",
    ".kbbbbbbbbkk....",
    "..kbkkkkkbbbk...",
    "...kk....kkbbk..",
    "....k......kbk..",
    "...........kbk..",
    "...........kbk..",
    "..........kbbk..",
    ".....kkkkkbbk...",
    ".....kbbbbkk....",
    ".....kkkkk......",
    "................",
];
const DISK: Icon = &[
    "................",
    ".kkkkkkkkkkkkkk.",
    ".kbkwwwwwwwwkbk.",
    ".kbkwddddddwkbk.",
    ".kbkwwwwwwwwkbk.",
    ".kbkwddddddwkbk.",
    ".kbkwwwwwwwwkbk.",
    ".kbbkkkkkkkkbbk.",
    ".kbbbbbbbbbbbbk.",
    ".kbbkkkkkkkkbbk.",
    ".kbbkgggkkgkbbk.",
    ".kbbkgggkkgkbbk.",
    ".kbbkgggggGkbbk.",
    "..kkkkkkkkkkkkk.",
    "................",
    "................",
];
const BOX_ZOOM: Icon = &[
    "k.k.k.k.k.k.....",
    "................",
    "k...kkkkk.k.....",
    "..kkwwwwwkk.....",
    "k.kwwwwwwwk.....",
    ".kwwwwwwwwwk....",
    "kkwwwwwwwwwk....",
    ".kwwwwwwwwwk....",
    "k.kwwwwwwwk.....",
    "..kkwwwwwkkk....",
    "k.k.kkkkk.kYk...",
    "...........kYk..",
    "............kYk.",
    ".............kk.",
    "................",
    "................",
];
const CROP: Icon = &[
    "................",
    "...kk...........",
    "...kk...........",
    ".kkkkkkkkkkkk...",
    ".kkkkkkkkkkkk...",
    "...kkcccccckk...",
    "...kkcccccckk...",
    "...kkcccccckk...",
    "...kkccGGcckk...",
    "...kkcGGGGckk...",
    "...kkGGGGGGkk...",
    "...kkkkkkkkkkkk.",
    "...kkkkkkkkkkkk.",
    "...........kk...",
    "...........kk...",
    "................",
];
const BLACK_BOX: Icon = &[
    "................",
    ".kkkkkkkkkkkkkk.",
    ".kwwwwwwwwwwwwk.",
    ".kwddddddddddwk.",
    ".kwwwwwwwwwwwwk.",
    ".kwkkkkkkkkkwwk.",
    ".kwkkkkkkkkkwwk.",
    ".kwkkkkkkkkkwwk.",
    ".kwwwwwwwwwwwwk.",
    ".kwddddddddddwk.",
    ".kwwwwwwwwwwwwk.",
    ".kwdddddddwwwwk.",
    ".kwwwwwwwwwwwwk.",
    ".kkkkkkkkkkkkkk.",
    "................",
    "................",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_square() {
        for groups in [VIEWING, EDITING] {
            for t in groups.iter().flat_map(|g| g.iter()) {
                assert!(t.icon().len() == 16 && t.icon().iter().all(|r| r.len() == 16), "{t:?}");
            }
        }
        assert!(STOP.len() == 16 && STOP.iter().all(|r| r.len() == 16));
    }

    #[test]
    fn toolbars_fit_the_narrowest_window() {
        for editing in [false, true] {
            let (bar, lines) = layout(editing);
            for (i, (t, r)) in bar.iter().enumerate() {
                assert!(r.right() + 4 <= crate::MIN_W, "{t:?} is past the window's edge: {r:?}");
                assert!(text_width(t.label()) + 6 <= r.w, "{t:?}'s word doesn't fit");
                assert!(r.bottom() < TOOLBAR_H - 2);
                assert!(bar[i + 1..].iter().all(|(_, o)| !o.overlaps(r)), "{t:?} overlaps another button");
                assert!(lines.iter().all(|x| x + 1 < r.x || *x >= r.right()), "a line is drawn over {t:?}");
                assert_eq!(at(editing, r.x + 1, r.y + 1), Some(*t));
            }
        }
    }

    #[test]
    fn hints_fit_the_status_bar() {
        // The first field, in the narrowest window it isn't cut in.
        for groups in [VIEWING, EDITING] {
            for t in groups.iter().flat_map(|g| g.iter()) {
                assert!(t.hint().len() <= 34, "{t:?}");
            }
        }
    }
}
