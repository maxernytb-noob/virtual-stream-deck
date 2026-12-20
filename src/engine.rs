//! Audio engine thread. Owns the cpal streams; everyone else talks to it through `Cmd`.
//! Streams are paused whenever nothing plays and the mic is off, so idle cost is ~zero.
use crate::config::Action;
use crate::i18n::fill;

use crate::config::{sounds_dir, Config};
use crate::decode::{decode, Clip};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub enum Cmd {
    Play(String),
    StopAll,
    ToggleMic,
    ToggleMonitor,
    /// Output, mic or monitor device changed in settings.
    Routing,
    /// A volume changed.
    Gains,
    RefreshDevices,
    Load(String),
    Unload(String),
    Loaded(String, Result<Arc<Clip>, String>),
    Ended(u64),
    StreamError,
}

#[derive(Default)]
pub struct Devices {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
}

pub struct Shared {
    pub cfg: Config,
    pub playing: HashSet<String>,
    pub devices: Devices,
    /// True when sound goes into a virtual cable (not straight to the speakers).
    pub routed: bool,
    pub toasts: Vec<(String, bool)>,
    pub ctx: Option<eframe::egui::Context>,
    pub sse: Vec<TcpStream>,
    /// Set by a Board pad pressed via hotkey; the window switches to it on its next frame.
    pub goto_board: Option<String>,
}

pub type SharedRef = Arc<Mutex<Shared>>;

/// Push state to phones and wake the window.
pub fn notify(sh: &mut Shared) {
    crate::server::broadcast(sh);
    if let Some(ctx) = &sh.ctx {
        ctx.request_repaint();
    }
}

pub fn toast(sh: &mut Shared, msg: impl Into<String>, error: bool) {
    sh.toasts.push((msg.into(), error));
    if let Some(ctx) = &sh.ctx {
        ctx.request_repaint();
    }
}

// ---------- mixer stream ----------

enum Msg {
    Play { handle: u64, clip: Arc<Clip>, gain: f32 },
    Stop(u64),
    StopAll,
    Master(f32),
    MicGain(f32),
    Mic(Option<Arc<Mutex<VecDeque<f32>>>>),
}

struct Voice {
    handle: u64,
    clip: Arc<Clip>,
    pos: f64,
    step: f64,
    gain: f32,
    done: bool,
}

struct Out {
    stream: cpal::Stream,
    tx: Sender<Msg>,
    rate: u32,
    running: bool,
}

impl Out {
    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
    }
    fn set_running(&mut self, on: bool) {
        if on != self.running {
            let _ = if on { self.stream.play() } else { self.stream.pause() };
            self.running = on;
        }
    }
}

#[inline]
fn frame_at(c: &Clip, i: usize) -> (f32, f32) {
    const K: f32 = 1.0 / 32768.0;
    if c.channels == 1 {
        let x = c.data[i] as f32 * K;
        (x, x)
    } else {
        (c.data[2 * i] as f32 * K, c.data[2 * i + 1] as f32 * K)
    }
}

fn build_out(device: &cpal::Device, ended: Option<Sender<Cmd>>, err_tx: Sender<Cmd>) -> Result<Out, String> {
    let sc = device.default_output_config().map_err(|e| e.to_string())?;
    let config = sc.config();
    let (tx, rx) = channel::<Msg>();
    let rate = config.sample_rate;
    let stream = match sc.sample_format() {
        cpal::SampleFormat::F32 => mixer::<f32>(device, config, rx, ended, err_tx),
        cpal::SampleFormat::I16 => mixer::<i16>(device, config, rx, ended, err_tx),
        cpal::SampleFormat::I32 => mixer::<i32>(device, config, rx, ended, err_tx),
        cpal::SampleFormat::U16 => mixer::<u16>(device, config, rx, ended, err_tx),
        f => return Err(format!("unsupported sample format {f:?}")),
    }?;
    stream.pause().ok();
    Ok(Out { stream, tx, rate, running: false })
}

fn mixer<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    rx: Receiver<Msg>,
    ended: Option<Sender<Cmd>>,
    err_tx: Sender<Cmd>,
) -> Result<cpal::Stream, String> {
    let ch = config.channels as usize;
    let out_rate = config.sample_rate as f64;
    let mut voices: Vec<Voice> = Vec::with_capacity(32);
    let mut master = 1.0f32;
    let mut mic_gain = 1.0f32;
    let mut mic: Option<Arc<Mutex<VecDeque<f32>>>> = None;
    let mut micbuf: Vec<f32> = Vec::with_capacity(16384);
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _| {
                while let Ok(m) = rx.try_recv() {
                    match m {
                        Msg::Play { handle, clip, gain } => {
                            let step = clip.rate as f64 / out_rate;
                            voices.push(Voice { handle, clip, pos: 0.0, step, gain, done: false });
                        }
                        Msg::Stop(h) => voices.retain(|v| v.handle != h),
                        Msg::StopAll => voices.clear(),
                        Msg::Master(g) => master = g,
                        Msg::MicGain(g) => mic_gain = g,
                        Msg::Mic(q) => mic = q,
                    }
                }
                let frames = data.len() / ch;
                micbuf.clear();
                if let Some(q) = &mic {
                    // try_lock: never block the audio thread; a skipped block is 10 ms of silence.
                    if let Ok(mut q) = q.try_lock() {
                        let n = (frames * 2).min(q.len());
                        micbuf.extend(q.drain(..n));
                    }
                }
                for (i, frame) in data.chunks_mut(ch).enumerate() {
                    let (mut l, mut r) = (0.0f32, 0.0f32);
                    for v in voices.iter_mut() {
                        let i0 = v.pos as usize;
                        if i0 + 1 >= v.clip.frames() {
                            v.done = true;
                            continue;
                        }
                        let t = (v.pos - i0 as f64) as f32;
                        let (a, b) = frame_at(&v.clip, i0);
                        let (c, d) = frame_at(&v.clip, i0 + 1);
                        l += (a + (c - a) * t) * v.gain;
                        r += (b + (d - b) * t) * v.gain;
                        v.pos += v.step;
                    }
                    l *= master;
                    r *= master;
                    if 2 * i + 1 < micbuf.len() {
                        l += micbuf[2 * i] * mic_gain;
                        r += micbuf[2 * i + 1] * mic_gain;
                    }
                    let (l, r) = (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0));
                    if ch == 1 {
                        frame[0] = T::from_sample((l + r) * 0.5);
                    } else {
                        frame[0] = T::from_sample(l);
                        frame[1] = T::from_sample(r);
                        for s in &mut frame[2..] {
                            *s = T::from_sample(0.0f32);
                        }
                    }
                }
                voices.retain(|v| {
                    if v.done {
                        if let Some(tx) = &ended {
                            let _ = tx.send(Cmd::Ended(v.handle));
                        }
                    }
                    !v.done
                });
            },
            move |_e| {
                let _ = err_tx.send(Cmd::StreamError);
            },
            None,
        )
        .map_err(|e| e.to_string())
}

fn build_mic(device: &cpal::Device, out_rate: u32, queue: Arc<Mutex<VecDeque<f32>>>) -> Result<cpal::Stream, String> {
    let sc = device.default_input_config().map_err(|e| e.to_string())?;
    let config = sc.config();
    let s = match sc.sample_format() {
        cpal::SampleFormat::F32 => mic_stream::<f32>(device, config, out_rate, queue),
        cpal::SampleFormat::I16 => mic_stream::<i16>(device, config, out_rate, queue),
        cpal::SampleFormat::I32 => mic_stream::<i32>(device, config, out_rate, queue),
        cpal::SampleFormat::U16 => mic_stream::<u16>(device, config, out_rate, queue),
        f => return Err(format!("unsupported sample format {f:?}")),
    }?;
    s.play().map_err(|e| e.to_string())?;
    Ok(s)
}

fn mic_stream<T: SizedSample>(device: &cpal::Device, config: cpal::StreamConfig, out_rate: u32, queue: Arc<Mutex<VecDeque<f32>>>) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let n = config.channels as usize;
    let step = config.sample_rate as f64 / out_rate as f64;
    let max = (out_rate / 10) as usize * 2; // keep at most 100 ms queued so the voice never lags
    let (mut prev, mut frac) = (0.0f32, 0.0f64);
    device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                let Ok(mut q) = queue.lock() else { return };
                for fr in data.chunks(n) {
                    let x = fr.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / n as f32;
                    // linear resample from the mic rate to the output rate
                    while frac < 1.0 {
                        let y = prev + (x - prev) * frac as f32;
                        q.push_back(y);
                        q.push_back(y);
                        frac += step;
                    }
                    frac -= 1.0;
                    prev = x;
                }
                if q.len() > max {
                    let extra = q.len() - max;
                    q.drain(..extra);
                }
            },
            |_e| {},
            None,
        )
        .map_err(|e| e.to_string())
}

// ---------- engine ----------

struct Engine {
    shared: SharedRef,
    tx: Sender<Cmd>,
    out: Option<Out>,
    mon: Option<Out>,
    mic: Option<cpal::Stream>,
    clips: HashMap<String, Arc<Clip>>,
    loading: HashSet<String>,
    pending: HashSet<String>,
    voices: HashMap<String, u64>,
    handles: HashMap<u64, String>,
    next: u64,
    last_rebuild: Option<Instant>,
}

pub fn spawn(shared: SharedRef) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let tx2 = tx.clone();
    std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            let mut e = Engine {
                shared,
                tx: tx2,
                out: None,
                mon: None,
                mic: None,
                clips: HashMap::new(),
                loading: HashSet::new(),
                pending: HashSet::new(),
                voices: HashMap::new(),
                handles: HashMap::new(),
                next: 1,
                last_rebuild: None,
            };
            e.refresh_devices();
            e.routing();
            let files: Vec<String> = e.shared.lock().unwrap().cfg.boards.iter().flat_map(|b| &b.sounds).filter(|s| !s.file.is_empty()).map(|s| s.file.clone()).collect();
            for f in files {
                e.load(f);
            }
            loop {
                match rx.recv_timeout(std::time::Duration::from_secs(3)) {
                    Ok(cmd) => e.handle(cmd),
                    // VB-Cable installed while we run: pick it up without a restart or a Refresh click.
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => e.watch_for_cable(),
                    Err(_) => break,
                }
            }
        })
        .expect("audio thread");
    tx
}

fn find_device(list: impl Iterator<Item = cpal::Device>, name: &str) -> Option<cpal::Device> {
    let mut list = list;
    list.find(|d| d.to_string() == name)
}

impl Engine {
    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Play(id) => {
                let action = self.shared.lock().unwrap().cfg.find(&id).map(|s| s.action.clone());
                match action {
                    Some(Action::Sound) => self.play(&id),
                    Some(Action::Open { target }) => crate::actions::open(&target),
                    Some(Action::Keys { combo }) => {
                        crate::actions::send_combo(&combo);
                    }
                    Some(Action::Media { key }) => crate::actions::media(key),
                    Some(Action::Text { text }) => crate::actions::type_text(&text),
                    Some(Action::Board { board }) => {
                        let mut sh = self.shared.lock().unwrap();
                        sh.goto_board = Some(board);
                        notify(&mut sh);
                    }
                    None => {}
                }
            }
            Cmd::StopAll => self.stop_all(),
            Cmd::ToggleMic => {
                let mut sh = self.shared.lock().unwrap();
                sh.cfg.settings.mic_on = !sh.cfg.settings.mic_on;
                sh.cfg.save();
                drop(sh);
                self.setup_mic();
                notify(&mut self.shared.lock().unwrap());
            }
            Cmd::ToggleMonitor => {
                let mut sh = self.shared.lock().unwrap();
                sh.cfg.settings.monitor_on = !sh.cfg.settings.monitor_on;
                sh.cfg.save();
                drop(sh);
                self.setup_monitor();
                notify(&mut self.shared.lock().unwrap());
            }
            Cmd::Routing => self.routing(),
            Cmd::Gains => self.gains(),
            Cmd::RefreshDevices => {
                self.refresh_devices();
                self.routing();
            }
            Cmd::Load(f) => self.load(f),
            Cmd::Unload(f) => {
                self.clips.remove(&f);
            }
            Cmd::Loaded(file, res) => self.loaded(file, res),
            Cmd::Ended(h) => {
                if let Some(id) = self.handles.remove(&h) {
                    self.voices.remove(&id);
                    let mut sh = self.shared.lock().unwrap();
                    sh.playing.remove(&id);
                    notify(&mut sh);
                    drop(sh);
                    self.idle_check();
                }
            }
            Cmd::StreamError => {
                // A device vanished (unplugged, driver restart). Rebuild, but not in a tight loop.
                if self.last_rebuild.is_none_or(|t| t.elapsed().as_secs() >= 3) {
                    self.refresh_devices();
                    self.routing();
                }
            }
        }
    }

    /// Returns true when it switched the output to a newly found cable.
    fn refresh_devices(&mut self) -> bool {
        let host = cpal::default_host();
        let outputs = host.output_devices().map(|it| it.map(|d| d.to_string()).collect()).unwrap_or_default();
        let inputs: Vec<String> = host
            .input_devices()
            .map(|it| it.map(|d| d.to_string()).filter(|n| !n.contains("CABLE Output")).collect())
            .unwrap_or_default();
        let mut sh = self.shared.lock().unwrap();
        sh.devices = Devices { outputs, inputs };
        // Automatic (unset or empty) or a device that is gone: take the cable if there is one.
        let current = sh.cfg.settings.output.clone().unwrap_or_default();
        if current.is_empty() || !sh.devices.outputs.contains(&current) {
            if let Some(cable) = sh.devices.outputs.iter().find(|n| n.contains("CABLE Input")).cloned() {
                sh.cfg.settings.output = Some(cable);
                sh.cfg.save();
                return true;
            }
        }
        false
    }

    /// Runs every 3 s while idle; only enumerates devices when no cable is in use yet.
    fn watch_for_cable(&mut self) {
        if self.shared.lock().unwrap().routed || !self.voices.is_empty() {
            return;
        }
        let present = cpal::default_host().output_devices().map(|mut it| it.any(|d| d.to_string().contains("CABLE Input"))).unwrap_or(false);
        if present && self.refresh_devices() {
            self.routing();
        }
    }

    fn routing(&mut self) {
        self.last_rebuild = Some(Instant::now());
        self.stop_all();
        self.mic = None;
        self.mon = None;
        self.out = None;
        let host = cpal::default_host();
        let want = self.shared.lock().unwrap().cfg.settings.output.clone().unwrap_or_default();
        let cable = if want.is_empty() { None } else { host.output_devices().ok().and_then(|d| find_device(d, &want)) };
        let routed = cable.is_some();
        let dev = cable.or_else(|| host.default_output_device());
        let mut err = None;
        if let Some(dev) = dev {
            match build_out(&dev, Some(self.tx.clone()), self.tx.clone()) {
                Ok(o) => self.out = Some(o),
                Err(e) => err = Some(fill(self.t().out_fail, &[("err", &e.to_string())])),
            }
        }
        {
            let mut sh = self.shared.lock().unwrap();
            sh.routed = routed && self.out.is_some();
            if let Some(e) = err {
                toast(&mut sh, e, true);
            }
        }
        self.setup_monitor();
        self.setup_mic();
        self.gains();
        notify(&mut self.shared.lock().unwrap());
    }

    fn t(&self) -> &'static crate::i18n::Tr {
        crate::i18n::tr(&self.shared.lock().unwrap().cfg.settings.lang)
    }

    fn setup_monitor(&mut self) {
        self.mon = None;
        let (routed, on, name) = {
            let sh = self.shared.lock().unwrap();
            (sh.routed, sh.cfg.settings.monitor_on, sh.cfg.settings.monitor_out.clone())
        };
        // Without a cable the sound already plays on the speakers; a second copy would double it.
        if !routed || !on {
            return;
        }
        let host = cpal::default_host();
        let dev = if name.is_empty() { None } else { host.output_devices().ok().and_then(|d| find_device(d, &name)) };
        if let Some(dev) = dev.or_else(|| host.default_output_device()) {
            match build_out(&dev, None, self.tx.clone()) {
                Ok(o) => self.mon = Some(o),
                Err(e) => toast(&mut self.shared.lock().unwrap(), fill(self.t().mon_fail, &[("err", &e.to_string())]), true),
            }
        }
        self.gains();
    }

    fn setup_mic(&mut self) {
        self.mic = None;
        if let Some(o) = &self.out {
            o.send(Msg::Mic(None));
        }
        let (routed, on, name) = {
            let sh = self.shared.lock().unwrap();
            (sh.routed, sh.cfg.settings.mic_on, sh.cfg.settings.mic.clone())
        };
        // Only into a cable: sending your mic to your own speakers would echo.
        if routed && on {
            if let Some(out) = &self.out {
                let host = cpal::default_host();
                let dev = if name.is_empty() { None } else { host.input_devices().ok().and_then(|d| find_device(d, &name)) };
                if let Some(dev) = dev.or_else(|| host.default_input_device()) {
                    let q = Arc::new(Mutex::new(VecDeque::with_capacity(out.rate as usize / 5)));
                    match build_mic(&dev, out.rate, q.clone()) {
                        Ok(s) => {
                            out.send(Msg::Mic(Some(q)));
                            self.mic = Some(s);
                        }
                        Err(e) => toast(&mut self.shared.lock().unwrap(), fill(self.t().mic_fail, &[("err", &e.to_string())]), true),
                    }
                }
            }
        }
        self.idle_check();
    }

    fn gains(&mut self) {
        let s = self.shared.lock().unwrap().cfg.settings.clone();
        if let Some(o) = &self.out {
            o.send(Msg::Master(s.master));
            o.send(Msg::MicGain(s.mic_vol));
        }
        if let Some(o) = &self.mon {
            o.send(Msg::Master(s.monitor_vol));
        }
    }

    /// Pause both outputs when silent so Windows' audio engine has nothing to pull.
    fn idle_check(&mut self) {
        let busy = !self.voices.is_empty();
        let mic = self.mic.is_some();
        if let Some(o) = &mut self.out {
            o.set_running(busy || mic);
        }
        if let Some(o) = &mut self.mon {
            o.set_running(busy);
        }
    }

    fn load(&mut self, file: String) {
        if file.is_empty() || self.clips.contains_key(&file) || !self.loading.insert(file.clone()) {
            return;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = decode(&sounds_dir().join(&file)).map(Arc::new);
            let _ = tx.send(Cmd::Loaded(file, res));
        });
    }

    fn loaded(&mut self, file: String, res: Result<Arc<Clip>, String>) {
        self.loading.remove(&file);
        let sound = {
            let sh = self.shared.lock().unwrap();
            sh.cfg.boards.iter().flat_map(|b| &b.sounds).find(|s| s.file == file).map(|s| (s.id.clone(), s.name.clone()))
        };
        let Some((id, name)) = sound else { return };
        match res {
            Ok(clip) => {
                if clip.truncated {
                    toast(&mut self.shared.lock().unwrap(), fill(self.t().truncated, &[("name", &name)]), false);
                }
                self.clips.insert(file, clip);
                if self.pending.remove(&id) {
                    self.play(&id);
                }
            }
            Err(e) => {
                self.pending.remove(&id);
                let t = self.t();
                // decode() reports short keys; turn them into the user's language here.
                let err = match e.as_str() {
                    "format" => t.err_format,
                    "no_audio" => t.err_no_audio,
                    "codec" => t.err_codec,
                    other => other,
                };
                toast(&mut self.shared.lock().unwrap(), fill(t.cant_play, &[("name", &name), ("err", err)]), true);
            }
        }
    }

    fn play(&mut self, id: &str) {
        if let Some(h) = self.voices.remove(id) {
            // Second press stops, like a Stream Deck key.
            self.handles.remove(&h);
            for o in [&self.out, &self.mon].into_iter().flatten() {
                o.send(Msg::Stop(h));
            }
            let mut sh = self.shared.lock().unwrap();
            sh.playing.remove(id);
            notify(&mut sh);
            drop(sh);
            self.idle_check();
            return;
        }
        let Some((file, gain)) = self.shared.lock().unwrap().cfg.find(id).map(|s| (s.file.clone(), s.volume)) else { return };
        let Some(clip) = self.clips.get(&file).cloned() else {
            self.pending.insert(id.to_string());
            self.load(file);
            return;
        };
        let handle = self.next;
        self.next += 1;
        for o in [&self.out, &self.mon].into_iter().flatten() {
            o.send(Msg::Play { handle, clip: clip.clone(), gain });
        }
        self.voices.insert(id.to_string(), handle);
        self.handles.insert(handle, id.to_string());
        self.idle_check();
        let mut sh = self.shared.lock().unwrap();
        sh.playing.insert(id.to_string());
        notify(&mut sh);
    }

    fn stop_all(&mut self) {
        for o in [&self.out, &self.mon].into_iter().flatten() {
            o.send(Msg::StopAll);
        }
        self.voices.clear();
        self.handles.clear();
        self.pending.clear();
        self.idle_check();
        let mut sh = self.shared.lock().unwrap();
        if !sh.playing.is_empty() {
            sh.playing.clear();
            notify(&mut sh);
        }
    }
}
