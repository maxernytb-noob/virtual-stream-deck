//! Hotkey strings like "Ctrl+Shift+F13": built from egui key presses, parsed into global hotkeys.

use eframe::egui;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use std::str::FromStr;

/// "Ctrl+Alt+A" from a key press, or None for keys we cannot register globally.
pub fn from_press(key: egui::Key, m: egui::Modifiers) -> Option<String> {
    let name = key.name();
    code_for(name)?;
    let mut parts = Vec::new();
    if m.ctrl {
        parts.push("Ctrl");
    }
    if m.alt {
        parts.push("Alt");
    }
    if m.shift {
        parts.push("Shift");
    }
    parts.push(name);
    Some(parts.join("+"))
}

fn code_for(token: &str) -> Option<Code> {
    let w3c = match token {
        t if t.len() == 1 && t.as_bytes()[0].is_ascii_uppercase() => format!("Key{t}"),
        t if t.len() == 1 && t.as_bytes()[0].is_ascii_digit() => format!("Digit{t}"),
        "Up" | "Down" | "Left" | "Right" => format!("Arrow{token}"),
        t if t.starts_with('F') && t[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => t.to_string(),
        "Space" | "Insert" | "Delete" | "Home" | "End" | "PageUp" | "PageDown" | "Pause" => token.to_string(),
        _ => return None,
    };
    Code::from_str(&w3c).ok()
}

pub fn parse(s: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut code = None;
    for part in s.split('+') {
        match part {
            "Ctrl" => mods |= Modifiers::CONTROL,
            "Alt" => mods |= Modifiers::ALT,
            "Shift" => mods |= Modifiers::SHIFT,
            k => code = Some(code_for(k)?),
        }
    }
    Some(HotKey::new((!mods.is_empty()).then_some(mods), code?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hotkeys_round_trip() {
        let m = egui::Modifiers { ctrl: true, shift: true, ..Default::default() };
        assert_eq!(from_press(egui::Key::Num1, m).as_deref(), Some("Ctrl+Shift+1"));
        assert_eq!(from_press(egui::Key::F13, egui::Modifiers::NONE).as_deref(), Some("F13"));
        assert_eq!(from_press(egui::Key::Escape, egui::Modifiers::NONE), None);
        assert!(parse("Ctrl+Shift+1").is_some());
        assert!(parse("Alt+Q").is_some());
        assert!(parse("F25").is_none());
        assert!(parse("Ctrl+").is_none());
        assert_eq!(parse("Ctrl+A").unwrap().id(), HotKey::new(Some(Modifiers::CONTROL), Code::KeyA).id());
    }
}
