#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Virtual Stream Deck. Made by Maxern in association with Bythorn.

mod actions;
mod cable;
mod config;
mod decode;
mod engine;
mod i18n;
mod keys;
mod server;
mod tray;
mod widgets;

use config::{sounds_dir, uid, Action, Board, Config, MediaKey, Sound, AUDIO_EXT};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind};
use engine::{notify, toast, Cmd, Shared, SharedRef};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use i18n::{fill, tr, Tr};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use widgets::*;

const CREDIT: &str = "Made by Maxern in association with Bythorn";
/// Which UI part each tour step points at (None = centred welcome card).
const TOUR_TARGETS: [Option<&str>; 8] = [None, Some("add"), Some("pads"), Some("edit"), Some("mix"), Some("route"), Some("connect"), Some("settings")];

#[derive(Clone, PartialEq)]
enum Capture {
    Sound(String),
    /// Recording the combo a Keys pad sends (not a global hotkey).
    Keys(String),
    Stop,
}

enum HkAction {
    Play(String),
    Stop,
}

enum Act {
    PickSounds,
    AddFiles(Vec<PathBuf>),
    PickImage(String),
    RemoveImage(String),
    DeleteSound(String),
    DeleteBoard(String),
    Connect,
}

struct Toast {
    text: String,
    error: bool,
    until: Instant,
}

struct Qr {
    url: String,
    width: usize,
    dark: Vec<bool>,
}

struct App {
    shared: SharedRef,
    tx: Sender<Cmd>,
    board: usize,
    edit: bool,
    selected: Option<String>,
    capture: Option<Capture>,
    hk: Option<GlobalHotKeyManager>,
    hk_registered: Vec<HotKey>,
    hk_map: Arc<Mutex<HashMap<u32, HkAction>>>,
    hk_sig: String,
    hk_failed: HashSet<String>,
    textures: HashMap<String, Option<egui::TextureHandle>>,
    toasts: Vec<Toast>,
    qr: Option<Qr>,
    /// Download link for the Android app; fixed, so built once.
    qr_app: Qr,
    connect_tab: usize,
    dirty: bool,
    lang: String,
    settings_open: bool,
    /// Index into actions::PRESETS whose setup guide is open.
    help: Option<usize>,
    hex_edit: String,
    tour: Option<usize>,
    anchors: HashMap<&'static str, Rect>,
    installing: Arc<std::sync::atomic::AtomicBool>,
    tray: Option<tray_icon::TrayIcon>,
}

impl App {
    fn new(shared: SharedRef, tx: Sender<Cmd>) -> Self {
        let hk_map: Arc<Mutex<HashMap<u32, HkAction>>> = Arc::default();
        let (map, htx) = (hk_map.clone(), tx.clone());
        // Runs on the hotkey message thread, so keys work while the window is minimised or a game has focus.
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                if let Some(a) = map.lock().unwrap().get(&e.id) {
                    let _ = htx.send(match a {
                        HkAction::Play(id) => Cmd::Play(id.clone()),
                        HkAction::Stop => Cmd::StopAll,
                    });
                }
            }
        }));
        let (lang, accent_hex, tour) = {
            let sh = shared.lock().unwrap();
            let s = &sh.cfg.settings;
            (s.lang.clone(), s.accent.clone(), (!s.tutorial_done).then_some(0))
        };
        // Debug builds only: VSD_SHOW=settings or VSD_SHOW=<tour step> opens that view for screenshots.
        #[cfg(debug_assertions)]
        let (settings_open, tour) = match std::env::var("VSD_SHOW").as_deref() {
            Ok("settings") => (true, None),
            Ok(n) if !n.starts_with("edit:") && n != "connect" => (false, n.parse().ok().or(tour)),
            Ok(_) => (false, tour),
            Err(_) => (false, tour),
        };
        #[cfg(not(debug_assertions))]
        let settings_open = false;
        #[cfg(debug_assertions)]
        let selected = std::env::var("VSD_SHOW").ok().and_then(|v| v.strip_prefix("edit:").map(String::from));
        #[cfg(not(debug_assertions))]
        let selected = None;
        Self {
            shared,
            tx,
            board: 0,
            edit: selected.is_some(),
            selected,
            capture: None,
            hk: GlobalHotKeyManager::new().ok(),
            hk_registered: vec![],
            hk_map,
            hk_sig: String::from("\0"),
            hk_failed: HashSet::new(),
            textures: HashMap::new(),
            toasts: vec![],
            qr: None,
            qr_app: make_qr(server::APP_DOWNLOAD.to_string()).expect("short url fits a QR code"),
            connect_tab: 0,
            dirty: false,
            lang,
            settings_open,
            help: (cfg!(debug_assertions) && std::env::var("VSD_SHOW").as_deref() == Ok("help")).then_some(0),
            hex_edit: accent_hex,
            tour,
            anchors: HashMap::new(),
            installing: Arc::default(),
            tray: None,
        }
    }

    fn t(&self) -> &'static Tr {
        tr(&self.lang)
    }

    fn sync_hotkeys(&mut self, cfg: &Config) {
        let mut sig = cfg.settings.stop_key.clone();
        for s in cfg.boards.iter().flat_map(|b| &b.sounds) {
            sig.push_str(&format!("|{}={}", s.id, s.hotkey));
        }
        if sig == self.hk_sig {
            return;
        }
        self.hk_sig = sig;
        let Some(hk) = &self.hk else { return };
        let _ = hk.unregister_all(&self.hk_registered);
        self.hk_registered.clear();
        self.hk_failed.clear();
        let mut map = self.hk_map.lock().unwrap();
        map.clear();
        let mut wanted: Vec<(String, String, HkAction)> = cfg
            .boards
            .iter()
            .flat_map(|b| &b.sounds)
            .filter(|s| !s.hotkey.is_empty())
            .map(|s| (s.hotkey.clone(), s.id.clone(), HkAction::Play(s.id.clone())))
            .collect();
        if !cfg.settings.stop_key.is_empty() {
            wanted.push((cfg.settings.stop_key.clone(), "stop".into(), HkAction::Stop));
        }
        for (key, owner, action) in wanted {
            match keys::parse(&key) {
                Some(h) if hk.register(h).is_ok() => {
                    map.insert(h.id(), action);
                    self.hk_registered.push(h);
                }
                _ => {
                    self.hk_failed.insert(owner);
                }
            }
        }
    }

    fn handle_capture(&mut self, ctx: &egui::Context, cfg: &mut Config) {
        let Some(target) = self.capture.clone() else { return };
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = ev else { continue };
            let acc = match key {
                egui::Key::Escape => {
                    self.capture = None;
                    return;
                }
                egui::Key::Backspace => String::new(),
                k => match keys::from_press(k, modifiers) {
                    Some(a) => a,
                    None => continue,
                },
            };
            let owner = if matches!(target, Capture::Keys(_)) { None } else { taken(cfg, &acc, &target, self.t()) };
            if let Some(owner) = owner {
                self.toast(fill(self.t().key_taken, &[("key", &acc), ("owner", &owner)]), true);
            } else {
                match &target {
                    Capture::Stop => cfg.settings.stop_key = acc,
                    Capture::Sound(id) => {
                        if let Some(s) = cfg.find_mut(id) {
                            s.hotkey = acc;
                        }
                    }
                    Capture::Keys(id) => {
                        if let Some(config::Action::Keys { combo }) = cfg.find_mut(id).map(|s| &mut s.action) {
                            *combo = acc;
                        }
                    }
                }
                self.dirty = true;
            }
            self.capture = None;
            return;
        }
    }

    fn toast(&mut self, text: String, error: bool) {
        let secs = if error { 6 } else { 3 };
        self.toasts.push(Toast { text, error, until: Instant::now() + Duration::from_secs(secs) });
    }

    fn texture(&mut self, ctx: &egui::Context, file: &str) -> Option<egui::TextureHandle> {
        self.textures
            .entry(file.to_string())
            .or_insert_with(|| {
                let img = image::open(sounds_dir().join(file)).ok()?.thumbnail(320, 320).to_rgba8();
                let size = [img.width() as usize, img.height() as usize];
                let color = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                Some(ctx.load_texture(file, color, egui::TextureOptions::LINEAR))
            })
            .clone()
    }

    fn run(&mut self, acts: Vec<Act>) {
        let t = self.t();
        for act in acts {
            match act {
                Act::PickSounds => {
                    if let Some(files) = rfd::FileDialog::new().add_filter(t.filter_sounds, AUDIO_EXT).pick_files() {
                        self.add_files(files);
                    }
                }
                Act::AddFiles(files) => self.add_files(files),
                Act::PickImage(id) => {
                    let Some(path) = rfd::FileDialog::new().add_filter(t.filter_images, &["png", "jpg", "jpeg", "webp", "gif"]).pick_file() else { continue };
                    let img = match image::open(&path) {
                        Ok(i) => i.thumbnail(384, 384).to_rgb8(),
                        Err(_) => {
                            self.toast(t.img_open_fail.into(), true);
                            continue;
                        }
                    };
                    let name = format!("{id}-{}.jpg", uid(3));
                    if image::DynamicImage::ImageRgb8(img).save_with_format(sounds_dir().join(&name), image::ImageFormat::Jpeg).is_err() {
                        self.toast(t.img_save_fail.into(), true);
                        continue;
                    }
                    self.set_image(&id, Some(name));
                }
                Act::RemoveImage(id) => self.set_image(&id, None),
                Act::DeleteSound(id) => {
                    let name = self.shared.lock().unwrap().cfg.find(&id).map(|s| s.name.clone()).unwrap_or_default();
                    if !confirm(&fill(t.confirm_delete_sound, &[("name", &name)])) {
                        continue;
                    }
                    let _ = self.tx.send(Cmd::StopAll);
                    let mut sh = self.shared.lock().unwrap();
                    for b in &mut sh.cfg.boards {
                        if let Some(pos) = b.sounds.iter().position(|s| s.id == id) {
                            let s = b.sounds.remove(pos);
                            std::fs::remove_file(sounds_dir().join(&s.file)).ok();
                            if let Some(img) = s.image {
                                std::fs::remove_file(sounds_dir().join(img)).ok();
                            }
                            let _ = self.tx.send(Cmd::Unload(s.file));
                        }
                    }
                    sh.cfg.save();
                    notify(&mut sh);
                    self.selected = None;
                }
                Act::DeleteBoard(id) => {
                    let (name, n) = {
                        let sh = self.shared.lock().unwrap();
                        sh.cfg.boards.iter().find(|b| b.id == id).map(|b| (b.name.clone(), b.sounds.len())).unwrap_or_default()
                    };
                    if !confirm(&fill(t.confirm_delete_board, &[("name", &name), ("n", &n.to_string())])) {
                        continue;
                    }
                    let _ = self.tx.send(Cmd::StopAll);
                    let mut sh = self.shared.lock().unwrap();
                    if sh.cfg.boards.len() < 2 {
                        continue;
                    }
                    if let Some(pos) = sh.cfg.boards.iter().position(|b| b.id == id) {
                        let b = sh.cfg.boards.remove(pos);
                        for s in b.sounds {
                            std::fs::remove_file(sounds_dir().join(&s.file)).ok();
                            if let Some(img) = s.image {
                                std::fs::remove_file(sounds_dir().join(img)).ok();
                            }
                            let _ = self.tx.send(Cmd::Unload(s.file));
                        }
                    }
                    sh.cfg.save();
                    notify(&mut sh);
                    self.board = 0;
                }
                Act::Connect => {
                    let token = self.shared.lock().unwrap().cfg.token.clone();
                    let ip = server::lan_ip().unwrap_or_else(|| "127.0.0.1".into());
                    let url = format!("http://{ip}:{}/?t={token}", server::port());
                    self.qr = make_qr(url);
                }
            }
        }
    }

    fn set_image(&mut self, id: &str, image: Option<String>) {
        let mut sh = self.shared.lock().unwrap();
        if let Some(s) = sh.cfg.find_mut(id) {
            if let Some(old) = std::mem::replace(&mut s.image, image) {
                std::fs::remove_file(sounds_dir().join(&old)).ok();
                self.textures.remove(&old);
            }
        }
        sh.cfg.save();
        notify(&mut sh);
    }

    fn add_files(&mut self, files: Vec<PathBuf>) {
        for path in files {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("sound").to_string();
            let res = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|data| {
                let mut sh = self.shared.lock().unwrap();
                let board_id = sh.cfg.boards.get(self.board).map(|b| b.id.clone()).unwrap_or_default();
                let id = config::add_sound(&mut sh.cfg, &board_id, &name, &data)?;
                notify(&mut sh);
                Ok(sh.cfg.find(&id).map(|s| s.file.clone()).unwrap_or_default())
            });
            match res {
                Ok(file) => {
                    let _ = self.tx.send(Cmd::Load(file));
                }
                Err(e) => self.toast(format!("{name}: {e}"), true),
            }
        }
    }
}

fn confirm(text: &str) -> bool {
    rfd::MessageDialog::new()
        .set_title("Virtual Stream Deck")
        .set_description(text)
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

fn taken(cfg: &Config, acc: &str, owner: &Capture, t: &Tr) -> Option<String> {
    if acc.is_empty() {
        return None;
    }
    if cfg.settings.stop_key == acc && *owner != Capture::Stop {
        return Some(t.stop_all.into());
    }
    cfg.boards
        .iter()
        .flat_map(|b| &b.sounds)
        .find(|s| s.hotkey == acc && *owner != Capture::Sound(s.id.clone()))
        .map(|s| s.name.clone())
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        tray::remember(frame);
        // X button, Alt+F4 and taskbar close: hide to the tray instead, if the user wants that and the tray exists.
        if ctx.input(|i| i.viewport().close_requested()) && self.tray.is_some() && self.shared.lock().unwrap().cfg.settings.background {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            tray::hide();
        }
        let shared = self.shared.clone();
        let mut sh = shared.lock().unwrap();
        self.lang = sh.cfg.settings.lang.clone();
        for (text, error) in std::mem::take(&mut sh.toasts) {
            self.toast(text, error);
        }
        self.sync_hotkeys(&sh.cfg);
        if self.tour.is_none() && !self.settings_open {
            self.handle_capture(&ctx, &mut sh.cfg);
        }
        if let Some(goto) = sh.goto_board.take() {
            if let Some(i) = sh.cfg.boards.iter().position(|b| b.id == goto) {
                self.board = i;
                self.selected = None;
            }
        }
        self.board = self.board.min(sh.cfg.boards.len() - 1);
        self.anchors.clear();
        #[cfg(debug_assertions)]
        if self.qr.is_none() && self.connect_tab == 0 && std::env::var("VSD_SHOW").as_deref() == Ok("connect") {
            self.connect_tab = 1;
            self.qr = make_qr("http://192.168.1.20:4848/?t=example".into());
        }
        let mut acts = Vec::new();

        self.top_bar(ui, &mut sh, &mut acts);
        self.mixer(ui, &mut sh, &mut acts);
        if self.edit {
            self.editor(ui, &mut sh, &mut acts);
        }
        self.deck(ui, &mut sh, &mut acts);
        self.settings_modal(&ctx, &mut sh);
        self.help_modal(&ctx);
        self.tour_overlay(&ctx, &mut sh);
        if self.dirty && !ctx.input(|i| i.pointer.any_down()) {
            sh.cfg.save();
            notify(&mut sh);
            self.dirty = false;
        }
        drop(sh);

        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if !dropped.is_empty() {
            acts.push(Act::AddFiles(dropped));
        }
        self.run(acts);
        self.connect_modal(&ctx);
        self.paint_toasts(&ctx);
        window_border(&ctx);
        resize_edges(&ctx);
    }
}

impl App {
    fn top_bar(&mut self, ui: &mut egui::Ui, sh: &mut Shared, acts: &mut Vec<Act>) {
        let t = self.t();
        // Our own title bar: the window is frameless, so this strip moves, maximises and closes it.
        let ctx = ui.ctx().clone();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        egui::Panel::top("bar")
            .exact_size(60.0)
            .frame(egui::Frame::new().fill(BAND).inner_margin(Margin { left: 20, right: 0, top: 0, bottom: 0 }))
            .show(ui, |ui| {
                let drag = ui.interact(ui.max_rect(), Id::unique("titlebar"), Sense::click_and_drag());
                if drag.double_clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                } else if drag.drag_started_by(egui::PointerButton::Primary) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                ui.horizontal_centered(|ui| {
                    app_mark(ui);
                    ui.label(RichText::new("Virtual Stream Deck").font(FontId::new(18.0, display())).color(INK));
                    ui.add_space(20.0);
                    for (i, b) in sh.cfg.boards.iter().enumerate() {
                        if tab(ui, &b.name, i == self.board).clicked() {
                            self.board = i;
                            self.selected = None;
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if window_button(ui, WinButton::Close).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        let max_kind = if maximized { WinButton::Restore } else { WinButton::Maximize };
                        if window_button(ui, max_kind).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                        }
                        if window_button(ui, WinButton::Minimize).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                        let gear = window_button(ui, WinButton::Settings).on_hover_text(t.settings);
                        self.anchors.insert("settings", gear.rect);
                        if gear.clicked() {
                            self.settings_open = true;
                            self.hex_edit = sh.cfg.settings.accent.clone();
                        }
                        ui.add_space(12.0);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let connect = pill(ui, t.connect_phone, Look::Primary, false, true);
                        self.anchors.insert("connect", connect.rect);
                        if connect.clicked() {
                            acts.push(Act::Connect);
                        }
                        let edit = pill(ui, if self.edit { t.done } else { t.edit }, if self.edit { Look::On } else { Look::Normal }, false, true);
                        self.anchors.insert("edit", edit.rect);
                        if edit.clicked() {
                            self.edit = !self.edit;
                            self.selected = None;
                        }
                        if pill(ui, t.new_board, Look::Quiet, false, true).clicked() {
                            let n = (sh.cfg.boards.len() + 1).to_string();
                            sh.cfg.boards.push(Board { id: uid(5), name: fill(t.board_n, &[("n", &n)]), sounds: vec![] });
                            self.board = sh.cfg.boards.len() - 1;
                            self.edit = true;
                            self.selected = None;
                            self.dirty = true;
                        }
                    });
                });
            });
    }

    fn mixer(&mut self, ui: &mut egui::Ui, sh: &mut Shared, acts: &mut Vec<Act>) {
        let _ = acts;
        let t = self.t();
        egui::Panel::right("mix")
            .exact_size(330.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(PAPER2).inner_margin(Margin::same(20)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.label(RichText::new(t.mix).font(FontId::new(17.0, semibold())).color(INK));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if pill(ui, t.stop_all, Look::Primary, true, true).clicked() {
                            let _ = self.tx.send(Cmd::StopAll);
                        }
                        let key_text = if self.capture == Some(Capture::Stop) {
                            t.press_key.to_string()
                        } else if sh.cfg.settings.stop_key.is_empty() {
                            t.key.to_string()
                        } else if self.hk_failed.contains("stop") {
                            format!("{} {}", sh.cfg.settings.stop_key, t.taken_suffix)
                        } else {
                            sh.cfg.settings.stop_key.clone()
                        };
                        if pill(ui, &key_text, Look::Normal, true, true).clicked() {
                            self.capture = Some(Capture::Stop);
                        }
                    });
                    ui.add_space(14.0);

                    let routed = sh.routed;
                    let s = &mut sh.cfg.settings;
                    let mut changed_gain = false;
                    let mut toggled_mic = false;
                    let mut toggled_mon = false;
                    let bed = egui::Frame::new().fill(WELL).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(4, 14)).show(ui, |ui| {
                        ui.columns(3, |cols| {
                            changed_gain |= strip(&mut cols[0], t.ch_sounds, &mut s.master, 1.0, true, None);
                            changed_gain |= strip(&mut cols[1], t.ch_voice, &mut s.mic_vol, 1.5, routed, Some((&mut s.mic_on, &mut toggled_mic)));
                            changed_gain |= strip(&mut cols[2], t.ch_monitor, &mut s.monitor_vol, 1.0, routed, Some((&mut s.monitor_on, &mut toggled_mon)));
                        });
                    });
                    self.anchors.insert("mix", bed.response.rect);
                    if changed_gain {
                        let _ = self.tx.send(Cmd::Gains);
                        self.dirty = true;
                    }
                    // The engine flips the setting itself (same path as the phone), so undo the local flip first.
                    if toggled_mic {
                        s.mic_on = !s.mic_on;
                        let _ = self.tx.send(Cmd::ToggleMic);
                    }
                    if toggled_mon {
                        s.monitor_on = !s.monitor_on;
                        let _ = self.tx.send(Cmd::ToggleMonitor);
                    }
                    ui.add_space(14.0);

                    let route_top = ui.cursor().top();
                    egui::Frame::new()
                        .stroke(Stroke::new(1.0, accent_soft()))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if routed {
                                ui.label(RichText::new(t.routed_note).color(INK2));
                            } else {
                                ui.label(RichText::new(t.unrouted_note).color(INK2));
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    use std::sync::atomic::Ordering::Relaxed;
                                    let busy = self.installing.load(Relaxed);
                                    let label = if busy { t.installing } else { t.get_cable };
                                    if pill(ui, label, Look::Primary, false, !busy).clicked() {
                                        self.installing.store(true, Relaxed);
                                        let (flag, shared, tx) = (self.installing.clone(), self.shared.clone(), self.tx.clone());
                                        std::thread::spawn(move || {
                                            let res = cable::install();
                                            if res.is_ok() {
                                                // The new endpoint takes a moment to register with Windows.
                                                std::thread::sleep(Duration::from_secs(2));
                                                let _ = tx.send(Cmd::RefreshDevices);
                                            } else {
                                                cable::open_page();
                                            }
                                            flag.store(false, Relaxed);
                                            let mut sh = shared.lock().unwrap();
                                            let t = tr(&sh.cfg.settings.lang);
                                            match res {
                                                Ok(()) => toast(&mut sh, t.install_ok.to_string(), false),
                                                Err(e) => toast(&mut sh, fill(t.install_fail, &[("err", &e)]), true),
                                            }
                                        });
                                    }
                                    if pill(ui, t.refresh, Look::Quiet, false, true).clicked() {
                                        let _ = self.tx.send(Cmd::RefreshDevices);
                                    }
                                });
                            }
                        });
                    ui.add_space(14.0);

                    let devices = &sh.devices;
                    let s = &mut sh.cfg.settings;
                    let mut out = s.output.clone().unwrap_or_default();
                    let mut routing = false;
                    if device_combo(ui, "out", t.out_label, &mut out, &devices.outputs, t.out_default) {
                        s.output = Some(out);
                        routing = true;
                    }
                    let route = Rect::from_min_max(pos2(ui.min_rect().left(), route_top), pos2(ui.min_rect().right(), ui.cursor().top()));
                    self.anchors.insert("route", route);
                    routing |= device_combo(ui, "mic", t.mic_label, &mut s.mic, &devices.inputs, t.mic_default);
                    routing |= device_combo(ui, "mon", t.mon_label, &mut s.monitor_out, &devices.outputs, t.mon_default);
                    if routing {
                        sh.cfg.save();
                        let _ = self.tx.send(Cmd::Routing);
                    }
                    ui.add_space(20.0);
                    ui.label(RichText::new(CREDIT).size(11.5).color(MUTED));
                });
            });
    }

    fn editor(&mut self, ui: &mut egui::Ui, sh: &mut Shared, acts: &mut Vec<Act>) {
        let t = self.t();
        egui::Panel::bottom("editor")
            .frame(egui::Frame::new().fill(PAPER2).inner_margin(Margin::symmetric(24, 16)))
            .show(ui, |ui| {
                let board_len = sh.cfg.boards.len();
                let selected = self.selected.clone();
                let boards: Vec<(String, String)> = sh.cfg.boards.iter().map(|b| (b.id.clone(), b.name.clone())).collect();
                if let Some(s) = selected.as_deref().and_then(|id| sh.cfg.find_mut(id)) {
                    // Row 1: what the pad does. A pad made from a sound file stays a sound pad.
                    if s.file.is_empty() {
                        ui.horizontal(|ui| {
                            for (i, name) in t.kinds.iter().enumerate().skip(1) {
                                if tab(ui, name, action_index(&s.action) == i).clicked() && action_index(&s.action) != i {
                                    s.action = match i {
                                        1 => Action::Open { target: String::new() },
                                        2 => Action::Keys { combo: String::new() },
                                        3 => Action::Media { key: MediaKey::PlayPause },
                                        4 => Action::Text { text: String::new() },
                                        _ => Action::Board { board: boards.first().map(|b| b.0.clone()).unwrap_or_default() },
                                    };
                                    self.dirty = true;
                                }
                            }
                        });
                        ui.add_space(10.0);
                    }
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(20.0, 12.0);
                        field(ui, t.name, |ui| {
                            if ui.add(egui::TextEdit::singleline(&mut s.name).char_limit(40).desired_width(200.0)).changed() {
                                self.dirty = true;
                            }
                        });
                        let id = s.id.clone();
                        match &mut s.action {
                            Action::Sound => field(ui, t.volume, |ui| {
                                ui.horizontal(|ui| {
                                    if hfader(ui, &mut s.volume, 2.0, 150.0).changed() {
                                        self.dirty = true;
                                    }
                                    ui.label(RichText::new(format!("{:>3}", (s.volume * 100.0).round())).font(FontId::new(16.0, display())).color(INK));
                                });
                            }),
                            Action::Open { target } => field(ui, t.open_label, |ui| {
                                ui.horizontal(|ui| {
                                    if ui.add(egui::TextEdit::singleline(target).hint_text("https://… / C:\\…").desired_width(260.0)).changed() {
                                        self.dirty = true;
                                    }
                                    if pill(ui, t.browse, Look::Normal, false, true).clicked() {
                                        if let Some(p) = rfd::FileDialog::new().pick_file() {
                                            *target = p.display().to_string();
                                            self.dirty = true;
                                        }
                                    }
                                });
                            }),
                            Action::Keys { combo } => {
                                field(ui, t.preset, |ui| {
                                    egui::ComboBox::from_id_salt("preset").selected_text(t.preset_pick).width(200.0).show_ui(ui, |ui| {
                                        for (app, en, cs, _, _, keys) in actions::PRESETS {
                                            let label = format!("{app}: {}", if self.lang == "cs" { cs } else { en });
                                            if ui.selectable_label(combo == keys, &label).clicked() {
                                                *combo = keys.to_string();
                                                s.name = label;
                                                self.dirty = true;
                                            }
                                        }
                                    });
                                });
                                field(ui, t.combo_label, |ui| {
                                    ui.horizontal(|ui| {
                                        let capturing = self.capture == Some(Capture::Keys(id.clone()));
                                        let text = if capturing { t.capture_hint } else if combo.is_empty() { t.record_keys } else { combo.as_str() };
                                        if pill(ui, text, Look::Normal, false, true).clicked() {
                                            self.capture = Some(Capture::Keys(id.clone()));
                                        }
                                        if pill(ui, t.send_test, Look::Quiet, false, !combo.is_empty()).clicked() {
                                            let c = combo.clone();
                                            std::thread::spawn(move || {
                                                std::thread::sleep(Duration::from_secs(3));
                                                actions::send_combo(&c);
                                            });
                                            self.toast(t.sent_soon.into(), false);
                                        }
                                    });
                                });
                                let preset_ix = actions::PRESETS.iter().position(|p| p.5 == combo.as_str());
                                let preset = preset_ix.map(|i| &actions::PRESETS[i]);
                                let hint = match preset {
                                    Some((app, _, _, en, cs, _)) => fill(t.bind_hint, &[("app", app), ("where", if self.lang == "cs" { cs } else { en })]),
                                    None => t.focus_hint.to_string(),
                                };
                                ui.add_sized([320.0, 40.0], egui::Label::new(RichText::new(hint).size(12.5).color(MUTED)).wrap());
                                if preset_ix.is_some() && pill(ui, t.help, Look::Normal, false, true).clicked() {
                                    self.help = preset_ix;
                                }
                            }
                            Action::Media { key } => field(ui, t.media_label, |ui| {
                                let all = [MediaKey::PlayPause, MediaKey::Next, MediaKey::Previous, MediaKey::VolumeUp, MediaKey::VolumeDown, MediaKey::Mute];
                                let cur = all.iter().position(|k| k == key).unwrap_or(0);
                                egui::ComboBox::from_id_salt("media").selected_text(t.media_keys[cur]).width(180.0).show_ui(ui, |ui| {
                                    for (i, k) in all.iter().enumerate() {
                                        if ui.selectable_label(i == cur, t.media_keys[i]).clicked() {
                                            *key = *k;
                                            self.dirty = true;
                                        }
                                    }
                                });
                            }),
                            Action::Text { text } => field(ui, t.text_label, |ui| {
                                if ui.add(egui::TextEdit::multiline(text).desired_rows(2).desired_width(280.0)).changed() {
                                    self.dirty = true;
                                }
                            }),
                            Action::Board { board } => field(ui, t.board_label, |ui| {
                                let cur = boards.iter().find(|b| &b.0 == board).map(|b| b.1.clone()).unwrap_or_default();
                                egui::ComboBox::from_id_salt("goto").selected_text(cur).width(180.0).show_ui(ui, |ui| {
                                    for (bid, bname) in &boards {
                                        if ui.selectable_label(bid == board, bname).clicked() {
                                            *board = bid.clone();
                                            self.dirty = true;
                                        }
                                    }
                                });
                            }),
                        }
                        field(ui, t.hotkey_label, |ui| {
                            let capturing = self.capture == Some(Capture::Sound(s.id.clone()));
                            let text = if capturing {
                                t.capture_hint.to_string()
                            } else if s.hotkey.is_empty() {
                                t.set_key.to_string()
                            } else {
                                s.hotkey.clone()
                            };
                            if pill(ui, &text, Look::Normal, false, true).clicked() {
                                self.capture = Some(Capture::Sound(s.id.clone()));
                            }
                        });
                        field(ui, t.picture, |ui| {
                            ui.horizontal(|ui| {
                                let label = if s.image.is_some() { t.change } else { t.add_picture };
                                if pill(ui, label, Look::Normal, false, true).clicked() {
                                    acts.push(Act::PickImage(s.id.clone()));
                                }
                                if s.image.is_some() && pill(ui, t.remove, Look::Quiet, false, true).clicked() {
                                    acts.push(Act::RemoveImage(s.id.clone()));
                                }
                            });
                        });
                        if pill(ui, t.delete_sound, Look::Danger, false, true).clicked() {
                            acts.push(Act::DeleteSound(s.id.clone()));
                        }
                    });
                } else if let Some(b) = sh.cfg.boards.get_mut(self.board) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        field(ui, t.board_name, |ui| {
                            if ui.add(egui::TextEdit::singleline(&mut b.name).char_limit(30).desired_width(260.0)).changed() {
                                self.dirty = true;
                            }
                        });
                        if pill(ui, t.delete_board, Look::Danger, false, board_len > 1).clicked() {
                            acts.push(Act::DeleteBoard(b.id.clone()));
                        }
                        ui.label(RichText::new(t.pick_sound_hint).color(MUTED));
                    });
                }
            });
    }

    fn deck(&mut self, ui: &mut egui::Ui, sh: &mut Shared, acts: &mut Vec<Act>) {
        let t = self.t();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(PAPER).inner_margin(Margin::same(24))).show(ui, |ui| {
            let full = ui.max_rect().expand(24.0);
            vgradient(ui.painter(), full, 0.0, BAND, PAPER);
            let Some(board) = sh.cfg.boards.get(self.board) else { return };
            ui.horizontal(|ui| {
                ui.label(RichText::new(&board.name).font(FontId::new(32.0, display())).color(INK));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let hint = if self.edit {
                        t.hint_edit
                    } else if board.sounds.is_empty() {
                        t.hint_empty
                    } else {
                        t.hint_play
                    };
                    ui.label(RichText::new(hint).color(MUTED));
                });
            });
            ui.add_space(16.0);
            let sounds: Vec<(String, String, String, Option<String>, usize)> =
                board.sounds.iter().map(|s| (s.id.clone(), s.name.clone(), s.hotkey.clone(), s.image.clone(), action_index(&s.action))).collect();
            let board_id = board.id.clone();
            let playing = sh.playing.clone();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let gap = 16.0;
                let w = ui.available_width();
                let cols = ((w + gap) / (150.0 + gap)).floor().max(1.0);
                let size = (w - gap * (cols - 1.0)) / cols;
                let n = sounds.len() + 2;
                let rows = (n as f32 / cols).ceil();
                let (area, _) = ui.allocate_exact_size(vec2(w, rows * size + (rows - 1.0) * gap + 8.0), Sense::hover());
                let first_row = Rect::from_min_size(area.min, vec2(((sounds.len().max(1) as f32).min(cols)) * (size + gap) - gap, size));
                self.anchors.insert("pads", first_row);
                for i in 0..n {
                    let (c, r) = ((i as f32) % cols, (i as f32 / cols).floor());
                    let rect = Rect::from_min_size(area.min + vec2(c * (size + gap), r * (size + gap)), vec2(size, size));
                    if i == sounds.len() {
                        self.anchors.insert("add", rect);
                        if add_tile(ui, rect, "add-sounds", t.add_sounds, t.add_sounds_sub).clicked() {
                            acts.push(Act::PickSounds);
                        }
                        continue;
                    }
                    if i == sounds.len() + 1 {
                        if add_tile(ui, rect, "add-action", t.new_action, t.new_action_sub).clicked() {
                            let id = uid(6);
                            if let Some(b) = sh.cfg.boards.iter_mut().find(|b| b.id == board_id) {
                                let action = Action::Keys { combo: String::new() };
                                b.sounds.push(Sound { id: id.clone(), name: t.new_action_name.into(), file: String::new(), image: None, volume: 1.0, hotkey: String::new(), action });
                            }
                            self.edit = true;
                            self.selected = Some(id);
                            self.dirty = true;
                        }
                        continue;
                    }
                    let (id, name, hotkey, image, kind) = &sounds[i];
                    let tex = image.as_ref().and_then(|f| self.texture(ui.ctx(), f));
                    let key = if hotkey.is_empty() {
                        // Action pads show what they are where a sound pad shows its hotkey.
                        if *kind == 0 { String::new() } else { t.kinds[*kind].to_string() }
                    } else if self.hk_failed.contains(id) {
                        format!("{hotkey} {}", t.taken_suffix)
                    } else {
                        hotkey.clone()
                    };
                    let selected = self.edit && self.selected.as_deref() == Some(id.as_str());
                    let resp = pad(ui, rect, Id::unique(("pad", id)), name, &key, playing.contains(id), selected, tex.as_ref());
                    if resp.clicked() {
                        if self.edit {
                            self.selected = Some(id.clone());
                        } else {
                            let _ = self.tx.send(Cmd::Play(id.clone()));
                        }
                    }
                }
            });
        });
    }

    /// Step-by-step guide for binding a Discord/OBS preset, with its own send button.
    fn help_modal(&mut self, ctx: &egui::Context) {
        let Some((app, en, cs, where_en, where_cs, keys)) = self.help.and_then(|i| actions::PRESETS.get(i)).copied() else { return };
        let t = self.t();
        let cs_ui = self.lang == "cs";
        let place = if cs_ui { where_cs } else { where_en };
        let combo_text = keys.replace('+', " + ");
        let mut close = false;
        let resp = egui::Modal::new(Id::unique("help"))
            .frame(egui::Frame::new().fill(PAPER3).corner_radius(CornerRadius::same(20)).inner_margin(Margin::same(24)))
            .backdrop_color(Color32::from_black_alpha(170))
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(format!("{app}: {}", if cs_ui { cs } else { en })).font(FontId::new(24.0, display())).color(INK));
                ui.add_space(14.0);
                for (i, step) in t.help_steps.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(format!("{}", i + 1)).font(FontId::new(15.0, semibold())).color(accent()));
                        ui.add_space(6.0);
                        ui.add(egui::Label::new(RichText::new(fill(step, &[("app", app), ("where", place), ("combo", &combo_text)])).size(14.0).color(INK)).wrap());
                    });
                    ui.add_space(8.0);
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if pill(ui, t.send_test, Look::Normal, false, true).clicked() {
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(3));
                            actions::send_combo(keys);
                        });
                        self.toast(t.sent_soon.into(), false);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, t.close, Look::Primary, false, true).clicked() {
                            close = true;
                        }
                    });
                });
            });
        if close || resp.should_close() {
            self.help = None;
        }
    }

    fn settings_modal(&mut self, ctx: &egui::Context, sh: &mut Shared) {        if !self.settings_open {
            return;
        }
        let t = self.t();
        let mut close = false;
        let mut accent_changed = false;
        let resp = egui::Modal::new(Id::unique("settings"))
            .frame(egui::Frame::new().fill(PAPER3).corner_radius(CornerRadius::same(20)).inner_margin(Margin::same(24)))
            .backdrop_color(Color32::from_black_alpha(170))
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new(t.settings).font(FontId::new(26.0, display())).color(INK));
                ui.add_space(16.0);

                ui.label(RichText::new(t.language).font(FontId::new(13.0, semibold())).color(MUTED));
                ui.horizontal(|ui| {
                    for (code, label) in [("en", "English"), ("cs", "Čeština")] {
                        if tab(ui, label, sh.cfg.settings.lang == code).clicked() && sh.cfg.settings.lang != code {
                            sh.cfg.settings.lang = code.into();
                            self.lang = code.into();
                            self.dirty = true;
                        }
                    }
                });
                ui.add_space(16.0);

                ui.label(RichText::new(t.accent).font(FontId::new(13.0, semibold())).color(MUTED));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for (hex, en, cs) in PRESETS {
                        let on = sh.cfg.settings.accent.eq_ignore_ascii_case(hex);
                        let name = if self.lang == "cs" { *cs } else { *en };
                        if swatch(ui, parse_hex(hex).unwrap_or(0), on).on_hover_text(name).clicked() {
                            sh.cfg.settings.accent = hex.to_string();
                            self.hex_edit = hex.to_string();
                            accent_changed = true;
                        }
                    }
                });
                ui.add_space(10.0);
                ui.label(RichText::new(t.custom_hex).font(FontId::new(13.0, semibold())).color(MUTED));
                ui.horizontal(|ui| {
                    let valid = parse_hex(&self.hex_edit);
                    let edit = ui.add(egui::TextEdit::singleline(&mut self.hex_edit).char_limit(7).desired_width(120.0).font(egui::TextStyle::Monospace));
                    if edit.changed() {
                        if let Some(v) = parse_hex(&self.hex_edit) {
                            sh.cfg.settings.accent = format!("#{v:06X}");
                            accent_changed = true;
                        }
                    }
                    match valid {
                        Some(v) => {
                            swatch(ui, v, false);
                        }
                        None => {
                            ui.label(RichText::new(t.bad_hex).color(ERROR));
                        }
                    }
                });
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if switch(ui, &mut sh.cfg.settings.background, true).clicked() {
                        self.dirty = true;
                    }
                    ui.label(RichText::new(t.background).color(INK2));
                });
                ui.add_space(18.0);
                ui.horizontal(|ui| {
                    if pill(ui, t.show_tour, Look::Normal, false, true).clicked() {
                        self.tour = Some(0);
                        close = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, t.close, Look::Primary, false, true).clicked() {
                            close = true;
                        }
                    });
                });
            });
        if accent_changed {
            set_accent(&sh.cfg.settings.accent);
            apply_visuals(ctx);
            self.dirty = true;
        }
        if close || resp.should_close() {
            self.settings_open = false;
        }
    }

    fn tour_overlay(&mut self, ctx: &egui::Context, sh: &mut Shared) {
        let Some(step) = self.tour else { return };
        let t = self.t();
        let n = t.steps.len();
        let screen = ctx.content_rect();
        let target = TOUR_TARGETS[step].and_then(|k| self.anchors.get(k)).map(|r| r.expand(8.0));

        egui::Area::new(Id::unique("tour-dim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            let _ = ui.allocate_exact_size(screen.size(), Sense::click()); // swallow clicks behind the tour
            let p = ui.painter();
            let dim = Color32::from_black_alpha(175);
            match target {
                Some(r) => {
                    p.rect_filled(Rect::from_min_max(screen.min, pos2(screen.right(), r.top())), 0.0, dim);
                    p.rect_filled(Rect::from_min_max(pos2(screen.left(), r.bottom()), screen.max), 0.0, dim);
                    p.rect_filled(Rect::from_min_max(pos2(screen.left(), r.top()), pos2(r.left(), r.bottom())), 0.0, dim);
                    p.rect_filled(Rect::from_min_max(pos2(r.right(), r.top()), pos2(screen.right(), r.bottom())), 0.0, dim);
                    for i in 1..=3 {
                        p.rect_stroke(r.expand(i as f32 * 2.0), 14.0, Stroke::new(2.0, accent_glow(60 / i)), StrokeKind::Outside);
                    }
                    p.rect_stroke(r, 14.0, Stroke::new(2.0, accent()), StrokeKind::Outside);
                }
                None => {
                    p.rect_filled(screen, 0.0, dim);
                }
            }
        });

        let card_w = 360.0;
        let card_h = 230.0;
        let pos = match target {
            None => screen.center() - vec2(card_w / 2.0, card_h / 2.0),
            Some(r) if r.center().x > screen.center().x + 150.0 && r.width() < 420.0 && r.top() > screen.top() + 80.0 => {
                // Targets in the right-hand mixer: card sits to their left.
                pos2(r.left() - card_w - 20.0, r.top().clamp(screen.top() + 16.0, screen.bottom() - card_h - 16.0))
            }
            Some(r) => {
                let x = (r.center().x - card_w / 2.0).clamp(screen.left() + 16.0, screen.right() - card_w - 16.0);
                let y = if r.bottom() + 16.0 + card_h < screen.bottom() { r.bottom() + 16.0 } else { r.top() - 16.0 - card_h };
                pos2(x, y)
            }
        };
        let mut next = Some(step);
        let mut finish = false;
        egui::Area::new(Id::unique("tour-card")).order(egui::Order::Tooltip).fixed_pos(pos).show(ctx, |ui| {
            egui::Frame::new()
                .fill(PAPER3)
                .stroke(Stroke::new(1.0, accent_soft()))
                .corner_radius(CornerRadius::same(16))
                .inner_margin(Margin::same(20))
                .shadow(egui::epaint::Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(160) })
                .show(ui, |ui| {
                    ui.set_width(card_w - 40.0);
                    let (title, body) = t.steps[step];
                    ui.label(RichText::new(format!("{} / {}", step + 1, n)).font(FontId::new(12.5, semibold())).color(accent()));
                    ui.add_space(4.0);
                    ui.label(RichText::new(title).font(FontId::new(22.0, display())).color(INK));
                    ui.add_space(6.0);
                    ui.label(RichText::new(body).color(INK2));
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if step + 1 < n && pill(ui, t.skip, Look::Quiet, false, true).clicked() {
                            finish = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let last = step + 1 == n;
                            if pill(ui, if last { t.finish } else { t.next }, Look::Primary, false, true).clicked() {
                                if last { finish = true } else { next = Some(step + 1) }
                            }
                            if step > 0 && pill(ui, t.back, Look::Normal, false, true).clicked() {
                                next = Some(step - 1);
                            }
                        });
                    });
                });
        });
        let (esc, right, left) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::ArrowLeft)));
        if esc {
            finish = true;
        } else if right {
            if step + 1 < n { next = Some(step + 1) } else { finish = true }
        } else if left && step > 0 {
            next = Some(step - 1);
        }
        if finish {
            self.tour = None;
            if !sh.cfg.settings.tutorial_done {
                sh.cfg.settings.tutorial_done = true;
                self.dirty = true;
            }
        } else {
            self.tour = next;
        }
    }

    fn connect_modal(&mut self, ctx: &egui::Context) {
        let t = self.t();
        let Some(qr) = &self.qr else { return };
        let mut close = false;
        let mut tab_pick = None;
        let app_tab = self.connect_tab == 1;
        let resp = egui::Modal::new(Id::unique("connect"))
            .frame(egui::Frame::new().fill(PAPER3).corner_radius(CornerRadius::same(20)).inner_margin(Margin::same(24)))
            .backdrop_color(Color32::from_black_alpha(170))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (i, label) in [t.tab_page, t.tab_app].into_iter().enumerate() {
                        if tab(ui, label, self.connect_tab == i).clicked() {
                            tab_pick = Some(i);
                        }
                    }
                });
                ui.add_space(16.0);
                if app_tab {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 28.0;
                        for (code, title, body) in [(&self.qr_app, t.app_step1, t.app_step1_body), (qr, t.app_step2, t.app_step2_body)] {
                            ui.vertical(|ui| {
                                ui.set_width(250.0);
                                qr_tile(ui, code, 220.0);
                                ui.add_space(10.0);
                                ui.label(RichText::new(title).font(FontId::new(20.0, display())).color(INK));
                                ui.add_space(4.0);
                                ui.label(RichText::new(body).color(MUTED));
                            });
                        }
                    });
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t.firewall_hint).size(12.0).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if pill(ui, t.close, Look::Quiet, false, true).clicked() {
                                close = true;
                            }
                        });
                    });
                    return;
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 24.0;
                    qr_tile(ui, qr, 240.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(300.0);
                        ui.label(RichText::new(t.scan_title).font(FontId::new(26.0, display())).color(INK));
                        ui.add_space(6.0);
                        ui.label(RichText::new(t.scan_body).color(MUTED));
                        ui.add_space(10.0);
                        ui.label(RichText::new(&qr.url).monospace().color(INK2));
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if pill(ui, t.copy_link, Look::Normal, false, true).clicked() {
                                ui.ctx().copy_text(qr.url.clone());
                            }
                            if pill(ui, t.close, Look::Quiet, false, true).clicked() {
                                close = true;
                            }
                        });
                        ui.add_space(10.0);
                        ui.label(RichText::new(t.firewall_hint).size(12.0).color(MUTED));
                    });
                });
            });
        if let Some(i) = tab_pick {
            self.connect_tab = i;
        }
        if close || resp.should_close() {
            self.qr = None;
        }
    }
    fn paint_toasts(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(Id::unique("toasts")).order(egui::Order::Tooltip).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0)).show(ctx, |ui| {
            for t in &self.toasts {
                egui::Frame::new()
                    .fill(PAPER3)
                    .stroke(Stroke::new(1.0, if t.error { ERROR } else { RULE }))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(440.0);
                        ui.label(RichText::new(&t.text).color(INK));
                    });
                ui.add_space(6.0);
            }
        });
        // Wake up once more to take the toast down; nothing repaints continuously.
        let next = self.toasts.iter().map(|t| t.until).min().unwrap();
        ctx.request_repaint_after(next.saturating_duration_since(now) + Duration::from_millis(20));
    }
}

fn make_qr(url: String) -> Option<Qr> {
    let code = qrcode::QrCode::new(url.as_bytes()).ok()?;
    let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    Some(Qr { url, width: code.width(), dark })
}

/// Cream card with the QR modules; a 12 px quiet zone so phone cameras lock on.
fn qr_tile(ui: &mut egui::Ui, qr: &Qr, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), CREAM);
    let m = (rect.width() - 24.0) / qr.width as f32;
    for (i, d) in qr.dark.iter().enumerate() {
        if *d {
            let (x, y) = ((i % qr.width) as f32, (i / qr.width) as f32);
            p.rect_filled(Rect::from_min_size(rect.min + vec2(12.0 + x * m, 12.0 + y * m), vec2(m + 0.3, m + 0.3)), 0.0, QR_INK);
        }
    }
}

fn action_index(a: &Action) -> usize {
    match a {
        Action::Sound => 0,
        Action::Open { .. } => 1,
        Action::Keys { .. } => 2,
        Action::Media { .. } => 3,
        Action::Text { .. } => 4,
        Action::Board { .. } => 5,
    }
}

fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).font(FontId::new(13.0, semibold())).color(MUTED));
        add(ui);
    });
}

fn device_combo(ui: &mut egui::Ui, id: &str, label: &str, value: &mut String, list: &[String], default_text: &str) -> bool {
    let mut changed = false;
    ui.label(RichText::new(label).font(FontId::new(13.0, semibold())).color(MUTED));
    let shown = if value.is_empty() { default_text.to_string() } else { value.clone() };
    egui::ComboBox::from_id_salt(id).selected_text(shown).width(ui.available_width()).show_ui(ui, |ui| {
        changed |= ui.selectable_value(value, String::new(), default_text).changed();
        for d in list {
            changed |= ui.selectable_value(value, d.clone(), d).changed();
        }
    });
    ui.add_space(10.0);
    changed
}

/// One mixer channel: level figure, vertical fader, name, optional on/off switch.
fn strip(ui: &mut egui::Ui, label: &str, value: &mut f32, max: f32, enabled: bool, switch_state: Option<(&mut bool, &mut bool)>) -> bool {
    let mut changed = false;
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(format!("{}", (*value * 100.0).round())).font(FontId::new(17.0, display())).color(INK));
        changed = vfader(ui, value, max, enabled).changed();
        ui.label(RichText::new(label).font(FontId::new(13.0, semibold())).color(MUTED));
        match switch_state {
            Some((on, toggled)) => {
                if switch(ui, on, enabled).clicked() {
                    *toggled = true;
                }
            }
            None => {
                ui.add_space(24.0);
            }
        }
    });
    changed
}

fn apply_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = PAPER;
    v.window_fill = PAPER3;
    v.extreme_bg_color = WELL;
    v.faint_bg_color = PAPER2;
    v.window_stroke = Stroke::new(1.0, RULE);
    v.selection.bg_fill = accent_soft();
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = accent();
    v.text_cursor.stroke = Stroke::new(2.0, accent());
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(6);
        w.fg_stroke = Stroke::new(1.0, INK);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, RULE2);
    v.widgets.inactive.bg_fill = WELL;
    v.widgets.inactive.weak_bg_fill = WELL;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, RULE);
    v.widgets.hovered.weak_bg_fill = PAPER3;
    v.widgets.hovered.bg_fill = PAPER3;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, MUTED);
    v.widgets.active.weak_bg_fill = accent_soft();
    v.widgets.active.bg_fill = accent_soft();
    v.widgets.active.bg_stroke = Stroke::new(1.0, accent());
    v.widgets.open.weak_bg_fill = PAPER3;
    ctx.set_visuals(v);
}

fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let win = std::path::Path::new("C:\\Windows\\Fonts");
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-sb", "seguisb.ttf"), ("segoe-sl", "segoeuisl.ttf")] {
        if let Ok(bytes) = std::fs::read(win.join(file)) {
            fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
        }
    }
    let has = |n: &str| fonts.font_data.contains_key(n);
    let mut prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if has("segoe") {
        prop.insert(0, "segoe".into());
    }
    let mut sb = prop.clone();
    if has("segoe-sb") {
        sb.insert(0, "segoe-sb".into());
    }
    let mut sl = prop.clone();
    if has("segoe-sl") {
        sl.insert(0, "segoe-sl".into());
    }
    fonts.families.insert(FontFamily::Proportional, prop);
    fonts.families.insert(semibold(), sb);
    fonts.families.insert(display(), sl);
    ctx.set_fonts(fonts);
    apply_visuals(ctx);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.interact_size.y = 36.0;
        s.spacing.button_padding = vec2(12.0, 8.0);
        s.text_styles.insert(egui::TextStyle::Body, FontId::new(14.5, FontFamily::Proportional));
        s.text_styles.insert(egui::TextStyle::Button, FontId::new(14.0, semibold()));
        s.text_styles.insert(egui::TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace));
    });
}

fn main() -> eframe::Result {
    let cfg = Config::load();
    set_accent(&cfg.settings.accent);
    let lang = cfg.settings.lang.clone();
    let shared: SharedRef = Arc::new(Mutex::new(Shared {
        cfg,
        playing: HashSet::new(),
        devices: Default::default(),
        routed: false,
        toasts: vec![],
        ctx: None,
        sse: vec![],
        goto_board: None,
    }));
    let tx = engine::spawn(shared.clone());
    if let Err(e) = server::spawn(shared.clone(), tx.clone()) {
        // Already running (maybe hidden in the tray): ask that copy to show its window, then leave.
        if let Ok(mut s) = std::net::TcpStream::connect(("127.0.0.1", server::port())) {
            use std::io::Write;
            if s.write_all(b"GET /show HTTP/1.0\r\n\r\n").is_ok() {
                return Ok(());
            }
        }
        rfd::MessageDialog::new()
            .set_title("Virtual Stream Deck")
            .set_description(fill(tr(&lang).port_busy, &[("port", &server::port().to_string()), ("err", &e)]))
            .set_level(rfd::MessageLevel::Error)
            .show();
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Virtual Stream Deck")
            .with_decorations(false)
            .with_icon({
                let (rgba, n) = tray::icon_rgba();
                egui::IconData { rgba, width: n, height: n }
            })
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([980.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Virtual Stream Deck",
        options,
        Box::new(move |cc| {
            setup_style(&cc.egui_ctx);
            {
                let mut sh = shared.lock().unwrap();
                sh.ctx = Some(cc.egui_ctx.clone());
                let pending = std::mem::take(&mut sh.toasts);
                for (t, e) in pending {
                    toast(&mut sh, t, e);
                }
            }
            let t = tr(&lang);
            let quit_shared = shared.clone();
            let mut app = App::new(shared, tx);
            app.tray = tray::build(t.tray_open, t.tray_quit, move || {
                quit_shared.lock().unwrap().cfg.save();
                std::process::exit(0);
            });
            Ok(Box::new(app))
        }),
    )
}
