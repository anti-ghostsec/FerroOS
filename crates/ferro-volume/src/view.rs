//! Retro Windows 95 Volume Control multi-channel mixer view and hit-testing.
//! Supports ALSA Master and selective per-app audio streams (Browser, Video Player, etc.) via MPRIS,
//! the microphone's volume (up to twice as loud) with how loud it hears you,
//! and which speakers the sound comes out of (ferro-audio).

use ferro_gfx::{color, icons, Bands, Bevel, Rect, Surface, GLYPH_H, GLYPH_W};

pub const COL_W: i32 = 94;
pub const PAD_X: i32 = 8;
pub const GAP_X: i32 = 6;
/// Where the mixer's columns end, and the "Play sound on" row begins.
pub const MIXER_H: i32 = 236;
pub const H: i32 = 286;
/// Wide enough for an output's name.
pub const MIN_W: i32 = 380;

pub const OUTPUT_Y: i32 = 256;

pub const TRACK_OFFSET_X: i32 = 44;
pub const TRACK_Y: i32 = 42;
pub const TRACK_H: i32 = 96;
pub const TRACK_W: i32 = 6;
/// What takes up the room of a higher window (a wider one spreads its
/// columns): the sliders.
pub const BANDS: Bands = &[(TRACK_Y, TRACK_Y + TRACK_H)];

pub const KNOB_W: i32 = 24;
pub const KNOB_H: i32 = 14;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    Master,
    /// What every program records: 100 is as the microphone gives it, 200
    /// twice as loud.
    Microphone,
    Mpris {
        dest: String,
    },
}

impl ChannelKind {
    /// The top of its slider.
    pub fn max(&self) -> u8 {
        match self {
            ChannelKind::Microphone => 200,
            _ => 100,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelState {
    pub kind: ChannelKind,
    pub label: String,
    pub sublabel: String,
    pub volume: u8,
    pub muted: bool,
    pub saved_volume: u8,
}

/// A way for the sound out: the jacks, a monitor's HDMI...
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub id: String,
    pub plugged: bool,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub channels: Vec<ChannelState>,
    pub selected_col: usize,
    pub dragging: Option<usize>,
    pub outputs: Vec<Output>,
    /// The output the sound comes out of, in `outputs`.
    pub output: Option<usize>,
    /// How loud the microphone hears now, 0-100 (from quiet to as loud as
    /// it goes), while the window is open.
    pub mic_level: u8,
    /// Echo cancelling (what's played taken out of what's recorded), on or
    /// off; None where it can't be had (no microphone, or no loopback card).
    pub echo: Option<bool>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            channels: vec![ChannelState {
                kind: ChannelKind::Master,
                label: "Volume".to_string(),
                sublabel: "Master".to_string(),
                volume: 75,
                muted: false,
                saved_volume: 75,
            }],
            selected_col: 0,
            dragging: None,
            outputs: Vec::new(),
            output: None,
            mic_level: 0,
            echo: None,
        }
    }
}

pub fn window_width(num_cols: usize) -> i32 {
    let n = num_cols.max(1) as i32;
    (PAD_X * 2 + n * COL_W + (n - 1) * GAP_X).max(MIN_W)
}

pub fn output_box(w: i32) -> Rect {
    Rect::new(PAD_X, OUTPUT_Y, w - PAD_X * 2 - 22 * 2 - 52 - 8, 22)
}

pub fn output_prev(w: i32) -> Rect {
    let b = output_box(w);
    Rect::new(b.x + b.w + 2, OUTPUT_Y, 22, 22)
}

pub fn output_next(w: i32) -> Rect {
    let p = output_prev(w);
    Rect::new(p.x + 22, OUTPUT_Y, 22, 22)
}

pub fn output_test(w: i32) -> Rect {
    Rect::new(w - PAD_X - 52, OUTPUT_Y, 52, 22)
}

/// The output after (or before) the one in use, round and round.
pub fn step_output(state: &State, forward: bool) -> Option<usize> {
    let n = state.outputs.len();
    if n == 0 {
        return None;
    }
    Some(match state.output {
        None => 0,
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
    })
}

fn fit(text: &str, w: i32) -> String {
    let max = (w / GLYPH_W).max(0) as usize;
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut t: String = text.chars().take(max.saturating_sub(3)).collect();
        t.push_str("...");
        t
    }
}

pub fn col_x(i: usize, num_cols: usize, total_w: i32) -> i32 {
    // Room over is shared out between them and at the ends.
    let (i, n) = (i as i32, num_cols.max(1) as i32);
    let over = (total_w - PAD_X * 2 - n * COL_W - (n - 1) * GAP_X).max(0);
    PAD_X + i * (COL_W + GAP_X) + over * (i + 1) / (n + 1)
}

/// Where the knob is for `volume`, on a slider up to `max`.
pub fn knob_y(volume: u8, max: u8) -> i32 {
    let max = i32::from(max.max(1));
    let vol = i32::from(volume).min(max);
    let travel = TRACK_H - KNOB_H;
    TRACK_Y + travel - (vol * travel) / max
}

/// The volume at `y`, on a slider up to `max` (in fives above 100).
pub fn volume_from_y(y: i32, max: u8) -> u8 {
    let max = i32::from(max.max(1));
    let travel = TRACK_H - KNOB_H;
    let clamped = (y - TRACK_Y).clamp(0, travel);
    let inverted = travel - clamped;
    let v = ((inverted * max + travel / 2) / travel).clamp(0, max);
    (if max > 100 { (v + 2) / 5 * 5 } else { v }).clamp(0, max) as u8
}

/// The level meter beside the microphone's slider.
pub fn meter_rect(cx: i32) -> Rect {
    Rect::new(cx + TRACK_OFFSET_X + TRACK_W + 14, TRACK_Y, 10, TRACK_H)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Slider(usize, u8),
    ToggleMute(usize),
    ToggleEcho,
    OutputPrev,
    OutputNext,
    OutputTest,
    Close,
    SelectCol(usize),
    Nothing,
}

pub fn hit(x: i32, y: i32, w: i32, state: &State) -> Hit {
    let num_cols = state.channels.len();

    if !state.outputs.is_empty() {
        if output_prev(w).contains(x, y) {
            return Hit::OutputPrev;
        }
        if output_next(w).contains(x, y) {
            return Hit::OutputNext;
        }
    }
    if output_test(w).contains(x, y) {
        return Hit::OutputTest;
    }

    // Check OK button (located in Master column)
    if num_cols > 0 {
        let m_cx = col_x(0, num_cols, w);
        let ok_rect = Rect::new(m_cx + (COL_W - 54) / 2, 198, 54, 22);
        if ok_rect.contains(x, y) {
            return Hit::Close;
        }
    }

    for (i, ch) in state.channels.iter().enumerate() {
        let cx = col_x(i, num_cols, w);
        let col_rect = Rect::new(cx, 8, COL_W, 218);
        if !col_rect.contains(x, y) {
            continue;
        }

        // Mute checkbox area
        let mute_area = Rect::new(cx + 6, 168, COL_W - 12, 18);
        if mute_area.contains(x, y) {
            return Hit::ToggleMute(i);
        }

        // The microphone's "No echo"
        if ch.kind == ChannelKind::Microphone && state.echo.is_some() && echo_area(cx).contains(x, y) {
            return Hit::ToggleEcho;
        }

        // Slider track / knob area
        let track_x = cx + TRACK_OFFSET_X;
        let track_hit_area = Rect::new(track_x - 14, TRACK_Y - 4, TRACK_W + 28, TRACK_H + 8);
        if track_hit_area.contains(x, y) {
            return Hit::Slider(i, volume_from_y(y, ch.kind.max()));
        }

        // Clicking anywhere else in the column selects it
        return Hit::SelectCol(i);
    }

    Hit::Nothing
}

/// The microphone column's "No echo" box and its words.
pub fn echo_area(cx: i32) -> Rect {
    Rect::new(cx + 6, 198, COL_W - 12, 20)
}

pub fn draw(s: &mut Surface, w: i32, state: &State) {
    s.fill(Rect::new(0, 0, w, H), color::FACE);
    draw_output(s, w, state);

    let num_cols = state.channels.len();
    for (i, ch) in state.channels.iter().enumerate() {
        let cx = col_x(i, num_cols, w);
        let is_selected = i == state.selected_col;

        // Group box
        let group = Rect::new(cx, 8, COL_W, 218);
        s.bevel(group, Bevel::Sunken);

        // Group Title plate
        let title_w = (COL_W - 14).min(ch.label.len() as i32 * GLYPH_W + 24);
        let title_rect = Rect::new(cx + (COL_W - title_w) / 2, 3, title_w, GLYPH_H + 4);
        s.fill(title_rect, color::FACE);

        // Icon + Label
        let icon = match ch.kind {
            ChannelKind::Master => icons::SPEAKER,
            ChannelKind::Microphone => icons::MICROPHONE,
            ChannelKind::Mpris { .. } if ch.label.contains("Browser") => icons::BROWSER,
            _ => icons::SPEAKER,
        };
        s.sprite(title_rect.x + 2, 4, icon, 1);
        let text_col = if is_selected { color::NAVY } else { color::BLACK };
        s.text(title_rect.x + 18, 5, &ch.label, text_col);

        // Sublabel (e.g. "Master", "Wisp", "MPV")
        let max_chars = ((COL_W - 8) / GLYPH_W) as usize;
        let sub = if ch.sublabel.len() > max_chars { format!("{}.", &ch.sublabel[..max_chars.saturating_sub(1)]) } else { ch.sublabel.clone() };
        let sub_w = sub.len() as i32 * GLYPH_W;
        let sub_x = cx + (COL_W - sub_w).max(0) / 2;
        s.text(sub_x, 23, &sub, color::SHADOW);

        // Track
        let track_x = cx + TRACK_OFFSET_X;
        let track = Rect::new(track_x, TRACK_Y, TRACK_W, TRACK_H);
        s.bevel(track, Bevel::Sunken);

        // Tick marks along the track (5 ticks: 100%, 75%, 50%, 25%, 0%;
        // the microphone's 200% to 0%, 100% in the middle)
        for t in 0..=4 {
            let ty = TRACK_Y + (t * (TRACK_H - 2)) / 4;
            s.hline(track_x - 7, ty, 5, color::SHADOW);
            s.hline(track_x + TRACK_W + 2, ty, 5, color::SHADOW);
        }

        // Max and Min labels
        s.text(track_x - 26, TRACK_Y, "Max", color::BLACK);
        s.text(track_x - 26, TRACK_Y + TRACK_H - GLYPH_H, "Min", color::BLACK);

        // How loud the microphone hears: green, then yellow, red where
        // it's too loud (clipped).
        if ch.kind == ChannelKind::Microphone {
            s.placed(meter_rect(cx), |s, m| {
                s.fill(m, color::BLACK);
                s.bevel(m, Bevel::Sunken);
                let inner = m.h - 4;
                let lit = i32::from(if ch.muted { 0 } else { state.mic_level.min(100) }) * inner / 100;
                for y in 0..lit {
                    let at = y * 100 / inner.max(1);
                    let c = if at >= 90 {
                        color::RED
                    } else if at >= 70 {
                        0xE0E000
                    } else {
                        0x00C000
                    };
                    s.hline(m.x + 2, m.y + m.h - 3 - y, m.w - 4, c);
                }
            });
        }

        // Knob
        let k_y = knob_y(ch.volume, ch.kind.max());
        let knob = Rect::new(track_x - (KNOB_W - TRACK_W) / 2, k_y, KNOB_W, KNOB_H);
        s.kept(knob, |s, knob| {
            s.fill(knob, color::FACE);
            s.bevel(knob, Bevel::Raised);
            // Ridge line on knob
            s.hline(knob.x + 3, knob.y + KNOB_H / 2, KNOB_W - 6, color::SHADOW);
        });

        // Percentage display
        let pct_str = format!("{}%", ch.volume);
        let px = cx + (COL_W - (pct_str.len() as i32 * GLYPH_W)) / 2;
        s.text(px, TRACK_Y + TRACK_H + 5, &pct_str, if ch.muted { color::SHADOW } else { color::NAVY });

        // Mute Checkbox
        let check_box = Rect::new(cx + 8, 170, 13, 13);
        s.fill(check_box, color::WHITE);
        s.bevel(check_box, Bevel::Sunken);
        if ch.muted {
            s.sprite(check_box.x, check_box.y, icons::GLYPH_CHECK, 1);
        }
        let mute_text = match ch.kind {
            ChannelKind::Master => "Mute all",
            ChannelKind::Microphone | ChannelKind::Mpris { .. } => "Mute",
        };
        s.text(cx + 24, 171, mute_text, if ch.muted { color::RED } else { color::BLACK });

        // Bottom area:
        // Col 0 gets "OK" button; other columns get app tag
        if i == 0 {
            let ok_rect = Rect::new(cx + (COL_W - 54) / 2, 198, 54, 22);
            ferro_ui::default_button(s, ok_rect, "OK", true);
        } else if let (ChannelKind::Microphone, Some(on)) = (&ch.kind, state.echo) {
            // Echo cancelling: what the speakers play taken out of what
            // the microphone records.
            let check_box = Rect::new(cx + 8, 202, 13, 13);
            s.fill(check_box, color::WHITE);
            s.bevel(check_box, Bevel::Sunken);
            if on {
                s.sprite(check_box.x, check_box.y, icons::GLYPH_CHECK, 1);
            }
            s.text(cx + 24, 203, "No echo", color::BLACK);
        } else {
            let badge_rect = Rect::new(cx + 8, 200, COL_W - 16, 18);
            s.bevel(badge_rect, Bevel::Sunken);
            let tag = match ch.label.as_str() {
                "Browser" => "Web",
                "Video" => "Player",
                "Mic" => "Input",
                _ => "Media",
            };
            let tw = tag.len() as i32 * GLYPH_W;
            s.text(cx + (COL_W - tw) / 2, 203, tag, color::BLACK);
        }
    }
}

fn draw_output(s: &mut Surface, w: i32, state: &State) {
    s.hline(PAD_X, MIXER_H - 2, w - PAD_X * 2, color::SHADOW);
    s.hline(PAD_X, MIXER_H - 1, w - PAD_X * 2, color::WHITE);
    s.text(PAD_X, OUTPUT_Y - GLYPH_H - 4, "Play sound on:", color::BLACK);
    let current = state.output.and_then(|i| state.outputs.get(i));
    if let Some(o) = current.filter(|o| !o.plugged) {
        let note = if o.label.contains("HDMI") { "(no monitor plugged in)" } else { "(nothing plugged in)" };
        s.text(PAD_X + 15 * GLYPH_W, OUTPUT_Y - GLYPH_H - 4, note, color::RED);
    }
    let b = output_box(w);
    s.fill(b, color::WHITE);
    s.bevel(b, Bevel::Sunken);
    let (label, fg) = match current {
        Some(o) => (o.label.as_str(), color::BLACK),
        None if state.outputs.is_empty() => ("No sound card was found", color::SHADOW),
        None => ("(choose one)", color::SHADOW),
    };
    s.text(b.x + 5, b.y + (b.h - GLYPH_H) / 2, &fit(label, b.w - 10), fg);
    let some = !state.outputs.is_empty();
    ferro_ui::button(s, output_prev(w), "<", some);
    ferro_ui::button(s, output_next(w), ">", some);
    ferro_ui::button(s, output_test(w), "Test", current.is_some());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_conversion_endpoints() {
        assert_eq!(knob_y(100, 100), TRACK_Y);
        assert_eq!(knob_y(0, 100), TRACK_Y + TRACK_H - KNOB_H);

        assert_eq!(volume_from_y(TRACK_Y, 100), 100);
        assert_eq!(volume_from_y(TRACK_Y + TRACK_H - KNOB_H, 100), 0);
        assert_eq!(volume_from_y(TRACK_Y - 50, 100), 100);
        assert_eq!(volume_from_y(TRACK_Y + TRACK_H + 50, 100), 0);
    }

    #[test]
    fn the_microphone_goes_to_twice_as_loud() {
        let travel = TRACK_H - KNOB_H;
        assert_eq!(knob_y(200, 200), TRACK_Y);
        assert_eq!(knob_y(100, 200), TRACK_Y + travel / 2);
        assert_eq!(volume_from_y(TRACK_Y, 200), 200);
        assert_eq!(volume_from_y(TRACK_Y + travel / 2, 200), 100);
        assert_eq!(volume_from_y(TRACK_Y + travel, 200), 0);
        // Back where it was: the knob's place gives the same volume.
        for v in (0..=200).step_by(5) {
            assert_eq!(volume_from_y(knob_y(v, 200), 200), v, "{v}");
        }
        // Its meter fits in its column, clear of the slider's ticks.
        let m = meter_rect(col_x(1, 2, window_width(2)));
        let cx = col_x(1, 2, window_width(2));
        assert!(m.x > cx + TRACK_OFFSET_X + TRACK_W + 7 && m.x + m.w < cx + COL_W - 4);
        let mut state = State::default();
        state.channels.push(ChannelState {
            kind: ChannelKind::Microphone,
            label: "Mic".into(),
            sublabel: "Recording".into(),
            volume: 150,
            muted: false,
            saved_volume: 150,
        });
        state.mic_level = 95;
        let w = window_width(2);
        let mut s = Surface::new(w as usize, H as usize);
        draw(&mut s, w, &state);
        assert_eq!(hit(cx + TRACK_OFFSET_X + 2, TRACK_Y, w, &state), Hit::Slider(1, 200));
    }

    #[test]
    fn multi_col_width_and_hit() {
        let mut state = State::default();
        assert_eq!(window_width(1), MIN_W);
        assert_eq!(window_width(4), 410);

        // Click OK on single col
        let w = window_width(1);
        let m_cx = col_x(0, 1, w);
        assert_eq!(hit(m_cx + 27, 209, w, &state), Hit::Close);

        // Add second col (Browser)
        state.channels.push(ChannelState {
            kind: ChannelKind::Mpris { dest: "org.mpris.MediaPlayer2.firefox".to_string() },
            label: "Browser".to_string(),
            sublabel: "Wisp".to_string(),
            volume: 80,
            muted: false,
            saved_volume: 80,
        });

        let w2 = window_width(2);
        let col1_x = col_x(1, 2, w2);
        assert_eq!(hit(col1_x + 10, 175, w2, &state), Hit::ToggleMute(1));
    }

    fn outputs(n: usize) -> Vec<Output> {
        (0..n).map(|i| Output { id: format!("pci-0000:0a:00.6:{i}"), plugged: i == 0, label: format!("Out {i}") }).collect()
    }

    #[test]
    fn output_row_fits_and_hits() {
        let w = window_width(1);
        let (b, p, n, t) = (output_box(w), output_prev(w), output_next(w), output_test(w));
        // In a row, inside the window, under the mixer, none on another.
        assert!(b.x + b.w <= p.x && p.x + p.w <= n.x && n.x + n.w <= t.x && t.x + t.w <= w - PAD_X);
        assert!(OUTPUT_Y > MIXER_H && OUTPUT_Y + b.h <= H);
        // Room for "Speakers / headphones (Realtek ALC897)", nearly.
        assert!(b.w / GLYPH_W >= 28);

        let mut state = State::default();
        assert_eq!(hit(p.x + 5, p.y + 5, w, &state), Hit::Nothing);
        state.outputs = outputs(3);
        assert_eq!(hit(p.x + 5, p.y + 5, w, &state), Hit::OutputPrev);
        assert_eq!(hit(n.x + 5, n.y + 5, w, &state), Hit::OutputNext);
        assert_eq!(hit(t.x + 5, t.y + 5, w, &state), Hit::OutputTest);
    }

    #[test]
    fn outputs_step_round() {
        let mut state = State::default();
        assert_eq!(step_output(&state, true), None);
        state.outputs = outputs(3);
        assert_eq!(step_output(&state, true), Some(0));
        state.output = Some(2);
        assert_eq!(step_output(&state, true), Some(0));
        state.output = Some(0);
        assert_eq!(step_output(&state, false), Some(2));
    }

    #[test]
    fn output_row_draws() {
        let mut state = State::default();
        let w = window_width(1);
        let mut s = Surface::new(w as usize, H as usize);
        draw(&mut s, w, &state);
        state.outputs = outputs(2);
        state.output = Some(1);
        draw(&mut s, w, &state);
    }
}
