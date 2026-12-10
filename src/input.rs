//! Keyboard and mouse input translation.

use crate::terminal::terminal::Terminal;
use crate::x11::X11;

const SHIFT: u16 = 1;
const LOCK: u16 = 2;
const CONTROL: u16 = 4;
const MOD1: u16 = 8;

fn special_key(keysym: u32) -> Option<&'static str> {
    Some(match keysym {
        0xff08 => "\x7f",       // BackSpace
        0xff09 => "\t",         // Tab
        0xff0d => "\r",         // Return
        0xff1b => "\x1b",       // Escape
        0xffff => "[3~",        // Delete
        0xff63 => "[2~",        // Insert
        0xff50 => "[H",         // Home
        0xff57 => "[F",         // End
        0xff51 => "[D",         // Left
        0xff52 => "[A",         // Up
        0xff53 => "[C",         // Right
        0xff54 => "[B",         // Down
        0xff55 => "[5~",        // Page Up
        0xff56 => "[6~",        // Page Down
        0xffbe => "OP",         // F1
        0xffbf => "OQ",         // F2
        0xffc0 => "OR",         // F3
        0xffc1 => "OS",         // F4
        0xffc2 => "[15~",       // F5
        0xffc3 => "[17~",       // F6
        0xffc4 => "[18~",       // F7
        0xffc5 => "[19~",       // F8
        0xffc6 => "[20~",       // F9
        0xffc7 => "[21~",       // F10
        0xffc8 => "[23~",       // F11
        0xffc9 => "[24~",       // F12
        _ => return None,
    })
}

fn keypad(keysym: u32, application: bool) -> Option<&'static str> {
    let k = match keysym {
        0xffb0 => "0",
        0xffb1 => "1",
        0xffb2 => "2",
        0xffb3 => "3",
        0xffb4 => "4",
        0xffb5 => "5",
        0xffb6 => "6",
        0xffb7 => "7",
        0xffb8 => "8",
        0xffb9 => "9",
        0xffaa => "*",
        0xffab => "+",
        0xffac => ",",
        0xffad => "-",
        0xffae => ".",
        0xffaf => "/",
        0xff8d => "\r",
        _ => return None,
    };
    if !application || k == "\r" {
        return Some(k);
    }
    Some(match k {
        "0" => "Op", "1" => "Oq", "2" => "Or", "3" => "Os",
        "4" => "Ot", "5" => "Ou", "6" => "Ov", "7" => "Ow",
        "8" => "Ox", "9" => "Oy", "*" => "Oj", "+" => "Ok",
        "," => "Ol", "-" => "Om", "." => "On", "/" => "Oo",
        _ => k,
    })
}

pub fn keysym_for(x: &X11, detail: u8, state: u16) -> u32 {
    let idx = detail.saturating_sub(x.min_keycode) as usize;
    let level = if state & (SHIFT | LOCK) != 0 { 1 } else { 0 };
    x.keysyms
        .get(idx)
        .and_then(|v| v.get(level).or_else(|| v.first()))
        .copied()
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Copy,
    Paste,
}

pub fn shortcut(keysym: u32, state: u16) -> Option<Shortcut> {
    let ctrl = state & CONTROL != 0;
    let shift = state & SHIFT != 0;
    if ctrl && shift && keysym < 128 {
        match (keysym as u8).to_ascii_lowercase() {
            b'c' => return Some(Shortcut::Copy),
            b'v' => return Some(Shortcut::Paste),
            _ => {}
        }
    }
    if !ctrl && shift && keysym == 0xff63 {
        return Some(Shortcut::Paste);
    }
    None
}

pub fn key_sequence(x: &X11, detail: u8, state: u16, term: &Terminal) -> Vec<u8> {
    let keysym = keysym_for(x, detail, state);

    if keysym == 0 {
        return Vec::new();
    }

    let mods = 1 + if state & SHIFT != 0 { 1 } else { 0 }
        + if state & MOD1 != 0 { 2 } else { 0 }
        + if state & CONTROL != 0 { 4 } else { 0 };
    let with_mod = |body: &str| -> Vec<u8> {
        if let Some(last) = body.strip_prefix('O') {
            format!("\x1b[1;{}{}", mods, last).into_bytes()
        } else {
            let mut v = vec![0x1b];
            v.extend_from_slice(body.as_bytes());
            v
        }
    };

    if let Some(body) = special_key(keysym) {
        if body.starts_with('[') {
            if mods > 1 {
                return format!("\x1b[1;{}{}", mods, &body[1..]).into_bytes();
            }
            return format!("\x1b{}", body).into_bytes();
        }
        if let Some(last) = body.strip_prefix('O') {
            if mods > 1 {
                return format!("\x1b[1;{}{}", mods, last).into_bytes();
            }
            return format!("\x1bO{}", last).into_bytes();
        }
        let mut out = body.as_bytes().to_vec();
        if state & MOD1 != 0 {
            out.insert(0, 0x1b);
        }
        return out;
    }

    if let Some(body) = keypad(keysym, term.application_keypad) {
        let mut out = if body.starts_with('O') {
            format!("\x1b{}", body).into_bytes()
        } else {
            body.as_bytes().to_vec()
        };
        if state & MOD1 != 0 && body.as_bytes().first().map_or(false, |b| b.is_ascii_graphic()) {
            let mut v = vec![0x1b];
            v.extend_from_slice(&out);
            out = v;
        }
        return out;
    }

    let mut out = Vec::new();
    if state & CONTROL != 0 {
        if let Some(c) = control_char(keysym) {
            if state & MOD1 != 0 {
                out.push(0x1b);
            }
            out.push(c);
            return out;
        }
    }
    if state & MOD1 != 0 {
        out.push(0x1b);
    }
    let s = xkbcommon::xkb::keysym_to_utf8(keysym);
    let s = s.trim_end_matches('\0');
    if !s.is_empty() {
        out.extend_from_slice(s.as_bytes());
    }
    out
}

fn control_char(keysym: u32) -> Option<u8> {
    let c = match keysym {
        0x61..=0x7a => (keysym - 0x60) as u8,
        0x41..=0x5a => (keysym - 0x40) as u8,
        0x5b => 0x1b,
        0x5c => 0x1c,
        0x5d => 0x1d,
        0x40 => 0x00,
        0x20 => 0x00,
        _ => return None,
    };
    Some(c)
}

#[derive(Clone, Copy, Debug)]
pub enum MouseKind {
    Press,
    Release,
    Motion,
    ScrollUp,
    ScrollDown,
}

pub fn mouse_sequence(
    kind: MouseKind,
    button: u8,
    col: u16,
    row: u16,
    state: u16,
    sgr: bool,
) -> Vec<u8> {
    let cb = match kind {
        MouseKind::Press => button.saturating_sub(1),
        MouseKind::Release => 3,
        MouseKind::Motion => if button == 0 { 35 } else { 32 + button.saturating_sub(1) },
        MouseKind::ScrollUp => 64,
        MouseKind::ScrollDown => 65,
    };
    let mods = 1 + if state & SHIFT != 0 { 1 } else { 0 }
        + if state & MOD1 != 0 { 2 } else { 0 }
        + if state & CONTROL != 0 { 4 } else { 0 };
    let cb = cb + (mods - 1);

    if sgr {
        let ending = if matches!(kind, MouseKind::Release) { b'm' } else { b'M' };
        format!("\x1b[<{};{};{}{}", cb, col + 1, row + 1, ending as char).into_bytes()
    } else {
        vec![
            0x1b, b'M',
            (32 + cb).max(32).min(255),
            (32 + col.saturating_add(1)).min(255) as u8,
            (32 + row.saturating_add(1)).min(255) as u8,
        ]
    }
}
