//! ferro-associations: Retro Windows 95 File Types & Associations Manager.

use ferro_associations::config::{default_associations, load_associations, save_associations, AssociationEntry};
use ferro_associations::view::{self, cycle_preset, draw, hit, DialogState, Hit, State, CONTROLS, DLG_OK_BTN, H, LIST_RECT, ROW_H, W};
use ferro_ui::{FocusKey, Key, Keymap, Res};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

/// The middle of the OK button.
fn view_ok() -> (i32, i32) {
    let r = ferro_associations::view::OK_BTN;
    (r.x + r.w / 2, r.y + r.h / 2)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("ferro-associations: {e}");
    }
}

fn run() -> Res<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let (sw, sh) = (screen.width_in_pixels as i32, screen.height_in_pixels as i32);

    let entries = load_associations();
    let ext_arg = std::env::args().nth(1);
    let mut dialog = None;
    let selected = if let Some(ref ext) = ext_arg {
        let clean = ext.trim().trim_start_matches('.').to_lowercase();
        if let Some(pos) = entries.iter().position(|e| e.ext.eq_ignore_ascii_case(&clean)) {
            pos
        } else {
            dialog = Some(DialogState::AddType { ext: clean, cmd: "wine %f".into(), active_field: 1 });
            0
        }
    } else {
        0
    };
    let visible = (view::ROWS.h / ROW_H) as usize;
    let scroll = if selected >= visible { selected - visible + 1 } else { 0 };
    let mut state = State { entries, selected, scroll, applied: true, dialog, focus: None };
    let keymap = Keymap::load(&conn)?;

    let win = conn.generate_id()?;
    let gc = conn.generate_id()?;

    let (wx, wy) = ((sw - W) / 2, (sh - H) / 2);
    let values =
        CreateWindowAux::new().background_pixel(screen.white_pixel).event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS);

    conn.create_window(
        screen.root_depth,
        win,
        screen.root,
        wx as i16,
        wy as i16,
        W as u16,
        H as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        screen.root_visual,
        &values,
    )?;

    let title = "File Types";
    let wm_protocols = conn.intern_atom(false, b"WM_PROTOCOLS")?.reply()?.atom;
    let wm_delete = conn.intern_atom(false, b"WM_DELETE_WINDOW")?.reply()?.atom;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    conn.change_property32(PropMode::REPLACE, win, wm_protocols, AtomEnum::ATOM, &[wm_delete])?;

    let fit = ferro_ui::Fit::new(&conn, win, "ferro-associations", (W, H))?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;
    conn.map_window(win)?;
    conn.flush()?;

    let repaint = |state: &State| -> Res<()> {
        let mut s = fit.surface(view::ZONES, view::BANDS);
        draw(&mut s, state);
        fit.show(&conn, gc, screen.root_depth, &s)
    };

    repaint(&state)?;

    // A key press handed on as a click on the focused button.
    let mut pending: Option<Event> = None;
    loop {
        let event = match pending.take() {
            Some(e) => e,
            None => fit.event(conn.wait_for_event()?),
        };
        let visible = fit.rows(view::ROWS, ROW_H);
        match event {
            Event::ClientMessage(_) => break,
            Event::Expose(_) => {
                repaint(&state)?;
            }
            Event::KeyPress(e) => {
                let key = keymap.typed(&e);

                if let Some(ref mut dlg) = state.dialog {
                    match key {
                        _ if ferro_ui::dialog_answer(key) == Some(false) => {
                            state.dialog = None;
                            repaint(&state)?;
                        }
                        _ if ferro_ui::dialog_answer(key) == Some(true) => {
                            pending = Some(ferro_ui::click_event(win, DLG_OK_BTN.x + 5, DLG_OK_BTN.y + 5));
                        }
                        Key::Next => {
                            if let DialogState::AddType { ref mut active_field, .. } = dlg {
                                *active_field = (*active_field + 1) % 2;
                                repaint(&state)?;
                            }
                        }
                        Key::Backspace => {
                            match dlg {
                                DialogState::AddType { ext, cmd, active_field } => {
                                    if *active_field == 0 {
                                        ext.pop();
                                    } else {
                                        cmd.pop();
                                    }
                                }
                                DialogState::EditCommand { cmd } => {
                                    cmd.pop();
                                }
                            }
                            repaint(&state)?;
                        }
                        Key::Char(c) if !c.is_control() => {
                            match dlg {
                                DialogState::AddType { ext, cmd, active_field } => {
                                    if *active_field == 0 {
                                        if ext.len() < 12 {
                                            ext.push(c);
                                        }
                                    } else if cmd.len() < 100 {
                                        cmd.push(c);
                                    }
                                }
                                DialogState::EditCommand { cmd } => {
                                    if cmd.len() < 100 {
                                        cmd.push(c);
                                    }
                                }
                            }
                            repaint(&state)?;
                        }
                        _ => {}
                    }
                    continue;
                }

                match (key, ferro_ui::focus_key(&e, key, state.focus, &CONTROLS)) {
                    _ if ferro_ui::dialog_answer(key) == Some(false) => break,
                    (_, FocusKey::Moved(f)) => state.focus = f,
                    (_, FocusKey::Click(x, y)) => pending = Some(ferro_ui::click_event(win, x, y)),
                    _ if ferro_ui::dialog_answer(key) == Some(true) => {
                        let r = view_ok();
                        pending = Some(ferro_ui::click_event(win, r.0, r.1));
                    }
                    (Key::Up, _) if state.selected > 0 => state.selected -= 1,
                    (Key::Down, _) if state.selected + 1 < state.entries.len() => state.selected += 1,
                    _ => continue,
                }
                // Keep the chosen row in sight.
                if state.selected < state.scroll {
                    state.scroll = state.selected;
                } else if state.selected >= state.scroll + visible {
                    state.scroll = state.selected + 1 - visible;
                }
                repaint(&state)?;
            }
            Event::ButtonPress(e) => {
                if e.detail == 4 {
                    if state.scroll > 0 {
                        state.scroll -= 1;
                        repaint(&state)?;
                    }
                    continue;
                } else if e.detail == 5 {
                    if state.scroll + visible < state.entries.len() {
                        state.scroll += 1;
                        repaint(&state)?;
                    }
                    continue;
                }

                let (x, y) = (i32::from(e.event_x), i32::from(e.event_y));
                let on = match fit.row(view::ROWS, ROW_H) {
                    Some(row) if state.dialog.is_none() && LIST_RECT.contains(x, y) => {
                        let i = state.scroll + row;
                        if i < state.entries.len() {
                            Hit::Select(i)
                        } else {
                            Hit::Nothing
                        }
                    }
                    _ => hit(x, y, &state),
                };
                match on {
                    Hit::Select(idx) => {
                        state.selected = idx;
                        repaint(&state)?;
                    }
                    Hit::AddType => {
                        state.dialog = Some(DialogState::AddType { ext: String::new(), cmd: "wine %f".into(), active_field: 0 });
                        repaint(&state)?;
                    }
                    Hit::EditCommand => {
                        if let Some(entry) = state.entries.get(state.selected) {
                            state.dialog = Some(DialogState::EditCommand { cmd: entry.command.clone() });
                            repaint(&state)?;
                        }
                    }
                    Hit::RemoveType => {
                        if state.entries.len() > 1 && state.selected < state.entries.len() {
                            state.entries.remove(state.selected);
                            if state.selected >= state.entries.len() {
                                state.selected = state.entries.len() - 1;
                            }
                            state.applied = false;
                            repaint(&state)?;
                        }
                    }
                    Hit::CyclePreset => {
                        if let Some(entry) = state.entries.get_mut(state.selected) {
                            entry.command = cycle_preset(&entry.ext, &entry.command);
                            state.applied = false;
                            repaint(&state)?;
                        }
                    }
                    Hit::RestoreDefaults => {
                        state.entries = default_associations();
                        state.selected = 0;
                        state.scroll = 0;
                        state.applied = false;
                        repaint(&state)?;
                    }
                    Hit::DialogOk => {
                        match state.dialog.take() {
                            Some(DialogState::AddType { ext, cmd, .. }) => {
                                let clean_ext = ext.trim().trim_start_matches('.').to_lowercase();
                                if !clean_ext.is_empty() {
                                    let desc = format!("{} File", clean_ext.to_uppercase());
                                    let new_cmd = if cmd.trim().is_empty() { format!("{clean_ext} %f") } else { cmd.trim().to_string() };
                                    if let Some(existing) = state.entries.iter_mut().find(|e| e.ext.eq_ignore_ascii_case(&clean_ext)) {
                                        existing.command = new_cmd;
                                    } else {
                                        state.entries.push(AssociationEntry { ext: clean_ext, desc, command: new_cmd });
                                        state.selected = state.entries.len() - 1;
                                    }
                                    state.applied = false;
                                }
                            }
                            Some(DialogState::EditCommand { cmd }) => {
                                if let Some(entry) = state.entries.get_mut(state.selected) {
                                    entry.command = cmd.trim().to_string();
                                    state.applied = false;
                                }
                            }
                            None => {}
                        }
                        repaint(&state)?;
                    }
                    Hit::DialogCancel => {
                        state.dialog = None;
                        repaint(&state)?;
                    }
                    Hit::DialogFocusField(field) => {
                        if let Some(DialogState::AddType { ref mut active_field, .. }) = state.dialog {
                            *active_field = field;
                            repaint(&state)?;
                        }
                    }
                    Hit::Apply => {
                        save_associations(&state.entries);
                        state.applied = true;
                        repaint(&state)?;
                    }
                    Hit::Ok => {
                        if !state.applied {
                            save_associations(&state.entries);
                        }
                        break;
                    }
                    Hit::Cancel => break,
                    Hit::Nothing => {}
                }
            }
            _ => {}
        }
    }

    Ok(())
}
