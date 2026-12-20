use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
pub struct Sound {
    pub id: String,
    pub name: String,
    pub file: String,
    #[serde(default)]
    pub image: Option<String>,
    pub volume: f32,
    #[serde(default)]
    pub hotkey: String,
    /// What the pad does. Older configs have no field: they are all sound pads.
    #[serde(default)]
    pub action: Action,
}

/// Pad types, like Stream Deck actions. Everything except `Sound` has an empty `file`.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    #[default]
    Sound,
    /// App, file, folder or web address.
    Open { target: String },
    /// Key combo sent to the focused app, e.g. "Ctrl+Shift+M".
    Keys { combo: String },
    Media { key: MediaKey },
    /// Typed into the focused app.
    Text { text: String },
    /// Jump to another board, like a Stream Deck folder.
    Board { board: String },
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaKey {
    #[default]
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Board {
    pub id: String,
    pub name: String,
    pub sounds: Vec<Sound>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    /// Device name of the virtual cable. None = never chosen, auto-pick "CABLE Input".
    pub output: Option<String>,
    pub mic: String,
    pub mic_on: bool,
    pub mic_vol: f32,
    pub monitor_on: bool,
    pub monitor_out: String,
    pub monitor_vol: f32,
    pub master: f32,
    pub stop_key: String,
    /// "en" (default) or "cs".
    pub lang: String,
    /// Accent colour as #RRGGBB.
    pub accent: String,
    pub tutorial_done: bool,
    /// Closing the window keeps the app running in the tray.
    pub background: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            output: None,
            mic: String::new(),
            mic_on: true,
            mic_vol: 1.0,
            monitor_on: true,
            monitor_out: String::new(),
            monitor_vol: 0.8,
            master: 0.9,
            stop_key: String::new(),
            lang: "en".into(),
            accent: crate::widgets::DEFAULT_ACCENT.into(),
            tutorial_done: false,
            background: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Config {
    pub token: String,
    pub boards: Vec<Board>,
    #[serde(default)]
    pub settings: Settings,
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("VirtualStreamDeck")
}

pub fn sounds_dir() -> PathBuf {
    data_dir().join("sounds")
}

pub fn uid(len: usize) -> String {
    let mut b = vec![0u8; len];
    getrandom::fill(&mut b).expect("OS random");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Config {
    pub fn load() -> Self {
        std::fs::create_dir_all(sounds_dir()).ok();
        let path = data_dir().join("config.json");
        let saved: Option<Config> = std::fs::read(&path).ok().and_then(|b| {
            // Notepad and PowerShell add a UTF-8 BOM; serde rejects it.
            let body = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b);
            let parsed = serde_json::from_slice(body).ok();
            if parsed.is_none() {
                // Never overwrite boards we could not read: keep the broken file next to the new one.
                std::fs::copy(&path, path.with_extension("json.bad")).ok();
            }
            parsed
        });
        let mut cfg = saved.unwrap_or_else(|| Config { token: String::new(), boards: vec![], settings: Settings::default() });
        if cfg.token.is_empty() {
            cfg.token = uid(9);
        }
        // Older builds wrote "Hlavní" mis-encoded as "HlavnĂ" + soft hyphen; repair it.
        for b in &mut cfg.boards {
            if b.name == "Hlavn\u{102}\u{AD}" {
                b.name = crate::i18n::tr(&cfg.settings.lang).main_board.into();
            }
        }
        if cfg.boards.is_empty() {
            let name = crate::i18n::tr(&cfg.settings.lang).main_board.into();
            cfg.boards.push(Board { id: uid(5), name, sounds: vec![] });
        }
        cfg.save(); // first run: persist the token so the phone link survives restarts
        cfg
    }

    /// Temp file + rename so a crash mid-write never wipes the boards.
    pub fn save(&self) {
        let path = data_dir().join("config.json");
        let tmp = path.with_extension("json.tmp");
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            if std::fs::write(&tmp, json).is_ok() {
                std::fs::rename(&tmp, &path).ok();
            }
        }
    }

    pub fn find(&self, id: &str) -> Option<&Sound> {
        self.boards.iter().flat_map(|b| &b.sounds).find(|s| s.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Sound> {
        self.boards.iter_mut().flat_map(|b| &mut b.sounds).find(|s| s.id == id)
    }
}

pub const AUDIO_EXT: &[&str] = &["mp3", "wav", "ogg", "oga", "m4a", "aac", "flac", "mp4", "m4v", "mov"];

/// Copies an audio file into the library and appends it to a board. Returns the new sound id.
pub fn add_sound(cfg: &mut Config, board_id: &str, name: &str, data: &[u8]) -> Result<String, String> {
    let path = std::path::Path::new(name);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !AUDIO_EXT.contains(&ext.as_str()) {
        return Err(crate::i18n::fill(crate::i18n::tr(&cfg.settings.lang).err_ext, &[("ext", &ext)]));
    }
    let id = uid(5);
    let file = format!("{id}.{ext}");
    std::fs::write(sounds_dir().join(&file), data).map_err(|e| e.to_string())?;
    let stem: String = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Zvuk").chars().take(40).collect();
    let idx = cfg.boards.iter().position(|b| b.id == board_id).unwrap_or(0);
    cfg.boards[idx].sounds.push(Sound { id: id.clone(), name: stem, file, image: None, volume: 1.0, hotkey: String::new(), action: Action::Sound });
    cfg.save();
    Ok(id)
}
