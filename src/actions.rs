//! Non-sound pads: open things, send keys, media keys, type text. Win32 SendInput, no extra crates.

use crate::config::MediaKey;
use std::os::windows::process::CommandExt;

#[repr(C)]
#[derive(Clone, Copy)]
struct KeybdInput {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}

/// INPUT with the keyboard member; the union is padded to the size of MOUSEINPUT.
#[repr(C)]
#[derive(Clone, Copy)]
struct Input {
    kind: u32,
    ki: KeybdInput,
    _pad: [u8; 8],
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SendInput(n: u32, inputs: *const Input, size: i32) -> u32;
    fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
}

const KEYUP: u32 = 0x2;
const UNICODE: u32 = 0x4;
const EXTENDED: u32 = 0x1;

fn key(vk: u16, scan: u16, flags: u32) -> Input {
    Input { kind: 1, ki: KeybdInput { vk, scan, flags, time: 0, extra: 0 }, _pad: [0; 8] }
}

fn send(inputs: &[Input]) {
    // SAFETY: a slice of correctly laid out INPUT structs and their size.
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<Input>() as i32);
    }
}

/// Virtual-key code for one token of our hotkey strings ("A", "5", "F13", "Up", "Space", ...).
fn vk_for(token: &str) -> Option<u16> {
    let b = token.as_bytes();
    Some(match token {
        _ if b.len() == 1 && (b[0].is_ascii_uppercase() || b[0].is_ascii_digit()) => b[0] as u16,
        _ if token.starts_with('F') && token[1..].parse::<u16>().is_ok_and(|n| (1..=24).contains(&n)) => 0x6F + token[1..].parse::<u16>().ok()?,
        "Ctrl" => 0x11,
        "Shift" => 0x10,
        "Alt" => 0x12,
        "Space" => 0x20,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "End" => 0x23,
        "Home" => 0x24,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Insert" => 0x2D,
        "Delete" => 0x2E,
        "Pause" => 0x13,
        _ => return None,
    })
}

/// A key event that looks like a real keyboard: virtual key plus its hardware scan code.
fn physical(vk: u16, up: bool) -> Input {
    // SAFETY: pure lookup, MAPVK_VK_TO_VSC.
    let scan = unsafe { MapVirtualKeyW(vk as u32, 0) } as u16;
    // Navigation keys live on the extended part of the keyboard.
    let ext = if matches!(vk, 0x21..=0x28 | 0x2D | 0x2E) { EXTENDED } else { 0 };
    key(vk, scan, ext | if up { KEYUP } else { 0 })
}

/// Press "Ctrl+Shift+M": modifiers down in order, hold, then release in reverse.
/// The hold matters: OBS polls key state every few ms and misses a press released in the same instant.
pub fn send_combo(combo: &str) -> bool {
    let Some(vks) = combo.split('+').map(vk_for).collect::<Option<Vec<u16>>>() else { return false };
    if vks.is_empty() {
        return false;
    }
    std::thread::spawn(move || {
        send(&vks.iter().map(|&v| physical(v, false)).collect::<Vec<_>>());
        std::thread::sleep(std::time::Duration::from_millis(60));
        send(&vks.iter().rev().map(|&v| physical(v, true)).collect::<Vec<_>>());
    });
    true
}

pub fn media(k: MediaKey) {
    let vk = match k {
        MediaKey::PlayPause => 0xB3,
        MediaKey::Next => 0xB0,
        MediaKey::Previous => 0xB1,
        MediaKey::VolumeUp => 0xAF,
        MediaKey::VolumeDown => 0xAE,
        MediaKey::Mute => 0xAD,
    };
    send(&[key(vk, 0, 0), key(vk, 0, KEYUP)]);
}

/// Types any text (any language, emoji) as Unicode key events.
pub fn type_text(text: &str) {
    let inputs: Vec<Input> = text.encode_utf16().flat_map(|u| [key(0, u, UNICODE), key(0, u, UNICODE | KEYUP)]).collect();
    send(&inputs);
}

/// Apps, files, folders and URLs through the shell's own handler; no cmd.exe, so `&` in URLs is safe.
pub fn open(target: &str) {
    let target = target.trim();
    if target.is_empty() {
        return;
    }
    let _ = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", target])
        .creation_flags(0x0800_0000)
        .spawn();
}

/// Ready-made Keys pads: (app, English label, Czech label, where to bind it in English, in Czech, combo we send).
/// Ctrl+Alt+Shift+F13..F20 collide with nothing a person types; the app records them once.
pub const PRESETS: &[(&str, &str, &str, &str, &str, &str)] = &[
    ("Discord", "Mute mic", "Ztlumit mikrofon", "User Settings > Keybinds > Add a Keybind > Toggle Mute", "Uživatelská nastavení > Klávesové zkratky > Přidat klávesovou zkratku > Ztlumit / Zrušit ztlumení", "Ctrl+Alt+Shift+F13"),
    ("Discord", "Deafen (mute all)", "Úplně ztlumit (deafen)", "User Settings > Keybinds > Add a Keybind > Toggle Deafen", "Uživatelská nastavení > Klávesové zkratky > Přidat klávesovou zkratku > Ohlušit / Zrušit ohlušení", "Ctrl+Alt+Shift+F14"),
    ("OBS", "Start stream", "Spustit stream", "Settings > Hotkeys > Start Streaming", "Nastavení > Klávesové zkratky > Start Streaming (česky Spustit vysílání)", "Ctrl+Alt+Shift+F15"),
    ("OBS", "Stop stream", "Zastavit stream", "Settings > Hotkeys > Stop Streaming", "Nastavení > Klávesové zkratky > Stop Streaming (česky Zastavit vysílání)", "Ctrl+Alt+Shift+F16"),
    ("OBS", "Start recording", "Spustit nahrávání", "Settings > Hotkeys > Start Recording", "Nastavení > Klávesové zkratky > Start Recording (česky Spustit nahrávání)", "Ctrl+Alt+Shift+F17"),
    ("OBS", "Stop recording", "Zastavit nahrávání", "Settings > Hotkeys > Stop Recording", "Nastavení > Klávesové zkratky > Stop Recording (česky Zastavit nahrávání)", "Ctrl+Alt+Shift+F18"),
    ("OBS", "Pause recording", "Pauza nahrávání", "Settings > Hotkeys > Pause Recording", "Nastavení > Klávesové zkratky > Pause Recording (česky Pozastavit nahrávání)", "Ctrl+Alt+Shift+F19"),
    ("OBS", "Save replay", "Uložit replay", "Settings > Hotkeys > Save Replay", "Nastavení > Klávesové zkratky > Save Replay (česky Uložit záznam)", "Ctrl+Alt+Shift+F20"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn input_matches_win32_size_and_combos_parse() {
        assert_eq!(size_of::<super::Input>(), if cfg!(target_pointer_width = "64") { 40 } else { 28 });
        assert_eq!(super::vk_for("F13"), Some(0x7C));
        assert_eq!(super::vk_for("M"), Some(b'M' as u16));
        assert!(super::vk_for("Nope").is_none());
        assert!(super::PRESETS.iter().all(|p| p.5.split('+').all(|k| super::vk_for(k).is_some())));
    }
}
